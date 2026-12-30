//! `src/animation/rideranim.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-animation-rideranim-1`): the rider animation's per-sequence-type updates, the blends
//! they select, the sound-event firing and the small accessors.
//!
//! The rider animation (`RiderAnim`), its `AnimSequence`s, the animation bank set
//! (`AnimDataBase`, `AdfDataSource`) and the game animation map (`GameAnimMap`) are read and
//! written through their typed fields (`ssx3_game_base::anim`). Raw: the board (`+0xcd8`) and
//! actor (`+8`) words, the clip headers and event records of a bank (loaded file data), the
//! `gp` links, and the sequence's event flags (`events_set`, `anim + 0xb0`), which the `Flags64_*`
//! callees take by pointer (`peek_at`/`lend_at`); the controller's first 0x50 bytes go to the
//! stream's `write`/`read` the same way (`peek_span`/`lend_span`).
//!
//! The rider itself (`Rider`) is read through its typed fields (`read_rider`); only the
//! handler's speed scale (`rider_handler + 0x2a0`) and the board's flags stay raw.
//!
//! Calls into code that is still register-level (and into the sibling bodies of this unit that
//! other writers or the table still own) are `gcall`s by address, so the call logs match the
//! old bodies'. Every argument register the old body leaves set for a callee is passed: the
//! ones it only passes through (`a1`..`a3`, `f12`, `f13`) are real arguments, and so are the
//! stale ones a body leaves from an earlier call (`a1`, `a2` after the first call of the
//! blends and the one-shot updates); they appear as literals or locals at each call and as
//! `a3_stale` parameters where a function receives one it does not use itself. `t0`..`t3` are
//! set where the old body sets them (the blends read them).
//!
//! Floats: the values that reach a callee or a branch go through [`FpuF32`] in the old
//! operation order (`dt * (1/60)`, `time0 / length0 * speed1`, the blend weights, the clamp of
//! `RiderAnim_UpdateSeqType0F`), and the compares latch the FCC bit as the old bodies did. The
//! `1/60` step is read from the game's literal pool at the same `gp` offsets (the entries
//! follow the tick rate). `f12` (the step / `dt`) and `f13` (the blend value) are the
//! registers the callees read; a body that leaves them alone leaves them alone here.
//!
//! The two jump tables of the old bodies (the sequence-type table at `0x456950`, the
//! sequence-end table at `0x456990`) are identity tables in the image (entry `k` is the code of
//! type `k`), so they are the arrays [`SEQ_TYPES`] and [`SEQ_ENDS`] here.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the sound-event loop, stack
//! frames, saved registers, the scratch values (`v1`, `at`, FPU temporaries, `LO`/`HI`) the old
//! bodies left behind, and the dispatchers' `jump_out` escapes for a table entry that is not
//! one of the fixed targets (the tables are fixed). The `v0` the old bodies leave is returned
//! wherever it is the callee's result or a loaded word.

use crate::abi::{arg, c_lt_s, farg, ret, set_fcc, set_fpr, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{
    AnimSequence, NUM_GAME_ANIMS, read_anim, read_database, read_game_anim_map, read_sequence,
    read_source, with_anim,
};
use ssx3_game_base::race::rider_handler::{GATE_CONTROL, read_gate_control};
use ssx3_game_base::race::{Rider, read_rider};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `AnimTable_GetEntry(id)`.
const ANIM_TABLE_GET_ENTRY: u32 = 0x0031_15c8;
/// `AIAnimEventMap_PickAnim(map, event, flags)`.
const PICK_ANIM: u32 = 0x0031_1710;
/// `RiderAnim_BlendSeq2`, `RiderAnim_BlendSeq4`, `RiderAnim_ScrubSeq`,
/// `RiderAnim_PlaySeqThenLoop`, `RiderAnim_FireSoundEvents`, `RiderAnim_PlayEventSound`.
const BLEND_SEQ2: u32 = 0x0010_3cc8;
const BLEND_SEQ4: u32 = 0x0010_3e28;
const SCRUB_SEQ: u32 = 0x0010_3be0;
const PLAY_SEQ_THEN_LOOP: u32 = 0x0010_3ff8;
/// `Flags64_Clear(flags, bit)`, `Flags64_Test(flags, bit)`, `Flags64_TestSecond(flags, bit)`.
const FLAGS64_CLEAR: u32 = 0x0014_4670;
const FLAGS64_TEST: u32 = 0x0014_46a0;
const FLAGS64_TEST_SECOND: u32 = 0x0014_46b8;

/// The sixteen per-type sequence updates (`RiderAnim_UpdateSeqType00..0F`), in type order (the
/// table at `0x456950`).
const SEQ_TYPES: [u32; 16] = [
    0x0010_48c0,
    0x0010_4940,
    0x0010_49c0,
    0x0010_4110,
    0x0010_4178,
    0x0010_4238,
    0x0010_42a8,
    0x0010_4358,
    0x0010_45d8,
    0x0010_4660,
    0x0010_42e0,
    0x0010_43f8,
    0x0010_45b8,
    0x0010_47f0,
    0x0010_4728,
    0x0010_46b0,
];

/// The eleven sequence-end handlers (`RiderAnim_SeqEndType00..0A`), in kind order (the table at
/// `0x456990`).
const SEQ_ENDS: [u32; 11] = [
    0x0010_4ca0,
    0x0010_4a40,
    0x0010_4a60,
    0x0010_4b78,
    0x0010_4c18,
    0x0010_4b48,
    0x0010_4c38,
    0x0010_4b98,
    0x0010_4bb8,
    0x0010_4bd8,
    0x0010_4c80,
];

// --- Guest data. -------------------------------------------------------------------------------

// The rider animation object (`RiderAnim`).
/// The base of the sequence-end table the stored results are indexed from.
#[cfg(test)]
const RA_SEQ_BASE: u32 = 0x50;
/// Copy of the rider's / actor's id word.
#[cfg(test)]
const RA_ID: u32 = 0x54;
/// The rider (`Rider*`), also the sound owner.
#[cfg(test)]
const RA_RIDER: u32 = 0x60;
/// The board / actor (`Actor*`).
#[cfg(test)]
const RA_ACTOR: u32 = 0x64;
/// `actor + 0x8`: the word `SetActor` copies (`SetRider` copies `Rider::anim_model`).
const ACTOR_ID: u32 = 0x8;

/// The event filter flags of a board (the rider's are `Rider::anim_filter`).
const BOARD_EVENT_FLAGS: u32 = 0xcd8;

// An animation sequence (`AnimSequence`).
/// The first word: the sequence's kind / animation table id.
#[cfg(test)]
const SEQ_ID: u32 = 0x0;
/// Track 0's animation id, time and length; track 1's speed.
#[cfg(test)]
const SEQ_ANIM0: u32 = 0x4;
#[cfg(test)]
const SEQ_TIME0: u32 = 0x8;
#[cfg(test)]
const SEQ_LENGTH0: u32 = 0x10;
#[cfg(test)]
const SEQ_SPEED1: u32 = 0x2c;

// The animation table entry.
const ENTRY_TYPE: u32 = 0x4;
const ENTRY_KIND: u32 = 0x8;

// `gp`-relative.
/// The rider animation bank (animation ids at `+0x1030`, 4 bytes per key).
const GP_ANIM_BANK: u32 = 0xd8c;
const BANK_IDS: u32 = 0x1030;
/// The animation bank set: bank pointers by `id & 0xff`.
const GP_ANIM_BANKS: u32 = 0xd08;
/// The AI animation event map.
const GP_EVENT_MAP: u32 = 0xd0c;
/// `.lit4` 1/60 entries (ticks to seconds), subtracted from `gp`.
const TICK_TYPE02: u32 = 0x7f3c;
const TICK_TYPE01: u32 = 0x7f40;
const TICK_TYPE00: u32 = 0x7f44;
const TICK_TYPE07: u32 = 0x7f58;
const TICK_BLEND4: u32 = 0x7f68;
const TICK_BLEND2: u32 = 0x7f6c;

// A bank of the bank set: its sequences (`+8`, 0x14 bytes each: first event `+0x10`, event
// count `+0x12`) and its events (`+0x10`, 4 bytes each: code `+2`, bit 15 = sound).
#[cfg(test)]
const BANK_SEQS: u32 = 0x8;
#[cfg(test)]
const BANK_EVENTS: u32 = 0x10;
const SEQREC_SIZE: u32 = 0x14;
const SEQREC_FIRST_EVENT: u32 = 0x10;
const SEQREC_EVENT_COUNT: u32 = 0x12;
const EVENT_CODE: u32 = 0x2;
/// The animation's per-event flags (two 64-bit masks: reached, and armed).
const ANIM_EVENT_FLAGS: u32 = 0xb0;
/// The `v0` the old table dispatches leave when the kind or type is out of range (the `lui` of
/// the table base).
const OUT_OF_RANGE_V0: u32 = 0x0045_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The controller's rider (`RiderAnim::rider`).
fn rider_of(c: &mut Cpu, this: u32) -> u32 {
    read_anim(c, this, |a| a.rider)
}

/// A sequence's first word (`sequence_id`, the kind it was started with).
fn seq_id(c: &mut Cpu, seq: u32) -> u32 {
    read_sequence(c, seq, |s| s.sequence_id as u32)
}

/// A float of a sequence.
fn seq_f(c: &mut Cpu, seq: u32, f: fn(&AnimSequence) -> f32) -> FpuF32 {
    FpuF32::from_f32(read_sequence(c, seq, f))
}

/// Track 0's length (`sub_anims[0].total_time`).
fn seq_length0(c: &mut Cpu, seq: u32) -> FpuF32 {
    seq_f(c, seq, |s| s.sub_anims[0].total_time)
}

/// The loaded bank `idx` (the low byte of an animation id) of the database at `banks`.
fn data_source(c: &mut Cpu, banks: u32, idx: u32) -> u32 {
    if (idx as usize) < 255 {
        read_database(c, banks, |d| d.data_sources[idx as usize])
    } else {
        rd32(c, banks.wrapping_add(idx << 2))
    }
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Set `t0`, `t1`, ... as the old bodies do before a call that reads them.
fn set_t(c: &mut Cpu, t: &[u32]) {
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = sx(*v);
    }
}

/// `f12`, the argument the old bodies set before a call.
fn set_f12(c: &mut Cpu, v: FpuF32) {
    set_fpr(c, 12, v);
}

/// The word of `gp - off` as a float (a `.lit4` entry).
fn tick(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = gp(c).wrapping_sub(off);
    rdf(c, a)
}

/// The animation id of key `key` in the rider animation bank at `bank`.
fn bank_id(c: &mut Cpu, bank: u32, key: u32) -> u32 {
    if (key as usize) < NUM_GAME_ANIMS {
        read_game_anim_map(c, bank, |m| m.map[key as usize])
    } else {
        rd32(c, (key << 2).wrapping_add(bank).wrapping_add(BANK_IDS))
    }
}

// --- The per-type blends. ----------------------------------------------------------------------

/// The blend value of the per-type updates: the rider's `field`, negated when it is riding
/// fakie (`negate_if_flipped`) or, the other way round, when it is not.
fn blend_value(
    c: &mut Cpu,
    this: u32,
    field: fn(&Rider) -> f32,
    negate_if_flipped: bool,
) -> FpuF32 {
    let rider = rider_of(c, this);
    let (flipped, raw) = read_rider(c, rider, |r| (r.is_riding_fakie != 0, field(r)));
    let raw = FpuF32::from_f32(raw);
    if flipped == negate_if_flipped {
        -raw
    } else {
        raw
    }
}

/// `RiderAnim_BlendSeq2(this, list, seq, a3 = key_neg, t0 = key_mid, t1 = key_pos)` with
/// `f13 = blend` (`f12`, the step, is passed through).
fn call_blend2(
    c: &mut Cpu,
    this: u32,
    list: u32,
    seq: u32,
    keys: [u32; 3],
    blend: FpuF32,
) -> R<u32> {
    set_fpr(c, 13, blend);
    set_t(c, &[keys[1], keys[2]]);
    gcall(c, BLEND_SEQ2, [this, list, seq, keys[0]])
}

/// `RiderAnim_BlendSeq4(this, list, seq, a3, t0..t3 = the five keys)` with `f13 = blend`.
fn call_blend4(
    c: &mut Cpu,
    this: u32,
    list: u32,
    seq: u32,
    keys: [u32; 5],
    blend: FpuF32,
) -> R<u32> {
    set_fpr(c, 13, blend);
    set_t(c, &keys[1..]);
    gcall(c, BLEND_SEQ4, [this, list, seq, keys[0]])
}

/// `void RiderAnim_UpdateSeqType03(RiderAnim *self, void *list, int *seq)` (0x104110): the
/// blend value from `rider->slewed[1].cur`, the keys for sequence kinds 7 and 0xa (else the third set),
/// then `RiderAnim_BlendSeq2`.
pub fn update_seq_type03(c: &mut Cpu, this: u32, list: u32, seq: u32) -> R<u32> {
    let blend = blend_value(c, this, |r| r.slewed[1].cur, true);
    let keys = match seq_id(c, seq) {
        0x7 => [0x11, 0xf, 0x10],
        0xa => [0x1a, 0x17, 0x19],
        _ => [0x1a, 0x18, 0x19],
    };
    call_blend2(c, this, list, seq, keys, blend)
}

/// `void RiderAnim_UpdateSeqType04(RiderAnim *self, void *list, int *seq)` (0x104178): the keys
/// for sequence kinds 6, 8, 0xe and 0xf (else the fifth set), then `RiderAnim_BlendSeq4`.
pub fn update_seq_type04(c: &mut Cpu, this: u32, list: u32, seq: u32) -> R<u32> {
    let blend = blend_value(c, this, |r| r.slewed[1].cur, true);
    let keys = match seq_id(c, seq) {
        0x6 => [0xe, 0xd, 0xa, 0xb, 0xc],
        0x8 => [0x16, 0x15, 0x12, 0x13, 0x14],
        0xe => [0x20, 0x1f, 0x1b, 0x1d, 0x1e],
        0xf => [0x20, 0x1f, 0x1c, 0x1d, 0x1e],
        _ => [0x9, 0x8, 0x5, 0x6, 0x7],
    };
    call_blend4(c, this, list, seq, keys, blend)
}

/// `void RiderAnim_UpdateSeqType05(RiderAnim *self, void *list, int *seq)` (0x104238): the blend
/// value from `rider->slewed[6].cur`, the keys for sequence kinds 0x12 and 0x13 (else the third set),
/// then `RiderAnim_BlendSeq2`.
pub fn update_seq_type05(c: &mut Cpu, this: u32, list: u32, seq: u32) -> R<u32> {
    let blend = blend_value(c, this, |r| r.slewed[6].cur, true);
    let keys = match seq_id(c, seq) {
        0x12 => [0x41, 0x3f, 0x40],
        0x13 => [0x44, 0x42, 0x43],
        _ => [0x47, 0x45, 0x46],
    };
    call_blend2(c, this, list, seq, keys, blend)
}

/// `void RiderAnim_UpdateSeqType06(RiderAnim *self, void *list, int *seq)` (0x1042a8): the blend
/// value from `rider->slewed[3].cur`, negated when `rider->is_riding_fakie` is zero, then `RiderAnim_BlendSeq2`
/// with the keys 0x24, 0x21, 0x22.
pub fn update_seq_type06(c: &mut Cpu, this: u32, list: u32, seq: u32) -> R<u32> {
    let blend = blend_value(c, this, |r| r.slewed[3].cur, false);
    call_blend2(c, this, list, seq, [0x24, 0x21, 0x22], blend)
}

/// `void RiderAnim_UpdateSeqType0A(RiderAnim *self, void *list, int *seq)` (0x1042e0): the keys
/// for sequence kinds 0xda, 0xe2 and 0xea (else the fourth set), `f13` from `rider->slewed[6].cur`, then
/// `RiderAnim_ScrubSeq(self, list, seq, a3, t0)`.
pub fn update_seq_type0a(c: &mut Cpu, this: u32, list: u32, seq: u32) -> R<u32> {
    let (a3, t0) = match seq_id(c, seq) {
        0xda => (0x16a, 0x16b),
        0xe2 => (0x173, 0x174),
        0xea => (0x17c, 0x17d),
        _ => (0x185, 0x186),
    };
    let rider = rider_of(c, this);
    let blend = FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[6].cur));
    set_fpr(c, 13, blend);
    set_t(c, &[t0]);
    gcall(c, SCRUB_SEQ, [this, list, seq, a3])
}

/// `void RiderAnim_UpdateSeqType0C(RiderAnim *self, void *list, int *seq)` (0x1045b8): play
/// sequence 0x89 then loop 0x8a (`RiderAnim_PlaySeqThenLoop(self, list, seq, 0x89, t0 = 0x8a)`).
pub fn update_seq_type0c(c: &mut Cpu, this: u32, list: u32, seq: u32) -> R<u32> {
    set_t(c, &[0x8a]);
    gcall(c, PLAY_SEQ_THEN_LOOP, [this, list, seq, 0x89])
}

/// `void RiderAnim_UpdateSeqType09(RiderAnim *self, void *list, int *seq)` (0x104660): `f13`
/// from `rider->slewed[7].cur`, the keys for sequence kind 0x2d (else the second pair), then
/// `RiderAnim_ScrubSeq(self, list, seq, a3, t0)`.
pub fn update_seq_type09(c: &mut Cpu, this: u32, list: u32, seq: u32) -> R<u32> {
    let kind = seq_id(c, seq);
    let rider = rider_of(c, this);
    let blend = FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[7].cur));
    set_fpr(c, 13, blend);
    let (t0, a3) = if kind == 0x2d {
        (0x160, 0x161)
    } else {
        (0x15a, 0x15b)
    };
    set_t(c, &[t0]);
    gcall(c, SCRUB_SEQ, [this, list, seq, a3])
}

/// `void RiderAnim_UpdateSeqType0F(RiderAnim *self, void *list, int *seq)` (0x1046b0): `f13 =
/// min(2x - 1, 1)` clamped from below at -1 for `x = rider->slewed[11].cur` (the compare latches FCC),
/// the keys for sequence kind 0x1c (else the second set), then `RiderAnim_BlendSeq2`.
pub fn update_seq_type0f(c: &mut Cpu, this: u32, list: u32, seq: u32) -> R<u32> {
    let one = FpuF32::ONE;
    let neg_one = FpuF32(0xbf80_0000);
    let rider = rider_of(c, this);
    let x = FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[11].cur));
    let doubled = x + x - one;
    let le = neg_one.le(doubled);
    set_fcc(c, le);
    let blend = if le { doubled.min(one) } else { neg_one };
    let keys = if seq_id(c, seq) == 0x1c {
        [0x31, 0x30, 0x32]
    } else {
        [0x3c, 0x3a, 0x3b]
    };
    call_blend2(c, this, list, seq, keys, blend)
}

// --- Accessors. --------------------------------------------------------------------------------

/// `void RiderAnim_SetRider(RiderAnim *self, Rider *rider)` (0x104d38): clear `self->actor`
/// (`+0x64`), set `self->rider` (`+0x60`), copy `rider->anim_model` to `self->0x54`. Returns the
/// copied word (what the old body leaves in `v0`).
pub fn set_rider(c: &mut Cpu, this: u32, rider: u32) -> u32 {
    with_anim(c, this, |a| {
        a.fe_rider = 0;
        a.rider = rider;
    });
    let id = read_rider(c, rider, |r| r.anim_model);
    with_anim(c, this, |a| a.anim_model = id);
    id
}

/// `void RiderAnim_SetActor(RiderAnim *self, Actor *actor)` (0x104d50): set `self->actor`
/// (`+0x64`), clear `self->rider` (`+0x60`), copy `actor->0x8` to `self->0x54`. Returns the
/// copied word.
pub fn set_actor(c: &mut Cpu, this: u32, actor: u32) -> u32 {
    with_anim(c, this, |a| {
        a.fe_rider = actor;
        a.rider = 0;
    });
    let id = rd32(c, actor + ACTOR_ID);
    with_anim(c, this, |a| a.anim_model = id);
    id
}

/// `int RiderAnim_v04(RiderAnim *self, int event)` (0x104cf8): the animation for `event` from
/// the global event map (`gp + 0xd0c`) with the filter flags of the board (`self->actor` ->
/// `+0xcd8`) if there is one, else of the rider (`self->rider` -> `anim_filter`), else 0. Returns
/// what `AIAnimEventMap_PickAnim(map, event, flags)` returns (`a3` is passed through).
pub fn v04(c: &mut Cpu, this: u32, event: u32, a3_stale: u32) -> R<u32> {
    let (board, rider) = read_anim(c, this, |a| (a.fe_rider, a.rider));
    let flags = if board != 0 {
        rd32(c, board + BOARD_EVENT_FLAGS)
    } else {
        if rider != 0 {
            read_rider(c, rider, |r| r.anim_filter)
        } else {
            0
        }
    };
    let g = gp(c);
    let map = rd32(c, g + GP_EVENT_MAP);
    gcall(c, PICK_ANIM, [map, event, flags, a3_stale])
}

// --- The one-shot updates (types 00, 01 and 02). -----------------------------------------------

/// The shared body of `RiderAnim_UpdateSeqType00` / `01` / `02` (they differ in the `.lit4`
/// entry of the step): advance track 0 by `dt * (1/60)`; when it ended, or else when the weight
/// fade finished, remove the sequence from `list`. Returns whether it was removed. The stale
/// registers the callees see are `a1 = 0` and `a2 = seq` (the body never touches `a2`).
fn one_shot(c: &mut Cpu, list: u32, seq: u32, dt: FpuF32, _a3_stale: u32, tick_off: u32) -> R<u32> {
    let k = tick(c, tick_off);
    let step = dt * k;
    let f12 = step;
    set_f12(c, f12);
    let ended = crate::rideranimbase::call_anim_sequence_advance_track(c, seq, 0, f12.0)?;
    let mut faded = 1;
    if ended == 0 {
        let f12 = step;
        set_f12(c, f12);
        faded = crate::track_blend::call_update_weight_fade(c, seq, f12.0)?;
    }
    if faded != 0 {
        crate::skeleton::call_remove(c, list, seq)?;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// `int RiderAnim_UpdateSeqType02(RiderAnim *anim, SeqList *list, AnimSequence *seq, float dt)`
/// (0x1049c0): a one-shot sequence (see [`one_shot`]).
pub fn seq_type02_update(c: &mut Cpu, list: u32, seq: u32, dt: FpuF32, a3_stale: u32) -> R<u32> {
    one_shot(c, list, seq, dt, a3_stale, TICK_TYPE02)
}

/// `int RiderAnim_UpdateSeqType00(...)` (0x1048c0): as type 02 with its own `.lit4` step.
pub fn seq_type00_update(c: &mut Cpu, list: u32, seq: u32, dt: FpuF32, a3_stale: u32) -> R<u32> {
    one_shot(c, list, seq, dt, a3_stale, TICK_TYPE00)
}

/// `int RiderAnim_UpdateSeqType01(...)` (0x104940): as type 02 with its own `.lit4` step.
pub fn seq_type01_update(c: &mut Cpu, list: u32, seq: u32, dt: FpuF32, a3_stale: u32) -> R<u32> {
    one_shot(c, list, seq, dt, a3_stale, TICK_TYPE01)
}

/// `int RiderAnim_UpdateSeqType07(RiderAnim *self, SeqList *list, AnimSequence *seq, float dt)`
/// (0x104358): a scrubbed sequence. Track 0's time is `max(|rider->slewed[16].cur|, |rider->slewed[15].cur|) *
/// seq->length` (the compare latches FCC); then the weight fade advances by `dt * (1/60)` and,
/// when it finished, the sequence leaves the list. Returns whether it was removed.
pub fn update_seq_type07(
    c: &mut Cpu,
    this: u32,
    list: u32,
    seq: u32,
    dt: FpuF32,
    _a3_stale: u32,
) -> R<u32> {
    let rider = rider_of(c, this);
    let (a, b) = read_rider(c, rider, |r| (r.slewed[16].cur, r.slewed[15].cur));
    let a = FpuF32::from_f32(a).abs();
    let b = FpuF32::from_f32(b).abs();
    let a_lt_b = a.lt(b);
    set_fcc(c, a_lt_b);
    let m = if a_lt_b { b } else { a };
    let scale = seq_length0(c, seq);
    let f12 = m * scale;
    set_f12(c, f12);
    crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, f12.0)?;
    let k = tick(c, TICK_TYPE07);
    let f12 = dt * k;
    set_f12(c, f12);
    let faded = crate::track_blend::call_update_weight_fade(c, seq, f12.0)?;
    if faded != 0 {
        crate::skeleton::call_remove(c, list, seq)?;
        Ok(1)
    } else {
        Ok(0)
    }
}

// --- The two-track and five-key blends. --------------------------------------------------------

/// The tail the two blends share: track 1 follows track 0's phase at its own speed (`time0 /
/// length0 * speed1`), the weight fade advances by `step` and, when it finished, the sequence
/// leaves the list. `a1`/`a2` are what the previous call left (`1`, `1`). Returns whether it was
/// removed.
fn blend_tail(c: &mut Cpu, list: u32, seq: u32, step: FpuF32, _a3: u32) -> R<u32> {
    let (time0, length0, speed1) = read_sequence(c, seq, |s| {
        (
            FpuF32::from_f32(s.sub_anims[0].time),
            FpuF32::from_f32(s.sub_anims[0].total_time),
            FpuF32::from_f32(s.sub_anims[1].total_time),
        )
    });
    let f12 = time0.div(length0) * speed1;
    set_f12(c, f12);
    crate::anim_play::call_anim_sequence_set_track_time(c, seq, 1, f12.0)?;
    let f12 = step;
    set_f12(c, f12);
    let faded = crate::track_blend::call_update_weight_fade(c, seq, f12.0)?;
    if faded != 0 {
        crate::skeleton::call_remove(c, list, seq)?;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// `int RiderAnim_BlendSeq2(Rider *r, AnimList *list, AnimSequence *seq, int key_neg, int
/// key_mid, int key_pos, float dt, float v)` (0x103cc8): a two-track blend. Track 0 plays
/// `key_mid`, track 1 plays `key_pos` for `v > 0` or `key_neg` otherwise, weighted `1 - |v|` and
/// `|v|`; track 0 loops and advances by `dt * (1/60)`; track 1 follows its phase at its own
/// speed. When the weight fade finishes the sequence leaves `list` (returns 1), else 0. `f13`
/// (`v`) is passed through to the callees untouched, `f12` is `dt` until the body sets it.
pub fn blend_seq2(
    c: &mut Cpu,
    list: u32,
    seq: u32,
    key_neg: u32,
    key_mid: u32,
    key_pos: u32,
    dt: FpuF32,
    v: FpuF32,
) -> R<u32> {
    let a3 = key_neg;
    let g = gp(c);
    let bank = rd32(c, g + GP_ANIM_BANK);
    let mid_id = bank_id(c, bank, key_mid);
    // The old body turns `t0` into the address of the key's slot in the bank.
    set_t(c, &[(key_mid << 2).wrapping_add(bank)]);
    crate::track_blend::call_set_track_anim(c, seq, 0, mid_id)?;

    // Track 1: key_pos for v > 0, else key_neg with v negated.
    let positive = c_lt_s(c, FpuF32::ZERO, v);
    let g = gp(c);
    let bank = rd32(c, g + GP_ANIM_BANK);
    let (key, w) = if positive {
        (key_pos, v)
    } else {
        (key_neg, -v)
    };
    let id = bank_id(c, bank, key);
    crate::track_blend::call_set_track_anim(c, seq, 1, id)?;

    // Weights 1 - w and w, track 0 loops.
    set_f12(c, FpuF32::ONE - w);
    crate::animsequencer::call_set_track_weight(c, seq, 0, c.f[12])?;
    set_f12(c, w);
    crate::animsequencer::call_set_track_weight(c, seq, 1, c.f[12])?;
    crate::animsequencer::call_set_track_loop(c, seq, 0, 1)?;

    // Advance track 0 by dt seconds.
    let k = tick(c, TICK_BLEND2);
    let step = dt * k;
    let f12 = step;
    set_f12(c, f12);
    crate::rideranimbase::call_anim_sequence_advance_track(c, seq, 0, f12.0)?;
    blend_tail(c, list, seq, step, a3)
}

/// The five keys of [`blend_seq4`], from `v = -1` to `v = 1`.
pub type BlendKeys = [u32; 5];

/// `int RiderAnim_BlendSeq4(RiderAnim *self, SeqList *list, AnimSequence *seq, int k0, int k1,
/// int k2, int k3, int k4, float dt, float v)` (0x103e28): a five-key blend along `v` in
/// [-1, 1]. `v` picks the two neighbouring keys (`from`, `to`) of `k0..k4` at -1, -0.5, 0, 0.5,
/// 1 and the weight `w` of `from` (the compares latch FCC). If track 0 does not already play
/// `from`'s animation it is switched, keeping its relative time. Track 1 plays `to` with the
/// weights `1 - w` and `w` (as the old body sets them), track 0 loops and advances by
/// `dt * (1/60)`; track 1 follows its phase. When the weight fade ends the sequence leaves
/// `list` (returns 1), else 0. `f13` (`v`) is passed through untouched; `f12` is `dt` until the
/// body sets it.
pub fn blend_seq4(
    c: &mut Cpu,
    list: u32,
    seq: u32,
    keys: BlendKeys,
    dt: FpuF32,
    v: FpuF32,
) -> R<u32> {
    let a3 = keys[0];
    let half = FpuF32(0x3f00_0000);
    let neg_half = FpuF32(0xbf00_0000);
    let (from, to, w);
    if c_lt_s(c, half, v) {
        // (0.5, 1]: k3 -> k4.
        let d = v - half;
        from = keys[4];
        to = keys[3];
        w = d + d;
    } else if c_lt_s(c, FpuF32::ZERO, v) {
        // (0, 0.5]: k2 -> k3.
        from = keys[3];
        to = keys[2];
        w = v + v;
    } else if c_lt_s(c, neg_half, v) {
        // (-0.5, 0]: k1 -> k2.
        from = keys[2];
        to = keys[1];
        w = (v + v) + FpuF32::ONE;
    } else {
        // [-1, -0.5]: k0 -> k1.
        let d = v + FpuF32::ONE;
        from = keys[1];
        to = keys[0];
        w = d + d;
    }

    // Track 0 plays `from`: switch it unless it already does.
    let g = gp(c);
    let seq_anim = read_sequence(c, seq, |s| s.sub_anims[0].anim_id);
    let bank = rd32(c, g + GP_ANIM_BANK);
    // The old body keeps the `from` key in `t3`.
    c.g[T3][0] = sx(from);
    let from_id = bank_id(c, bank, from);
    let mut bank = rd32(c, g + GP_ANIM_BANK);
    if from_id != seq_anim {
        let (time0, length0) = read_sequence(c, seq, |s| {
            (
                FpuF32::from_f32(s.sub_anims[0].time),
                FpuF32::from_f32(s.sub_anims[0].total_time),
            )
        });
        let phase = time0.div(length0);
        crate::track_blend::call_set_track_anim(c, seq, 0, from_id)?;
        let time = seq_length0(c, seq) * phase;
        let f12 = time;
        set_f12(c, f12);
        crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, f12.0)?;
        let g = gp(c);
        bank = rd32(c, g + GP_ANIM_BANK);
    }

    // Track 1 plays `to` with the complementary weight.
    let to_id = bank_id(c, bank, to);
    crate::track_blend::call_set_track_anim(c, seq, 1, to_id)?;
    set_f12(c, w);
    crate::animsequencer::call_set_track_weight(c, seq, 0, c.f[12])?;
    set_f12(c, FpuF32::ONE - w);
    crate::animsequencer::call_set_track_weight(c, seq, 1, c.f[12])?;
    crate::animsequencer::call_set_track_loop(c, seq, 0, 1)?;

    // Advance by dt seconds.
    let k = tick(c, TICK_BLEND4);
    let step = dt * k;
    let f12 = step;
    set_f12(c, f12);
    crate::rideranimbase::call_anim_sequence_advance_track(c, seq, 0, f12.0)?;
    blend_tail(c, list, seq, step, a3)
}

// --- The sequence update dispatcher and the sequence-end step. ---------------------------------

/// `int RiderAnim_UpdateSequence(RiderAnim *anim, SeqList *list, AnimSequence *seq, float dt)`
/// (0x1036a0): look the sequence's animation type up in the animation table (`AnimTable_GetEntry`
/// of the sequence's first word) and run the matching per-type update (types 0..15, through the
/// identity table [`SEQ_TYPES`]; `f12` is `dt` again for the call); when it returned zero and
/// the sequence's owner (`anim->rider`) has sounds pending (`is_human` non-zero and `is_local` a
/// non-zero count), fire the sequence's sound events. Returns what the old body leaves in
/// `v0`.
pub fn update_sequence(
    c: &mut Cpu,
    anim: u32,
    list: u32,
    seq: u32,
    a3_stale: u32,
    dt: FpuF32,
) -> R<u32> {
    let id = seq_id(c, seq);
    let entry = gcall(c, ANIM_TABLE_GET_ENTRY, [id, list, seq, a3_stale])?;
    let ty = rd32(c, entry + ENTRY_TYPE);
    let (finished, mut v0) = if ty < 0x10 {
        set_f12(c, dt);
        let r = gcall(c, SEQ_TYPES[ty as usize], [anim, list, seq, a3_stale])?;
        (r, r)
    } else {
        (0, OUT_OF_RANGE_V0)
    };
    if finished == 0 {
        let owner = rider_of(c, anim);
        let mut fire = false;
        if owner != 0 {
            // The pending-sounds word and the count (`is_human` and `is_local` in the reference).
            v0 = read_rider(c, owner, |r| r.is_human as u32);
            if v0 != 0 {
                v0 = read_rider(c, owner, |r| r.is_local as u32);
                fire = v0 != 0;
            }
        }
        if fire {
            v0 = call_fire_sound_events(c, anim, seq, a3_stale)?;
        }
    }
    Ok(v0)
}

/// `void RiderAnim_v03(RiderAnim *anim, int *seq_end, int *out)` (0x103918): on a sequence end,
/// look the sequence (`out[0]`) up in the animation table, run the handler of its end kind
/// (`entry->0x8`, 0..10, through the identity table [`SEQ_ENDS`]; larger kinds do nothing) and
/// store its result in the animation's slot `(seq_end - anim->0x50) / 8` (`anim + 4 * index`).
/// Returns what the old body leaves in `v0`: the handler's result, or the table base for a
/// kind out of range.
pub fn v03(c: &mut Cpu, anim: u32, seq_end: u32, out: u32, a3_stale: u32) -> R<u32> {
    let base = read_anim(c, anim, |a| a.sequencer);
    let index = (seq_end.wrapping_sub(base) as i32) >> 3;
    let id = seq_id(c, out);
    let entry = gcall(c, ANIM_TABLE_GET_ENTRY, [id, seq_end, out, a3_stale])?;
    let kind = rd32(c, entry + ENTRY_KIND);
    if kind >= SEQ_ENDS.len() as u32 {
        return Ok(OUT_OF_RANGE_V0);
    }
    let r = gcall(c, SEQ_ENDS[kind as usize], [anim, seq_end, out, a3_stale])?;
    if (index as u32) < 6 {
        with_anim(c, anim, |a| a.current_anim_id[index as usize] = r as i32);
    } else {
        // Out of the controller's six slots: a store past its fields.
        wr32(c, anim.wrapping_add((index as u32) << 2), r);
    }
    Ok(r)
}

// --- The sound events. -------------------------------------------------------------------------

/// `void RiderAnim_FireSoundEvents(RiderAnim *self, Anim *anim)` (0x103aa0): for each event of
/// the animation's current sequence (the bank `anim->4 & 0xff` of the bank set, its sequence
/// `anim->4 >> 8`, `count` events from the sequence's first event) that is set in both of the
/// animation's event masks (`anim + 0xb0`, `Flags64_Test` and `Flags64_TestSecond`) and whose
/// code has the sound bit (bit 15), clear its flag and play the event sound (`code & 0x7fff`).
/// `a2` is the register the callees see: the sequence record size, then the bank's sequence
/// table once an event fired; `a3` is passed through. Returns what the old body leaves in `v0`.
pub fn fire_sound_events(c: &mut Cpu, this: u32, anim: u32, a3_stale: u32) -> R<u32> {
    let g = gp(c);
    let mut a2 = SEQREC_SIZE;
    let id = read_sequence(c, anim, |s| s.sub_anims[0].anim_id);
    let banks = rd32(c, g + GP_ANIM_BANKS);
    let bank = data_source(c, banks, id & 0xff);
    let seqs = read_source(c, bank, |b| b.anims);
    let rec = (id >> 8).wrapping_mul(SEQREC_SIZE).wrapping_add(seqs);
    let count = c.lhu(rec + SEQREC_EVENT_COUNT) as u32;
    if count == 0 {
        return Ok(rec);
    }
    let flags = anim.wrapping_add(ANIM_EVENT_FLAGS);
    let mut index: u32 = 0;
    loop {
        // The flags are the sequence's own words (`events_set`): the callees read and write
        // them through the pointer.
        let reached = c.peek_at(&[flags], |c| {
            gcall(c, FLAGS64_TEST, [flags, index, a2, a3_stale])
        })?;
        let mut fire = false;
        if reached != 0 {
            fire = c.peek_at(&[flags], |c| {
                gcall(c, FLAGS64_TEST_SECOND, [flags, index, a2, a3_stale])
            })? != 0;
        }
        if fire {
            // The event's code.
            let id = read_sequence(c, anim, |s| s.sub_anims[0].anim_id);
            let banks = rd32(c, g + GP_ANIM_BANKS);
            let bank = data_source(c, banks, id & 0xff);
            let (anims, events) = read_source(c, bank, |b| (b.anims, b.tags));
            a2 = anims;
            let rec = (id >> 8).wrapping_mul(SEQREC_SIZE).wrapping_add(a2);
            let first = c.lhu(rec + SEQREC_FIRST_EVENT) as u32;
            let at = (first.wrapping_add(index) << 2).wrapping_add(events);
            let code = c.lhu(at + EVENT_CODE) as u32;
            if code & 0x8000 != 0 {
                c.lend_at(&[flags], |c| {
                    gcall(c, FLAGS64_CLEAR, [flags, index, a2, a3_stale])
                })?;
                call_play_event_sound(c, this, code & 0x7fff, a3_stale)?;
            }
        }
        index = index.wrapping_add(1);
        if (index as i32) >= (count as i32) {
            break;
        }
    }
    Ok(0)
}

// --- The second list: the rest of the per-type updates, the sequence-end handlers, the state
// --- streaming and the sound event. ---------------------------------------------------------

/// `SSXAudioSystem_OnAnimSoundEvent(audio, owner, event)`.
const ON_ANIM_SOUND_EVENT: u32 = 0x0028_9b18;

/// `gp + 0x410`: the audio system.
const GP_AUDIO: u32 = 0x410;
/// The plain state `SaveState` / `LoadState` stream (the first `0x50` bytes of the animation);
/// then, at `+0x50` (`RiderAnim::sequencer`), the pointer to the six 8-byte sequence lists.
const RA_STATE_BYTES: u32 = 0x50;
const RA_SEQ_LIST_COUNT: u32 = 6;
/// The stream's vtable slots (`{i16 delta; i16; fn}`, 8 bytes each): `write(buf, n)` at `+8`,
/// `read(buf, n)` at `+0x10`.
const STREAM_WRITE_SLOT: u32 = 1;
const STREAM_READ_SLOT: u32 = 2;

/// Type 08: the speed scale in the rider's handler (`GateControl::gate_anticipate`).
#[cfg(test)]
const DATA_SCALE: u32 = GATE_CONTROL + 0x10;

/// More `.lit4` 1/60 entries (ticks to seconds), subtracted from `gp`.
const TICK_SCRUB: u32 = 0x7f70;
const TICK_PSTL_INTRO: u32 = 0x7f64;
const TICK_PSTL_PLAIN: u32 = 0x7f60;
const TICK_PSTL_FADE: u32 = 0x7f5c;
const TICK_TYPE0B: u32 = 0x7f54;
const TICK_TYPE08: u32 = 0x7f50;
const TICK_TYPE0E: u32 = 0x7f4c;
const TICK_TYPE0D: u32 = 0x7f48;

/// The animation keys of type 0B by `state - 0x129` (the identity jump table at `0x4569c0`:
/// entry `k` is the code of key `k`); any other state plays key `0xa5`.
const SEQ0B_FIRST_STATE: u32 = 0x129;
const SEQ0B_KEYS: [u32; 8] = [0xa5, 0xab, 0xa8, 0xac, 0xa6, 0xaa, 0xa7, 0xa9];

/// The animation `RiderAnim_SeqEndType02` replaces the sequence with, by `state - 0x10d` (the
/// jump table at `0x4569e0`); `0` is the two states with no animation (and every state out of
/// the table), which return `0x1b6` without a call.
const SEQ_END02_FIRST_STATE: u32 = 0x10d;
const SEQ_END02_ANIMS: [u32; 18] = [
    0x121, 0x122, 0x123, 0x124, 0x125, 0x126, 0x127, 0x128, 0, 0x121, 0x122, 0x124, 0x124, 0,
    0x121, 0x122, 0x123, 0x124,
];
/// The result of the sequence-end handlers that end the sequence (and of type 02 without an
/// animation).
const SEQ_ENDED: u32 = 0x1b6;

/// The tail the per-type updates share: the weight fade advances by `step` and, when it
/// finished, the sequence leaves `list`. `a1`, `a2`, `a3` are what the body's last call left in
/// those registers (the callees see them). Returns whether it was removed.
fn fade_tail(
    c: &mut Cpu,
    list: u32,
    seq: u32,
    step: FpuF32,
    _a1: u32,
    _a2: u32,
    _a3: u32,
) -> R<u32> {
    let f12 = step;
    set_f12(c, f12);
    let faded = crate::track_blend::call_update_weight_fade(c, seq, f12.0)?;
    if faded != 0 {
        crate::skeleton::call_remove(c, list, seq)?;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// `int RiderAnim_PlaySeqThenLoop(RiderAnim *anim, AnimSeqList *list, AnimSequence *seq, int
/// intro_key, int loop_key, float dt)` (0x103ff8): while track 0 still plays the intro
/// animation (`bank[intro_key]`), it plays once (no loop) and advances by `dt * (1/60)`; when
/// it reaches its end the track switches to `bank[loop_key]`, looping, from time 0. Otherwise
/// the track just advances. Then the weight fade runs; when it finished the sequence leaves
/// `list` (returns 1, else 0). `a3` is the address of the intro key's slot (what the old body
/// leaves in it), `a2` the last value the old body left there (0, 1 after the switch, or `seq`
/// when the track did not play the intro).
pub fn play_seq_then_loop(
    c: &mut Cpu,
    list: u32,
    seq: u32,
    intro_key: u32,
    loop_key: u32,
    dt: FpuF32,
) -> R<u32> {
    let g = gp(c);
    let bank = rd32(c, g + GP_ANIM_BANK);
    let a3 = (intro_key << 2).wrapping_add(bank);
    let playing = read_sequence(c, seq, |s| s.sub_anims[0].anim_id);
    let intro_id = bank_id(c, bank, intro_key);

    let a2 = if playing == intro_id {
        // Play the intro once.
        crate::animsequencer::call_set_track_loop(c, seq, 0, 0)?;
        let k = tick(c, TICK_PSTL_INTRO);
        let f12 = dt * k;
        set_f12(c, f12);
        crate::rideranimbase::call_anim_sequence_advance_track(c, seq, 0, f12.0)?;
        let (time, length) = read_sequence(c, seq, |s| {
            (
                FpuF32::from_f32(s.sub_anims[0].time),
                FpuF32::from_f32(s.sub_anims[0].total_time),
            )
        });
        let ended = length.le(time);
        set_fcc(c, ended);
        let g = gp(c);
        let bank = rd32(c, g + GP_ANIM_BANK);
        if ended {
            // Switch to the looping animation from the start.
            let id = bank_id(c, bank, loop_key);
            crate::track_blend::call_set_track_anim(c, seq, 0, id)?;
            crate::animsequencer::call_set_track_loop(c, seq, 0, 1)?;
            let f12 = FpuF32::ZERO;
            set_f12(c, f12);
            crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, f12.0)?;
            1
        } else {
            0
        }
    } else {
        let k = tick(c, TICK_PSTL_PLAIN);
        let f12 = dt * k;
        set_f12(c, f12);
        crate::rideranimbase::call_anim_sequence_advance_track(c, seq, 0, f12.0)?;
        seq
    };
    let k = tick(c, TICK_PSTL_FADE);
    fade_tail(c, list, seq, dt * k, 0, a2, a3)
}

/// `void RiderAnim_SaveState(RiderAnim *self, cStream *s)` (0x104d68): `s->write(self, 0x50)`
/// (slot `+8` of the stream's vtable), then `AnimSeqList_Save(lists + 8 * i, s)` for the six
/// sequence lists (`self->0x50`). `a2` stays `0x50` for every call and `a3` is passed through.
/// Event delivery inside the loop is not reproduced. Returns 0 (what the loop test leaves).
pub fn save_state(c: &mut Cpu, this: u32, stream: u32, a3_stale: u32) -> R<u32> {
    // The stream's `write` reads the controller's first 0x50 bytes through the pointer.
    c.peek_span(this, RA_STATE_BYTES, |c| {
        crate::call::gvcall(
            c,
            stream,
            0,
            STREAM_WRITE_SLOT,
            &[this, RA_STATE_BYTES, a3_stale],
        )
    })?;
    for i in 0..RA_SEQ_LIST_COUNT {
        let lists = read_anim(c, this, |a| a.sequencer);
        crate::animsequencer::call_list_save(c, lists.wrapping_add(i << 3), stream)?;
    }
    Ok(0)
}

/// `void RiderAnim_LoadState(RiderAnim *self, Stream *s)` (0x104de0): `s->read(self, 0x50)`
/// (slot `+0x10`), then for each of the six lists `AnimSeqList_Clear` and
/// `AnimSeqList_Load(list, s)`. `a1` of the clear is `self` the first time and the stream
/// afterwards (the register the previous load left), `a2` stays `0x50`, `a3` is passed through.
/// Returns 0.
pub fn load_state(c: &mut Cpu, this: u32, stream: u32, a3_stale: u32) -> R<u32> {
    // The stream's `read` fills the controller's first 0x50 bytes through the pointer.
    c.lend_span(this, RA_STATE_BYTES, |c| {
        crate::call::gvcall(
            c,
            stream,
            0,
            STREAM_READ_SLOT,
            &[this, RA_STATE_BYTES, a3_stale],
        )
    })?;
    for i in 0..RA_SEQ_LIST_COUNT {
        let lists = read_anim(c, this, |a| a.sequencer);
        let _a1 = if i == 0 { this } else { stream };
        crate::animsequencer::call_list_clear(c, lists.wrapping_add(i << 3))?;
        let lists = read_anim(c, this, |a| a.sequencer);
        crate::animsequencer::call_list_load(c, lists.wrapping_add(i << 3), stream)?;
    }
    Ok(0)
}

/// `void RiderAnim_PlayEventSound(RiderAnim *a, u16 event)` (0x104cc8): when the animation has
/// a sound owner (`+0x60`), `OnAnimSoundEvent(audio (gp + 0x410), owner, event & 0xffff)`.
/// Returns the callee's result, or 0 (the owner) without one.
pub fn play_event_sound(c: &mut Cpu, this: u32, event: u32, a3_stale: u32) -> R<u32> {
    let owner = rider_of(c, this);
    if owner == 0 {
        return Ok(0);
    }
    let g = gp(c);
    let audio = rd32(c, g + GP_AUDIO);
    gcall(
        c,
        ON_ANIM_SOUND_EVENT,
        [audio, owner, event & 0xffff, a3_stale],
    )
}

// --- The sequence-end handlers (`(anim, list, seq)` and the stale `a3`). ---------------------

/// `RiderAnim_SeqEndType00` (0x104ca0): `AnimSeqList_Remove(list, seq)` (`a2` and `a3` stay
/// what the caller passed); returns `0x1b6`, "sequence ended".
pub fn seq_end_type00(c: &mut Cpu, _anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    crate::skeleton::call_remove(c, list, seq)?;
    Ok(SEQ_ENDED)
}

/// `AnimController_ReplaceSequence(anim, list, seq, id)`, as the one-line end handlers do.
fn replace_with(c: &mut Cpu, anim: u32, list: u32, seq: u32, id: u32) -> R<u32> {
    crate::rideranimbase::call_anim_controller_replace_sequence(c, anim, list, seq, id)
}

/// `RiderAnim_ClearFlagsAndPlayAnim(anim, list, seq, id)`, as the end handlers do.
fn clear_and_play(c: &mut Cpu, anim: u32, _list: u32, seq: u32, id: u32) -> R<u32> {
    crate::rideranimbase::call_rider_anim_clear_flags_and_play_anim(c, anim, seq, id)
}

/// `RiderAnim_SeqEndType01` (0x104a40): replace the ended sequence with animation 0x11f.
pub fn seq_end_type01(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    replace_with(c, anim, list, seq, 0x11f)
}

/// `RiderAnim_SeqEndType02` (0x104a60): the handler for states 0x10d..=0x11e; each state maps
/// (the jump table, [`SEQ_END02_ANIMS`]) to `AnimController_ReplaceSequence(anim, list, seq,
/// id)` with the state's animation id, or returns `0x1b6` without a call (two states, and every
/// state outside the table).
pub fn seq_end_type02(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    let state = seq_id(c, seq);
    let index = state.wrapping_sub(SEQ_END02_FIRST_STATE);
    let id = SEQ_END02_ANIMS.get(index as usize).copied().unwrap_or(0);
    if id == 0 {
        return Ok(SEQ_ENDED);
    }
    replace_with(c, anim, list, seq, id)
}

/// `RiderAnim_SeqEndType03` (0x104b78): replace the ended sequence with animation 5.
pub fn seq_end_type03(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    replace_with(c, anim, list, seq, 0x5)
}

/// `RiderAnim_SeqEndType04` (0x104c18): always plays animation 5.
pub fn seq_end_type04(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    clear_and_play(c, anim, list, seq, 0x5)
}

/// `RiderAnim_SeqEndType05` (0x104b48): animation 0x1b4 when the rider animation has an actor
/// (`+0x64`), 0x11f otherwise.
pub fn seq_end_type05(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    let id = if read_anim(c, anim, |a| a.fe_rider) != 0 {
        0x1b4
    } else {
        0x11f
    };
    clear_and_play(c, anim, list, seq, id)
}

/// `RiderAnim_SeqEndType06` (0x104c38): animation 0x14 for state 0x45, 0x13 for 0x46, else 0x12.
pub fn seq_end_type06(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    let id = match seq_id(c, seq) {
        0x45 => 0x14,
        0x46 => 0x13,
        _ => 0x12,
    };
    clear_and_play(c, anim, list, seq, id)
}

/// `RiderAnim_SeqEndType07` (0x104b98): replace the ended sequence with animation 3.
pub fn seq_end_type07(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    replace_with(c, anim, list, seq, 0x3)
}

/// `RiderAnim_SeqEndType08` (0x104bb8): replace the ended sequence with animation 0x13.
pub fn seq_end_type08(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    replace_with(c, anim, list, seq, 0x13)
}

/// `RiderAnim_SeqEndType09` (0x104bd8): animation 0x1c when the rider's `press_mode` is 1,
/// else 0x24.
pub fn seq_end_type09(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    let rider = rider_of(c, anim);
    let id = if read_rider(c, rider, |r| r.press_mode) == 1 {
        0x1c
    } else {
        0x24
    };
    clear_and_play(c, anim, list, seq, id)
}

/// `RiderAnim_SeqEndType0A` (0x104c80): plays animation 0x1b2.
pub fn seq_end_type0a(c: &mut Cpu, anim: u32, list: u32, seq: u32, _a3: u32) -> R<u32> {
    clear_and_play(c, anim, list, seq, 0x1b2)
}

// --- The remaining per-type updates. -----------------------------------------------------------

/// `int RiderAnim_ScrubSeq(RiderAnim *self, AnimSeqList *list, AnimSequence *seq, int key_pos,
/// int key_neg, float dt, float v)` (0x103be0): track 0 plays the bank animation `key_pos`
/// (`v >= 0`) or `key_neg` (`v < 0`, with `v` negated) positioned at `|v| * seq->0x10`; then the
/// weight fade advances by `dt * (1/60)` and the sequence leaves `list` once faded (returns 1,
/// else 0). `a3` stays `key_pos`, `a2` is the animation id.
pub fn scrub_seq(
    c: &mut Cpu,
    list: u32,
    seq: u32,
    key_pos: u32,
    key_neg: u32,
    dt: FpuF32,
    v: FpuF32,
) -> R<u32> {
    let backwards = c_lt_s(c, v, FpuF32::ZERO);
    let g = gp(c);
    let bank = rd32(c, g + GP_ANIM_BANK);
    let (key, pos) = if backwards {
        (key_neg, -v)
    } else {
        (key_pos, v)
    };
    let id = bank_id(c, bank, key);
    crate::track_blend::call_set_track_anim(c, seq, 0, id)?;
    let speed = seq_length0(c, seq);
    let f12 = pos * speed;
    set_f12(c, f12);
    crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, f12.0)?;
    let k = tick(c, TICK_SCRUB);
    fade_tail(c, list, seq, dt * k, 0, id, key_pos)
}

/// `int RiderAnim_UpdateSeqType0B(RiderAnim *self, AnimSeqList *list, AnimSequence *seq, float
/// dt)` (0x1043f8): the state's bank animation (keys [`SEQ0B_KEYS`] by `state - 0x129`, else
/// 0xa5) goes on looping track 1, weighted `w = 0.25 + 0.75 * m` against track 0 (`1 - w`),
/// `m` the larger lean magnitude clamped to [0, 1] (the compares latch FCC); track 0's time is
/// `m * seq->0x10`, track 1 advances by `dt * (1/60)`; then the fade (returns 1 when the
/// sequence left `list`, else 0).
pub fn update_seq_type0b(
    c: &mut Cpu,
    this: u32,
    list: u32,
    seq: u32,
    dt: FpuF32,
    a3: u32,
) -> R<u32> {
    let state = seq_id(c, seq);
    let key = SEQ0B_KEYS
        .get(state.wrapping_sub(SEQ0B_FIRST_STATE) as usize)
        .copied()
        .unwrap_or(0xa5);
    let g = gp(c);
    let bank = rd32(c, g + GP_ANIM_BANK);
    let id = bank_id(c, bank, key);
    crate::track_blend::call_set_track_anim(c, seq, 1, id)?;
    crate::animsequencer::call_set_track_loop(c, seq, 1, 1)?;

    // m = max(|a|, |b|), clamped to [0, 1].
    let actor = rider_of(c, this);
    let (a, b) = read_rider(c, actor, |r| (r.slewed[13].cur, r.slewed[14].cur));
    let a = FpuF32::from_f32(a).abs();
    let b = FpuF32::from_f32(b).abs();
    let m = if c_lt_s(c, a, b) { b } else { a };
    let in_range = FpuF32::ZERO.le(m);
    set_fcc(c, in_range);
    let m = if in_range {
        m.min(FpuF32::ONE)
    } else {
        FpuF32::ZERO
    };

    // Track 0 gets 1 - w, track 1 gets w.
    let w = m * FpuF32(0x3f40_0000) + FpuF32(0x3e80_0000);
    set_f12(c, FpuF32::ONE - w);
    crate::animsequencer::call_set_track_weight(c, seq, 0, c.f[12])?;
    set_f12(c, w);
    crate::animsequencer::call_set_track_weight(c, seq, 1, c.f[12])?;

    // Track 0 is positioned by m, track 1 advances by dt.
    let speed = seq_length0(c, seq);
    let f12 = m * speed;
    set_f12(c, f12);
    crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, f12.0)?;
    let k = tick(c, TICK_TYPE0B);
    let step = dt * k;
    let f12 = step;
    set_f12(c, f12);
    crate::rideranimbase::call_anim_sequence_advance_track(c, seq, 1, f12.0)?;
    fade_tail(c, list, seq, step, 1, 1, a3)
}

/// `int RiderAnim_UpdateSeqType08(RiderAnim *self, AnimSeqList *list, AnimSequence *seq, float
/// dt)` (0x1045d8): track 0's time is `seq->0x10 * rider->data->scale` (`rider_handler`, `+
/// 0x2a0`); then the fade (returns 1 when the sequence left `list`, else 0).
pub fn update_seq_type08(
    c: &mut Cpu,
    this: u32,
    list: u32,
    seq: u32,
    dt: FpuF32,
    a3: u32,
) -> R<u32> {
    let rider = rider_of(c, this);
    let speed = seq_length0(c, seq);
    let data = read_rider(c, rider, |r| r.rider_handler);
    let scale = FpuF32::from_f32(read_gate_control(c, data + GATE_CONTROL, |g| {
        g.gate_anticipate
    }));
    let f12 = speed * scale;
    set_f12(c, f12);
    crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, f12.0)?;
    let k = tick(c, TICK_TYPE08);
    fade_tail(c, list, seq, dt * k, 0, seq, a3)
}

/// `int RiderAnim_UpdateSeqType0E(RiderAnim *self, AnimSeqList *list, AnimSequence *seq, float
/// dt)` (0x104728): track 0's time is `t * seq->0x10` with `t` the rider's value (`+0x268`), or
/// `1 - value` clamped to [0, 1] for the states 0x19 and 0x21 (the compare latches FCC); then
/// the fade (returns 1 when the sequence left `list`, else 0).
pub fn update_seq_type0e(
    c: &mut Cpu,
    this: u32,
    list: u32,
    seq: u32,
    dt: FpuF32,
    a3: u32,
) -> R<u32> {
    let state = seq_id(c, seq);
    let rider = rider_of(c, this);
    let value = FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[10].cur));
    let t = if state == 0x19 || state == 0x21 {
        let inv = FpuF32::ONE - value;
        let in_range = FpuF32::ZERO.le(inv);
        set_fcc(c, in_range);
        if in_range {
            inv.min(FpuF32::ONE)
        } else {
            FpuF32::ZERO
        }
    } else {
        value
    };
    let speed = seq_length0(c, seq);
    let f12 = t * speed;
    set_f12(c, f12);
    crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, f12.0)?;
    let k = tick(c, TICK_TYPE0E);
    fade_tail(c, list, seq, dt * k, 0, seq, a3)
}

/// `int RiderAnim_UpdateSeqType0D(RiderAnim *self, AnimSeqList *list, AnimSequence *seq, float
/// dt)` (0x1047f0): track 0's time is `t * seq->0x10`, `t = |rider value (+0x280)|` (`1 - |value|`
/// for the states 0x25 and 0x26) clamped to [0, 1] (the compare latches FCC); then the fade
/// (returns 1 when the sequence left `list`, else 0).
pub fn update_seq_type0d(
    c: &mut Cpu,
    this: u32,
    list: u32,
    seq: u32,
    dt: FpuF32,
    a3: u32,
) -> R<u32> {
    let state = seq_id(c, seq);
    let rider = rider_of(c, this);
    let mag = FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[12].cur)).abs();
    let t = if state == 0x25 || state == 0x26 {
        FpuF32::ONE - mag
    } else {
        mag
    };
    let in_range = FpuF32::ZERO.le(t);
    set_fcc(c, in_range);
    let t = if in_range {
        t.min(FpuF32::ONE)
    } else {
        FpuF32::ZERO
    };
    let speed = seq_length0(c, seq);
    let f12 = t * speed;
    set_f12(c, f12);
    crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, f12.0)?;
    let k = tick(c, TICK_TYPE0D);
    fade_tail(c, list, seq, dt * k, 0, seq, a3)
}

// --- Register adapters (the override table). -----------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Adapter of a per-type update `(self, list, seq)`.
macro_rules! a_type {
    ($name:ident, $f:path) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let (this, list, seq) = (arg(c, 0), arg(c, 1), arg(c, 2));
            let r = $f(c, this, list, seq);
            done(c, ra, r);
        }
    };
}

a_type!(a_update_seq_type03, update_seq_type03);
a_type!(a_update_seq_type04, update_seq_type04);
a_type!(a_update_seq_type05, update_seq_type05);
a_type!(a_update_seq_type06, update_seq_type06);
a_type!(a_update_seq_type0a, update_seq_type0a);
a_type!(a_update_seq_type0c, update_seq_type0c);
a_type!(a_update_seq_type09, update_seq_type09);
a_type!(a_update_seq_type0f, update_seq_type0f);

/// Adapter of a one-shot update `(anim, list, seq, a3, f12 = dt)`.
macro_rules! a_one_shot {
    ($name:ident, $f:path) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let (list, seq, a3) = (arg(c, 1), arg(c, 2), arg(c, 3));
            let dt = farg(c, 0);
            let r = $f(c, list, seq, dt, a3);
            done(c, ra, r);
        }
    };
}

a_one_shot!(a_seq_type02_update, seq_type02_update);
a_one_shot!(a_seq_type00_update, seq_type00_update);
a_one_shot!(a_seq_type01_update, seq_type01_update);

fn a_update_seq_type07(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, list, seq, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let dt = farg(c, 0);
    let r = update_seq_type07(c, this, list, seq, dt, a3);
    done(c, ra, r);
}

fn a_set_rider(c: &mut Cpu) {
    let (this, rider) = (arg(c, 0), arg(c, 1));
    let r = set_rider(c, this, rider);
    set_ret(c, r);
    ret(c);
}

fn a_set_actor(c: &mut Cpu) {
    let (this, actor) = (arg(c, 0), arg(c, 1));
    let r = set_actor(c, this, actor);
    set_ret(c, r);
    ret(c);
}

fn a_v04(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, event, a3) = (arg(c, 0), arg(c, 1), arg(c, 3));
    let r = v04(c, this, event, a3);
    done(c, ra, r);
}

fn a_blend_seq2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (list, seq, key_neg, key_mid, key_pos) =
        (arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4), arg(c, 5));
    let (dt, v) = (farg(c, 0), farg(c, 1));
    let r = blend_seq2(c, list, seq, key_neg, key_mid, key_pos, dt, v);
    done(c, ra, r);
}

fn a_blend_seq4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (list, seq) = (arg(c, 1), arg(c, 2));
    let keys = [arg(c, 3), arg(c, 4), arg(c, 5), arg(c, 6), arg(c, 7)];
    let (dt, v) = (farg(c, 0), farg(c, 1));
    let r = blend_seq4(c, list, seq, keys, dt, v);
    done(c, ra, r);
}

fn a_update_sequence(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (anim, list, seq, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let dt = farg(c, 0);
    let r = update_sequence(c, anim, list, seq, a3, dt);
    done(c, ra, r);
}

fn a_v03(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (anim, seq_end, out, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let r = v03(c, anim, seq_end, out, a3);
    done(c, ra, r);
}

fn a_fire_sound_events(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, anim, a3) = (arg(c, 0), arg(c, 1), arg(c, 3));
    let r = fire_sound_events(c, this, anim, a3);
    done(c, ra, r);
}

// --- Adapters of the second list. ----------------------------------------------------------------

fn a_play_seq_then_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (list, seq, intro, loop_key) = (arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    let dt = farg(c, 0);
    let r = play_seq_then_loop(c, list, seq, intro, loop_key, dt);
    done(c, ra, r);
}

/// Adapter of `(self, stream, a3)` (`SaveState`, `LoadState`) and `(self, event, a3)`.
macro_rules! a_this_arg {
    ($name:ident, $f:path) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let (this, x, a3) = (arg(c, 0), arg(c, 1), arg(c, 3));
            let r = $f(c, this, x, a3);
            done(c, ra, r);
        }
    };
}

a_this_arg!(a_save_state, save_state);
a_this_arg!(a_load_state, load_state);
a_this_arg!(a_play_event_sound, play_event_sound);

/// Adapter of a sequence-end handler `(anim, list, seq, a3)`.
macro_rules! a_end {
    ($name:ident, $f:path) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let (anim, list, seq, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
            let r = $f(c, anim, list, seq, a3);
            done(c, ra, r);
        }
    };
}

a_end!(a_seq_end_type00, seq_end_type00);
a_end!(a_seq_end_type01, seq_end_type01);
a_end!(a_seq_end_type02, seq_end_type02);
a_end!(a_seq_end_type03, seq_end_type03);
a_end!(a_seq_end_type04, seq_end_type04);
a_end!(a_seq_end_type05, seq_end_type05);
a_end!(a_seq_end_type06, seq_end_type06);
a_end!(a_seq_end_type07, seq_end_type07);
a_end!(a_seq_end_type08, seq_end_type08);
a_end!(a_seq_end_type09, seq_end_type09);
a_end!(a_seq_end_type0a, seq_end_type0a);

fn a_scrub_seq(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (list, seq, key_pos, key_neg) = (arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    let (dt, v) = (farg(c, 0), farg(c, 1));
    let r = scrub_seq(c, list, seq, key_pos, key_neg, dt, v);
    done(c, ra, r);
}

/// Adapter of a per-type update `(self, list, seq, a3, f12 = dt)`.
macro_rules! a_type_dt {
    ($name:ident, $f:path) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let (this, list, seq, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
            let dt = farg(c, 0);
            let r = $f(c, this, list, seq, dt, a3);
            done(c, ra, r);
        }
    };
}

a_type_dt!(a_update_seq_type0b, update_seq_type0b);
a_type_dt!(a_update_seq_type08, update_seq_type08);
a_type_dt!(a_update_seq_type0e, update_seq_type0e);
a_type_dt!(a_update_seq_type0d, update_seq_type0d);

/// The replacements of this unit: (address, adapter, name).
/// RiderAnim_SetRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_rider(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00104d38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_rider)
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
        let (this, rider) = (x0, x1);
        let r = set_rider(c, this, rider);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderAnim_FireSoundEvents called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fire_sound_events(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00103aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fire_sound_events)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, 0, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (this, anim, a3) = (x0, x1, x3);
        let r = fire_sound_events(c, this, anim, a3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderAnim_PlayEventSound called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_play_event_sound(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00104cc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_play_event_sound)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, 0, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (this, x, a3) = (x0, x1, x3);
        let r = play_event_sound(c, this, x, a3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_36a0, a_update_sequence, "RiderAnim_UpdateSequence"),
    (0x0010_3918, a_v03, "RiderAnim_v03"),
    (
        0x0010_4110,
        a_update_seq_type03,
        "RiderAnim_UpdateSeqType03",
    ),
    (
        0x0010_4178,
        a_update_seq_type04,
        "RiderAnim_UpdateSeqType04",
    ),
    (
        0x0010_4238,
        a_update_seq_type05,
        "RiderAnim_UpdateSeqType05",
    ),
    (
        0x0010_42a8,
        a_update_seq_type06,
        "RiderAnim_UpdateSeqType06",
    ),
    (
        0x0010_42e0,
        a_update_seq_type0a,
        "RiderAnim_UpdateSeqType0A",
    ),
    (
        0x0010_45b8,
        a_update_seq_type0c,
        "RiderAnim_UpdateSeqType0C",
    ),
    (
        0x0010_4660,
        a_update_seq_type09,
        "RiderAnim_UpdateSeqType09",
    ),
    (
        0x0010_46b0,
        a_update_seq_type0f,
        "RiderAnim_UpdateSeqType0F",
    ),
    (0x0010_4d38, a_set_rider, "RiderAnim_SetRider"),
    (0x0010_4d50, a_set_actor, "RiderAnim_SetActor"),
    (
        0x0010_49c0,
        a_seq_type02_update,
        "RiderAnim_UpdateSeqType02",
    ),
    (
        0x0010_3aa0,
        a_fire_sound_events,
        "RiderAnim_FireSoundEvents",
    ),
    (0x0010_3e28, a_blend_seq4, "RiderAnim_BlendSeq4"),
    (
        0x0010_48c0,
        a_seq_type00_update,
        "RiderAnim_UpdateSeqType00",
    ),
    (0x0010_3cc8, a_blend_seq2, "RiderAnim_BlendSeq2"),
    (
        0x0010_4358,
        a_update_seq_type07,
        "RiderAnim_UpdateSeqType07",
    ),
    (
        0x0010_4940,
        a_seq_type01_update,
        "RiderAnim_UpdateSeqType01",
    ),
    (0x0010_4cf8, a_v04, "RiderAnim_v04"),
    (
        0x0010_3ff8,
        a_play_seq_then_loop,
        "RiderAnim_PlaySeqThenLoop",
    ),
    (0x0010_4d68, a_save_state, "RiderAnim_SaveState"),
    (0x0010_4a60, a_seq_end_type02, "RiderAnim_SeqEndType02"),
    (0x0010_4b48, a_seq_end_type05, "RiderAnim_SeqEndType05"),
    (0x0010_4c18, a_seq_end_type04, "RiderAnim_SeqEndType04"),
    (0x0010_4ca0, a_seq_end_type00, "RiderAnim_SeqEndType00"),
    (0x0010_3be0, a_scrub_seq, "RiderAnim_ScrubSeq"),
    (
        0x0010_43f8,
        a_update_seq_type0b,
        "RiderAnim_UpdateSeqType0B",
    ),
    (
        0x0010_45d8,
        a_update_seq_type08,
        "RiderAnim_UpdateSeqType08",
    ),
    (
        0x0010_4728,
        a_update_seq_type0e,
        "RiderAnim_UpdateSeqType0E",
    ),
    (
        0x0010_47f0,
        a_update_seq_type0d,
        "RiderAnim_UpdateSeqType0D",
    ),
    (0x0010_4a40, a_seq_end_type01, "RiderAnim_SeqEndType01"),
    (0x0010_4b78, a_seq_end_type03, "RiderAnim_SeqEndType03"),
    (0x0010_4b98, a_seq_end_type07, "RiderAnim_SeqEndType07"),
    (0x0010_4bb8, a_seq_end_type08, "RiderAnim_SeqEndType08"),
    (0x0010_4bd8, a_seq_end_type09, "RiderAnim_SeqEndType09"),
    (0x0010_4c38, a_seq_end_type06, "RiderAnim_SeqEndType06"),
    (0x0010_4c80, a_seq_end_type0a, "RiderAnim_SeqEndType0A"),
    (0x0010_4cc8, a_play_event_sound, "RiderAnim_PlayEventSound"),
    (0x0010_4de0, a_load_state, "RiderAnim_LoadState"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, put_words};

    /// The rider offsets the fixtures write raw.
    const RIDER_FLIP: u32 = 0x320;
    const RIDER_BLEND_1FC: u32 = 0x1fc;
    const RIDER_BLEND_214: u32 = 0x214;
    const RIDER_BLEND_238: u32 = 0x238;
    const RIDER_BLEND_244: u32 = 0x244;
    const RIDER_BLEND_274: u32 = 0x274;
    const RIDER_SPEED_A: u32 = 0x2b0;
    const RIDER_SPEED_B: u32 = 0x2a4;
    const RIDER_EVENT_FLAGS: u32 = 0x364;
    const RIDER_SOUND_PENDING: u32 = 0x874;
    const RIDER_SOUND_COUNT: u32 = 0x87c;
    const RIDER_ID: u32 = 0x780;
    const RIDER_LEAN_A: u32 = 0x28c;
    const RIDER_LEAN_B: u32 = 0x298;
    const RIDER_DATA: u32 = 0x77c;
    const RIDER_VALUE_0E: u32 = 0x268;
    const RIDER_VALUE_0D: u32 = 0x280;
    const RIDER_MODE: u32 = 0x330;

    const SEEDS: u32 = 300;
    const SALT: u64 = 0x7a1d_0000;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6f00;
    /// The gate of the fake callees, their log counter, per-callee call counters and answers.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x7a1d_0042;
    const LOGN: u32 = DATA + 0x5004;
    const CNT: u32 = DATA + 0x5040;
    const ANS: u32 = DATA + 0x5140;
    /// The log the fakes write (tag and `t0..t3` of each call, which the call log does not
    /// carry) so that the RAM comparison checks the `t` registers too.
    const FLOG: u32 = DATA + 0x5400;
    /// The objects: the rider animation, an outer object, the rider/actor, the board, the
    /// sequence, the animation table entry, the end-result block, the bank set, a bank, its
    /// sequences and events, and the rider animation bank.
    const SELF: u32 = DATA + 0x100;
    const THIS: u32 = DATA + 0x600;
    const ACTOR: u32 = DATA + 0x1000;
    const BOARD: u32 = DATA + 0x1a00;
    const SEQ: u32 = DATA + 0x2000;
    const ENTRY: u32 = DATA + 0x2100;
    const OUT: u32 = DATA + 0x2200;
    const BANKARR: u32 = DATA + 0x3000;
    const BANK0: u32 = DATA + 0x3100;
    const SEQS: u32 = DATA + 0x3200;
    const EVENTS: u32 = DATA + 0x3400;
    const BANKR: u32 = DATA + 0x3800;
    const EVMAP: u32 = DATA + 0x4a00;

    /// The jump tables of the generated bodies, as in the image: the labels inside
    /// `RiderAnim_UpdateSequence` (`0x456950`, 16 entries) and `RiderAnim_v03` (`0x456990`, 11
    /// entries; the word after them is 0).
    const JT_TYPES: [u32; 16] = [
        0x0010_3700,
        0x0010_371c,
        0x0010_3738,
        0x0010_3754,
        0x0010_3770,
        0x0010_378c,
        0x0010_37a8,
        0x0010_37c4,
        0x0010_37e0,
        0x0010_37fc,
        0x0010_3818,
        0x0010_3834,
        0x0010_3850,
        0x0010_386c,
        0x0010_3888,
        0x0010_38a4,
    ];
    const JT_ENDS: [u32; 11] = [
        0x0010_3978,
        0x0010_3990,
        0x0010_39a8,
        0x0010_39c0,
        0x0010_39d8,
        0x0010_39f0,
        0x0010_3a08,
        0x0010_3a20,
        0x0010_3a38,
        0x0010_3a50,
        0x0010_3a68,
    ];

    // The tags of the fake callees.
    const T_GET_ENTRY: u32 = 0;
    const T_ADVANCE: u32 = 5;
    const T_FADE: u32 = 6;
    const T_FLAGS_TEST: u32 = 13;
    const T_FLAGS_TEST2: u32 = 14;
    const T_SEQ_TYPES: u32 = 29;
    const NTAGS: u32 = 45;

    /// A gated fake callee: logs the registers the call log lacks, answers by tag.
    fn answer(c: &mut Cpu, tag: u32, bit: bool) {
        let n = c.bus.read32(CNT + 4 * tag);
        c.bus.write32(CNT + 4 * tag, n + 1);
        let k = c.bus.read32(LOGN);
        c.bus.write32(LOGN, k + 1);
        let at = FLOG + 0x20 * (k % 64);
        c.bus.write32(at, tag);
        for (i, r) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write32(at + 4 + 4 * i as u32, c.g[r][0] as u32);
        }
        let ans = c.bus.read32(ANS + 4 * tag);
        let v = if bit { (ans >> (n % 32)) & 1 } else { ans };
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! fakes_list {
        ($(($tag:expr, $bit:expr, $shard:ident, $slot:ident, $gen:ident, $name:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    answer(c, $tag, $bit);
                }
            )*

            /// Hook the fakes into their override slots (once per process) and gate them on
            /// for this machine.
            fn arm(c: &mut Cpu) {
                let slots: Vec<(u32, fn(&mut Cpu))> = vec![$((
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name as fn(&mut Cpu),)),*];
                for (slot, f) in slots {
                    hook(slot, f);
                }
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fakes_list![
        (
            0,
            false,
            s10,
            OVERRIDE_003115C8,
            f_003115c8__generated,
            fake_get_entry
        ),
        (
            1,
            false,
            s00,
            OVERRIDE_00103CC8,
            f_00103cc8__generated,
            fake_blend2
        ),
        (
            2,
            false,
            s00,
            OVERRIDE_00103E28,
            f_00103e28__generated,
            fake_blend4
        ),
        (
            3,
            false,
            s00,
            OVERRIDE_00103BE0,
            f_00103be0__generated,
            fake_scrub
        ),
        (
            4,
            false,
            s00,
            OVERRIDE_00103FF8,
            f_00103ff8__generated,
            fake_pstl
        ),
        (
            5,
            false,
            s10,
            OVERRIDE_003135B0,
            f_003135b0__generated,
            fake_advance
        ),
        (
            6,
            false,
            s10,
            OVERRIDE_00313800,
            f_00313800__generated,
            fake_fade
        ),
        (
            7,
            false,
            s10,
            OVERRIDE_003145F8,
            f_003145f8__generated,
            fake_list_remove
        ),
        (
            8,
            false,
            s10,
            OVERRIDE_00313C50,
            f_00313c50__generated,
            fake_set_anim
        ),
        (
            9,
            false,
            s10,
            OVERRIDE_00313CF0,
            f_00313cf0__generated,
            fake_set_time
        ),
        (
            10,
            false,
            s10,
            OVERRIDE_00313D28,
            f_00313d28__generated,
            fake_set_weight
        ),
        (
            11,
            false,
            s10,
            OVERRIDE_00313D40,
            f_00313d40__generated,
            fake_set_loop
        ),
        (
            12,
            false,
            s01,
            OVERRIDE_00144670,
            f_00144670__generated,
            fake_flags_clear
        ),
        (
            13,
            true,
            s01,
            OVERRIDE_001446A0,
            f_001446a0__generated,
            fake_flags_test
        ),
        (
            14,
            true,
            s01,
            OVERRIDE_001446B8,
            f_001446b8__generated,
            fake_flags_test2
        ),
        (
            15,
            false,
            s00,
            OVERRIDE_00104CC8,
            f_00104cc8__generated,
            fake_play_sound
        ),
        (
            16,
            false,
            s00,
            OVERRIDE_00103AA0,
            f_00103aa0__generated,
            fake_fire
        ),
        (
            17,
            false,
            s10,
            OVERRIDE_00311710,
            f_00311710__generated,
            fake_pick
        ),
        (
            18,
            false,
            s00,
            OVERRIDE_00104CA0,
            f_00104ca0__generated,
            fake_end00
        ),
        (
            19,
            false,
            s00,
            OVERRIDE_00104A40,
            f_00104a40__generated,
            fake_end01
        ),
        (
            20,
            false,
            s00,
            OVERRIDE_00104A60,
            f_00104a60__generated,
            fake_end02
        ),
        (
            21,
            false,
            s00,
            OVERRIDE_00104B78,
            f_00104b78__generated,
            fake_end03
        ),
        (
            22,
            false,
            s00,
            OVERRIDE_00104C18,
            f_00104c18__generated,
            fake_end04
        ),
        (
            23,
            false,
            s00,
            OVERRIDE_00104B48,
            f_00104b48__generated,
            fake_end05
        ),
        (
            24,
            false,
            s00,
            OVERRIDE_00104C38,
            f_00104c38__generated,
            fake_end06
        ),
        (
            25,
            false,
            s00,
            OVERRIDE_00104B98,
            f_00104b98__generated,
            fake_end07
        ),
        (
            26,
            false,
            s00,
            OVERRIDE_00104BB8,
            f_00104bb8__generated,
            fake_end08
        ),
        (
            27,
            false,
            s00,
            OVERRIDE_00104BD8,
            f_00104bd8__generated,
            fake_end09
        ),
        (
            28,
            false,
            s00,
            OVERRIDE_00104C80,
            f_00104c80__generated,
            fake_end0a
        ),
        (
            29,
            false,
            s00,
            OVERRIDE_001048C0,
            f_001048c0__generated,
            fake_type00
        ),
        (
            30,
            false,
            s00,
            OVERRIDE_00104940,
            f_00104940__generated,
            fake_type01
        ),
        (
            31,
            false,
            s00,
            OVERRIDE_001049C0,
            f_001049c0__generated,
            fake_type02
        ),
        (
            32,
            false,
            s00,
            OVERRIDE_00104110,
            f_00104110__generated,
            fake_type03
        ),
        (
            33,
            false,
            s00,
            OVERRIDE_00104178,
            f_00104178__generated,
            fake_type04
        ),
        (
            34,
            false,
            s00,
            OVERRIDE_00104238,
            f_00104238__generated,
            fake_type05
        ),
        (
            35,
            false,
            s00,
            OVERRIDE_001042A8,
            f_001042a8__generated,
            fake_type06
        ),
        (
            36,
            false,
            s00,
            OVERRIDE_00104358,
            f_00104358__generated,
            fake_type07
        ),
        (
            37,
            false,
            s00,
            OVERRIDE_001045D8,
            f_001045d8__generated,
            fake_type08
        ),
        (
            38,
            false,
            s00,
            OVERRIDE_00104660,
            f_00104660__generated,
            fake_type09
        ),
        (
            39,
            false,
            s00,
            OVERRIDE_001042E0,
            f_001042e0__generated,
            fake_type0a
        ),
        (
            40,
            false,
            s00,
            OVERRIDE_001043F8,
            f_001043f8__generated,
            fake_type0b
        ),
        (
            41,
            false,
            s00,
            OVERRIDE_001045B8,
            f_001045b8__generated,
            fake_type0c
        ),
        (
            42,
            false,
            s00,
            OVERRIDE_001047F0,
            f_001047f0__generated,
            fake_type0d
        ),
        (
            43,
            false,
            s00,
            OVERRIDE_00104728,
            f_00104728__generated,
            fake_type0e
        ),
        (
            44,
            false,
            s00,
            OVERRIDE_001046B0,
            f_001046b0__generated,
            fake_type0f
        ),
    ];

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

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
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 12] = [
            0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 0.001, 100.0, -77.25, 127.0, 0.25, -0.25,
        ];
        if r.next_u32() % 9 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 12) as usize].to_bits()
        }
    }

    /// The blend input values: the segment edges and middles of [-1, 1], and strangers.
    fn vf(r: &mut Rng) -> u32 {
        const F: [f32; 14] = [
            -1.0, -0.75, -0.5, -0.25, 0.0, 0.25, 0.5, 0.75, 1.0, -0.5000001, 0.5000001, -2.0, 1.5,
            -0.0,
        ];
        if r.next_u32() % 10 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 14) as usize].to_bits()
        }
    }

    /// The `.lit4` step entries: distinct values near 1/60, so that a wrong offset shows.
    const TICKS: [(u32, f32); 6] = [
        (TICK_TYPE02, 1.0 / 60.0),
        (TICK_TYPE01, 1.0 / 59.0),
        (TICK_TYPE00, 1.0 / 58.0),
        (TICK_TYPE07, 1.0 / 57.0),
        (TICK_BLEND4, 1.0 / 56.0),
        (TICK_BLEND2, 1.0 / 55.0),
    ];

    /// The state every fixture shares: the fakes armed, the `gp` words (bank set, bank, event
    /// map, steps), the two jump tables the generated bodies read, and the fakes' answers.
    fn base(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, GAME_GP + GP_ANIM_BANKS, BANKARR);
        put32(c, GAME_GP + GP_ANIM_BANK, BANKR);
        put32(c, GAME_GP + GP_EVENT_MAP, EVMAP);
        for (off, v) in TICKS {
            put32(c, GAME_GP - off, v.to_bits());
        }
        put_words(c, 0x0045_6950, &JT_TYPES);
        put_words(c, 0x0045_6990, &JT_ENDS);
        for tag in 0..NTAGS {
            let v = r.next_u32();
            put32(c, ANS + 4 * tag, v);
        }
        put32(c, ANS + 4 * T_GET_ENTRY, ENTRY);
        let v = pick(r, &[0, 1]);
        put32(c, ANS + 4 * T_ADVANCE, v);
        let v = pick(r, &[0, 1]);
        put32(c, ANS + 4 * T_FADE, v);
        for t in 0..16 {
            let v = pick(r, &[0, 0, 1, 0x1234]);
            put32(c, ANS + 4 * (T_SEQ_TYPES + t), v);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the shared
    /// state, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
                c.pc = entry;
                base(c, &mut r);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The rider and its floats and flip flag for the per-type updates.
    fn rider_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, SELF + RA_RIDER, ACTOR);
        let v = pick(r, &[0, 1, 0x8000_0000, 7]);
        put32(c, ACTOR + RIDER_FLIP, v);
        for off in [
            RIDER_BLEND_1FC,
            RIDER_BLEND_214,
            RIDER_BLEND_238,
            RIDER_BLEND_244,
            RIDER_BLEND_274,
            RIDER_SPEED_A,
            RIDER_SPEED_B,
        ] {
            let v = rf(r);
            put32(c, ACTOR + off, v);
        }
    }

    /// A per-type update: the rider, a sequence kind from `kinds`, a list pointer and `f12`.
    fn type_fixture(c: &mut Cpu, r: &mut Rng, kinds: &[u32]) {
        rider_fixture(c, r);
        let k = pick(r, kinds);
        put32(c, SEQ + SEQ_ID, k);
        let (list, a3) = (r.next_u32(), r.next_u32());
        args(c, &[SELF, list, SEQ, a3]);
        c.f[12] = rf(r);
    }

    macro_rules! type_test {
        ($test:ident, $old:path, $typed:ident, $entry:expr, $kinds:expr, $doc:expr) => {
            #[doc = $doc]
            #[test]
            fn $test() {
                store_v0!(t, $typed);
                run(t, $entry, &|c, r| type_fixture(c, r, $kinds));
            }
        };
    }

    // Branches: each kind of the dispatch (listed), the blend value negated and not (the flip
    // flag zero and non-zero), and the same `f13` float bits (edge values, now and then
    // arbitrary) into the faked blend; the log checks `a0..a3`, `f12`, `f13` and `t0..t3`.
    type_test!(
        update_seq_type03_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_update_seq_type03,
        0x0010_4110,
        &[7, 0xa, 3, 0],
        "Kinds 7, 0xa and the others."
    );
    type_test!(
        update_seq_type04_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_update_seq_type04,
        0x0010_4178,
        &[6, 8, 0xe, 0xf, 1],
        "Kinds 6, 8, 0xe, 0xf and the others."
    );
    type_test!(
        update_seq_type05_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_update_seq_type05,
        0x0010_4238,
        &[0x12, 0x13, 0],
        "Kinds 0x12, 0x13 and the others."
    );
    type_test!(
        update_seq_type06_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_update_seq_type06,
        0x0010_42a8,
        &[0],
        "The flip flag zero (negated) and non-zero."
    );
    type_test!(
        update_seq_type0a_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_update_seq_type0a,
        0x0010_42e0,
        &[0xda, 0xe2, 0xea, 0],
        "Kinds 0xda, 0xe2, 0xea and the others."
    );
    type_test!(
        update_seq_type0c_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_update_seq_type0c,
        0x0010_45b8,
        &[0],
        "The one path."
    );
    type_test!(
        update_seq_type09_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_update_seq_type09,
        0x0010_4660,
        &[0x2d, 0, 5],
        "Kind 0x2d and the others."
    );

    /// `x` at `+0x274` below, at and above the clamp edges (`2x - 1` < -1, in range, > 1).
    #[test]
    fn update_seq_type0f_boundary() {
        store_v0!(t, a_update_seq_type0f);
        run(t, 0x0010_46b0, &|c, r| {
            type_fixture(c, r, &[0x1c, 0, 9]);
            let stranger = r.next_u32();
            let x = pick(
                r,
                &[
                    (-0.5f32).to_bits(),
                    0.0f32.to_bits(),
                    0.25f32.to_bits(),
                    0.5f32.to_bits(),
                    0.75f32.to_bits(),
                    1.0f32.to_bits(),
                    1.5f32.to_bits(),
                    stranger,
                ],
            );
            put32(c, ACTOR + RIDER_BLEND_274, x);
        });
    }

    /// The rider's id word, the old links; the second case aliases the rider's id word with
    /// the cleared link.
    #[test]
    fn set_rider_boundary() {
        store_v0!(t, a_set_rider);
        run(t, 0x0010_4d38, &|c, r| {
            for off in [RA_RIDER, RA_ACTOR, RA_ID] {
                let v = r.next_u32();
                put32(c, SELF + off, v);
            }
            let v = r.next_u32();
            put32(c, ACTOR + RIDER_ID, v);
            let rider = if r.next_u32() % 4 == 0 {
                SELF + RA_ACTOR - RIDER_ID
            } else if r.next_u32() % 4 == 0 {
                SELF + RA_ID - RIDER_ID
            } else {
                ACTOR
            };
            args(c, &[SELF, rider]);
        });
    }

    /// As `set_rider`, with the actor's id word at `+8`.
    #[test]
    fn set_actor_boundary() {
        store_v0!(t, a_set_actor);
        run(t, 0x0010_4d50, &|c, r| {
            for off in [RA_RIDER, RA_ACTOR, RA_ID] {
                let v = r.next_u32();
                put32(c, SELF + off, v);
            }
            let v = r.next_u32();
            put32(c, ACTOR + ACTOR_ID, v);
            let actor = if r.next_u32() % 4 == 0 {
                SELF + RA_RIDER - ACTOR_ID
            } else if r.next_u32() % 4 == 0 {
                SELF + RA_ID - ACTOR_ID
            } else {
                ACTOR
            };
            args(c, &[SELF, actor]);
        });
    }

    /// A board, else a rider, else neither; the board's and the rider's flags differ.
    #[test]
    fn v04_boundary() {
        store_v0!(t, a_v04);
        run(t, 0x0010_4cf8, &|c, r| {
            let board = pick(r, &[0, BOARD, BOARD]);
            let rider = pick(r, &[0, ACTOR, ACTOR]);
            put32(c, SELF + RA_ACTOR, board);
            put32(c, SELF + RA_RIDER, rider);
            let v = r.next_u32();
            put32(c, BOARD + BOARD_EVENT_FLAGS, v);
            let v = r.next_u32();
            put32(c, ACTOR + RIDER_EVENT_FLAGS, v);
            let (event, a3) = (r.next_u32(), r.next_u32());
            args(c, &[SELF, event, 0, a3]);
        });
    }

    /// The sequence fixture of the one-shot updates and the blends: floats, the animation id
    /// of track 0.
    fn seq_floats(c: &mut Cpu, r: &mut Rng) {
        for off in [SEQ_TIME0, SEQ_LENGTH0, SEQ_SPEED1] {
            let v = rf(r);
            put32(c, SEQ + off, v);
        }
    }

    macro_rules! one_shot_test {
        ($test:ident, $old:path, $typed:ident, $entry:expr, $doc:expr) => {
            #[doc = $doc]
            #[test]
            fn $test() {
                store_v0!(t, $typed);
                run(t, $entry, &|c, r| {
                    let (list, a3) = (r.next_u32(), r.next_u32());
                    args(c, &[SELF, list, SEQ, a3]);
                    c.f[12] = rf(r);
                });
            }
        };
    }

    // Branches (the faked `AdvanceTrack` and `UpdateWeightFade` answer 0 or 1 per seed): the
    // track ended (no fade, removed), not ended and faded (removed), not ended and not faded.
    one_shot_test!(
        seq_type02_update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_type02_update,
        0x0010_49c0,
        "The one-shot update of type 02 (step entry `gp - 0x7f3c`)."
    );
    one_shot_test!(
        seq_type00_update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_type00_update,
        0x0010_48c0,
        "The one-shot update of type 00 (step entry `gp - 0x7f44`)."
    );
    one_shot_test!(
        seq_type01_update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_type01_update,
        0x0010_4940,
        "The one-shot update of type 01 (step entry `gp - 0x7f40`)."
    );

    /// `|a| < |b|` and not (the speeds' signs and sizes), the fade finished or not.
    #[test]
    fn update_seq_type07_boundary() {
        store_v0!(t, a_update_seq_type07);
        run(t, 0x0010_4358, &|c, r| {
            rider_fixture(c, r);
            seq_floats(c, r);
            let (list, a3) = (r.next_u32(), r.next_u32());
            args(c, &[SELF, list, SEQ, a3]);
            c.f[12] = rf(r);
        });
    }

    /// The bank's animation ids (a small pool, so that the sequence's track 0 plays the
    /// `from` animation now and then) and the sequence's current animation id.
    fn bank_fixture(c: &mut Cpu, r: &mut Rng) {
        for k in 0..16 {
            let v = 0x40 + r.next_u32() % 3;
            put32(c, BANKR + BANK_IDS + 4 * k, v);
        }
        let v = 0x40 + r.next_u32() % 4;
        put32(c, SEQ + SEQ_ANIM0, v);
        seq_floats(c, r);
    }

    /// `v` in each of the two segments (v > 0 and not), track 1's animation, the faded
    /// result; the stale `a2` of every call comes through the log.
    #[test]
    fn blend_seq2_boundary() {
        store_v0!(t, a_blend_seq2);
        run(t, 0x0010_3cc8, &|c, r| {
            bank_fixture(c, r);
            let (this, list) = (r.next_u32(), r.next_u32());
            let keys = [r.next_u32() % 8, r.next_u32() % 8, r.next_u32() % 8];
            args(c, &[this, list, SEQ, keys[0], keys[1], keys[2]]);
            c.f[12] = rf(r);
            c.f[13] = vf(r);
        });
    }

    /// `v` in each of the four segments (and out of range), track 0 already playing `from`
    /// and not, the faded result.
    #[test]
    fn blend_seq4_boundary() {
        store_v0!(t, a_blend_seq4);
        run(t, 0x0010_3e28, &|c, r| {
            bank_fixture(c, r);
            let (this, list) = (r.next_u32(), r.next_u32());
            let keys = [
                r.next_u32() % 8,
                r.next_u32() % 8,
                r.next_u32() % 8,
                r.next_u32() % 8,
                r.next_u32() % 8,
            ];
            args(
                c,
                &[this, list, SEQ, keys[0], keys[1], keys[2], keys[3], keys[4]],
            );
            c.f[12] = rf(r);
            c.f[13] = vf(r);
        });
    }

    /// The animation table entry, the owner and its sound state for the dispatcher fixtures.
    fn update_sequence_fixture(c: &mut Cpu, r: &mut Rng) {
        let id = r.next_u32();
        put32(c, SEQ + SEQ_ID, id);
        let ty = pick(
            r,
            &[
                0,
                1,
                2,
                3,
                4,
                5,
                6,
                7,
                8,
                9,
                10,
                11,
                12,
                13,
                14,
                15,
                16,
                0xffff_fff0,
                0x8000_0000,
            ],
        );
        put32(c, ENTRY + ENTRY_TYPE, ty);
        let owner = pick(r, &[0, ACTOR, ACTOR]);
        put32(c, SELF + RA_RIDER, owner);
        let v = pick(r, &[0, 1, 0xffff_ffff]);
        put32(c, ACTOR + RIDER_SOUND_PENDING, v);
        let v = pick(r, &[0, 5, 0xffff_ffff, 1]);
        put32(c, ACTOR + RIDER_SOUND_COUNT, v);
        let (list, a3) = (r.next_u32(), r.next_u32());
        args(c, &[SELF, list, SEQ, a3]);
        c.f[12] = rf(r);
    }

    /// Every type 0..15, a type out of range; the type's result zero and non-zero (finished:
    /// no sounds); no owner, no pending sounds, a zero, positive and negative count.
    #[test]
    fn update_sequence_boundary() {
        run(a_update_sequence, 0x0010_36a0, &|c, r| {
            update_sequence_fixture(c, r)
        });
    }

    /// Every end kind 0..10 and kinds out of range; the result stored at the animation's
    /// slot of `(seq_end - base) / 8` (`seq_end` within sixteen slots of the base).
    #[test]
    fn v03_boundary() {
        run(a_v03, 0x0010_3918, &|c, r| {
            let base = r.next_u32() & !7;
            put32(c, SELF + RA_SEQ_BASE, base);
            let seq_end = base.wrapping_add(8 * (r.next_u32() % 16));
            let id = r.next_u32();
            put32(c, OUT, id);
            let kind = pick(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    12,
                    0x8000_0000,
                    0xffff_ffff,
                ],
            );
            put32(c, ENTRY + ENTRY_KIND, kind);
            let a3 = r.next_u32();
            args(c, &[SELF, seq_end, OUT, a3]);
        });
    }

    /// Events of a sequence (counts 0..5, first events, sound and non-sound codes), the two
    /// flag tests answering by bit scripts: unreached, reached but not armed, fired with and
    /// without the sound bit.
    #[test]
    fn fire_sound_events_boundary() {
        run(a_fire_sound_events, 0x0010_3aa0, &|c, r| {
            let bank_idx = r.next_u32() % 2;
            let seq_idx = r.next_u32() % 3;
            put32(c, SELF + SEQ_ANIM0, (seq_idx << 8) | bank_idx);
            put32(c, BANKARR, BANK0);
            put32(c, BANKARR + 4, BANK0);
            put32(c, BANK0 + BANK_SEQS, SEQS);
            put32(c, BANK0 + BANK_EVENTS, EVENTS);
            for i in 0..3 {
                let rec = SEQS + SEQREC_SIZE * i;
                let first = r.next_u32() % 3;
                let count = pick(r, &[0, 1, 3, 5, 5]);
                c.bus.write16(rec + SEQREC_FIRST_EVENT, first as u16);
                c.bus.write16(rec + SEQREC_EVENT_COUNT, count as u16);
            }
            for i in 0..16 {
                let code = r.next_u32() as u16;
                c.bus.write16(EVENTS + 4 * i + EVENT_CODE, code);
            }
            for i in 0..4 {
                let v = r.next_u32();
                put32(c, SELF + ANIM_EVENT_FLAGS + 4 * i, v);
            }
            let a3 = r.next_u32();
            args(c, &[THIS, SELF, 0, a3]);
            c.f[12] = rf(r);
        });
    }

    /// The tags are consecutive and cover the per-type fakes the dispatcher test uses.
    #[test]
    fn tags_cover_the_fakes() {
        assert_eq!(T_SEQ_TYPES + 16, NTAGS);
        assert!(T_FLAGS_TEST < T_FLAGS_TEST2);
    }

    // --- The second list. ----------------------------------------------------------------------

    /// More tags: the callees of the second list (`AnimController_ReplaceSequence`,
    /// `RiderAnim_ClearFlagsAndPlayAnim`, the sequence-list save / clear / load, the audio
    /// event). They share the gate, the counters, the answers and the log of the first list.
    const T_REPLACE: u32 = 45;
    const T_CLEAR_PLAY: u32 = 46;
    const T_LIST_SAVE: u32 = 47;
    const T_LIST_CLEAR: u32 = 48;
    const T_LIST_LOAD: u32 = 49;
    const T_ON_SOUND: u32 = 50;
    const NTAGS2: u32 = 51;

    /// A stream with a vtable (write at `+8`, read at `+0x10`), the six lists, the rider's data.
    const STREAM: u32 = DATA + 0x6100;
    const VT: u32 = DATA + 0x6200;
    const LISTS: u32 = DATA + 0x6300;
    const RDATA: u32 = DATA + 0x6400;

    macro_rules! fakes_list2 {
        ($(($tag:expr, $shard:ident, $slot:ident, $gen:ident, $name:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    answer(c, $tag, false);
                }
            )*

            /// Hook the second list's fakes into their override slots (once per process).
            fn arm2(c: &mut Cpu) {
                let slots: Vec<(u32, fn(&mut Cpu))> = vec![$((
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name as fn(&mut Cpu),)),*];
                for (slot, f) in slots {
                    hook(slot, f);
                }
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fakes_list2![
        (
            45,
            s10,
            OVERRIDE_00312B18,
            f_00312b18__generated,
            fake_replace
        ),
        (
            46,
            s10,
            OVERRIDE_00312BD0,
            f_00312bd0__generated,
            fake_clear_play
        ),
        (
            47,
            s10,
            OVERRIDE_003147F0,
            f_003147f0__generated,
            fake_list_save
        ),
        (
            48,
            s10,
            OVERRIDE_00314668,
            f_00314668__generated,
            fake_list_clear
        ),
        (
            49,
            s10,
            OVERRIDE_00314880,
            f_00314880__generated,
            fake_list_load
        ),
        (
            50,
            s07,
            OVERRIDE_00289B18,
            f_00289b18__generated,
            fake_on_sound
        ),
    ];

    /// The `.lit4` step entries of the second list, distinct values near 1/60.
    const TICKS2: [(u32, f32); 8] = [
        (TICK_SCRUB, 1.0 / 54.0),
        (TICK_PSTL_INTRO, 1.0 / 53.0),
        (TICK_PSTL_PLAIN, 1.0 / 52.0),
        (TICK_PSTL_FADE, 1.0 / 51.0),
        (TICK_TYPE0B, 1.0 / 50.0),
        (TICK_TYPE08, 1.0 / 49.0),
        (TICK_TYPE0E, 1.0 / 48.0),
        (TICK_TYPE0D, 1.0 / 47.0),
    ];

    /// The tables the generated bodies read (type 0B's keys and type 02's animations, as in the
    /// image: `0x4569c0` eight entries, `0x4569e0` eighteen), the second list's fakes and answers,
    /// and the steps.
    fn base2(c: &mut Cpu, r: &mut Rng) {
        arm2(c);
        for tag in NTAGS..NTAGS2 {
            let v = r.next_u32();
            put32(c, ANS + 4 * tag, v);
        }
        for (off, v) in TICKS2 {
            put32(c, GAME_GP - off, v.to_bits());
        }
        put_words(
            c,
            0x0045_69c0,
            &[
                0x0010_4458,
                0x0010_4460,
                0x0010_4468,
                0x0010_4470,
                0x0010_4478,
                0x0010_4480,
                0x0010_4488,
                0x0010_4490,
            ],
        );
        put_words(
            c,
            0x0045_69e0,
            &[
                0x0010_4ac0,
                0x0010_4ad4,
                0x0010_4a98,
                0x0010_4aac,
                0x0010_4ae8,
                0x0010_4afc,
                0x0010_4b10,
                0x0010_4b24,
                0x0010_4b38,
                0x0010_4ac0,
                0x0010_4ad4,
                0x0010_4aac,
                0x0010_4aac,
                0x0010_4b38,
                0x0010_4ac0,
                0x0010_4ad4,
                0x0010_4a98,
                0x0010_4aac,
            ],
        );
    }

    /// [`run`] with the second list's state.
    fn run2(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        run(typed, entry, &|c, r| {
            base2(c, r);
            fix(c, r);
        });
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// A lean-like value: below, inside and above [0, 1] on both signs, now and then arbitrary.
    fn lean(r: &mut Rng) -> u32 {
        const F: [f32; 10] = [-1.5, -0.5, -0.0, 0.0, 0.3, 0.5, 0.9, 1.0, 1.7, 2.5];
        if r.next_u32() % 10 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 10) as usize].to_bits()
        }
    }

    /// Branches: the track plays the intro (its animation id equals `bank[intro_key]`, forced
    /// for half the seeds) or not; with the intro: track ended (`length <= time`) and not; the
    /// fade finished (list removed) or not; the stale `a2` of each call (0, 1, `seq`) and the
    /// `a3` slot address come through the log.
    #[test]
    fn play_seq_then_loop_boundary() {
        store_v0!(t, a_play_seq_then_loop);
        run2(t, 0x0010_3ff8, &|c, r| {
            bank_fixture(c, r);
            let (intro, loop_key) = (r.next_u32() % 16, r.next_u32() % 16);
            if r.next_u32() % 2 == 0 {
                let id = c.bus.read32(BANKR + BANK_IDS + 4 * intro);
                put32(c, SEQ + SEQ_ANIM0, id);
            }
            let time = pickf(r, &[0.0, 1.0, 2.0, 5.0]);
            let length = pickf(r, &[1.0, 2.0, 5.0]);
            put32(c, SEQ + SEQ_TIME0, time);
            put32(c, SEQ + SEQ_LENGTH0, length);
            let (this, list) = (r.next_u32(), r.next_u32());
            args(c, &[this, list, SEQ, intro, loop_key]);
            c.f[12] = rf(r);
        });
    }

    /// The stream and its vtable (a delta and a callee in each of the slots), the six lists.
    fn stream_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, STREAM, VT);
        for off in [0x8, 0x10] {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VT + off, delta as u16);
            c.bus.write32(VT + off + 4, fakes::FAKE + 0x10 * off);
        }
        put32(c, SELF + RA_SEQ_BASE, LISTS);
        let a3 = r.next_u32();
        args(c, &[SELF, STREAM, 0, a3]);
    }

    /// The stream's `write` through the vtable, then the six list saves (`a0` steps by 8).
    #[test]
    fn save_state_boundary() {
        store_v0!(t, a_save_state);
        run2(t, 0x0010_4d68, &|c, r| stream_fixture(c, r));
    }

    /// The stream's `read`, then clear and load of each list (the clear's `a1` is the object
    /// the first time and the stream afterwards).
    #[test]
    fn load_state_boundary() {
        store_v0!(t, a_load_state);
        run2(t, 0x0010_4de0, &|c, r| stream_fixture(c, r));
    }

    /// No sound owner, and one (the audio object at `gp + 0x410`); a full-width event word.
    #[test]
    fn play_event_sound_boundary() {
        store_v0!(t, a_play_event_sound);
        run2(t, 0x0010_4cc8, &|c, r| {
            let owner = pick(r, &[0, ACTOR, ACTOR]);
            put32(c, SELF + RA_RIDER, owner);
            let audio = r.next_u32();
            put32(c, GAME_GP + GP_AUDIO, audio);
            let (event, a3) = (r.next_u32(), r.next_u32());
            args(c, &[SELF, event, 0, a3]);
        });
    }

    /// The common fixture of the sequence-end handlers: the actor link of the animation (set or
    /// not), the rider (mode 0, 1 or 2), the state word of the sequence (0x45, 0x46, other),
    /// a random list and `a3`.
    fn end_fixture(c: &mut Cpu, r: &mut Rng) {
        let actor = pick(r, &[0, BOARD]);
        put32(c, SELF + RA_ACTOR, actor);
        put32(c, SELF + RA_RIDER, ACTOR);
        let mode = pick(r, &[0, 1, 2]);
        put32(c, ACTOR + RIDER_MODE, mode);
        let state = pick(r, &[0x45, 0x46, 0x47, 0, 0x10d]);
        put32(c, SEQ, state);
        let (list, a3) = (r.next_u32(), r.next_u32());
        args(c, &[SELF, list, SEQ, a3]);
    }

    macro_rules! end_test {
        ($test:ident, $old:path, $typed:ident, $entry:expr, $doc:expr) => {
            #[doc = $doc]
            #[test]
            fn $test() {
                store_v0!(t, $typed);
                run2(t, $entry, &|c, r| end_fixture(c, r));
            }
        };
    }

    end_test!(
        seq_end_type00_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type00,
        0x0010_4ca0,
        "The one path: the list removal with `a2 = seq` and the stale `a3`; result 0x1b6."
    );
    end_test!(
        seq_end_type01_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type01,
        0x0010_4a40,
        "The one path (animation 0x11f)."
    );
    end_test!(
        seq_end_type03_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type03,
        0x0010_4b78,
        "The one path (animation 5)."
    );
    end_test!(
        seq_end_type04_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type04,
        0x0010_4c18,
        "The one path (animation 5, clear and play)."
    );
    end_test!(
        seq_end_type05_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type05,
        0x0010_4b48,
        "With and without the actor link (animation 0x1b4 / 0x11f)."
    );
    end_test!(
        seq_end_type06_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type06,
        0x0010_4c38,
        "States 0x45, 0x46 and others (animations 0x14, 0x13, 0x12)."
    );
    end_test!(
        seq_end_type07_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type07,
        0x0010_4b98,
        "The one path (animation 3)."
    );
    end_test!(
        seq_end_type08_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type08,
        0x0010_4bb8,
        "The one path (animation 0x13)."
    );
    end_test!(
        seq_end_type09_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type09,
        0x0010_4bd8,
        "The rider's mode 1 (animation 0x1c) and others (0x24)."
    );
    end_test!(
        seq_end_type0a_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_seq_end_type0a,
        0x0010_4c80,
        "The one path (animation 0x1b2)."
    );

    /// Every state of the table (the two without an animation return 0x1b6 with no call) and
    /// states below and above it; the stack words are not read.
    #[test]
    fn seq_end_type02_boundary() {
        store_v0!(t, a_seq_end_type02);
        run2(t, 0x0010_4a60, &|c, r| {
            let state = if r.next_u32() % 4 == 0 {
                pick(
                    r,
                    &[
                        0,
                        0x10c,
                        0x11f,
                        0x120,
                        0x7fff_ffff,
                        0xffff_ffff,
                        0x8000_0000,
                    ],
                )
            } else {
                0x10d + r.next_u32() % 18
            };
            put32(c, SEQ, state);
            let (this, list, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[this, list, SEQ, a3]);
        });
    }

    /// Forward (`v >= 0`, `key_pos`) and backward (`v < 0`, `key_neg`, negated) scrubs, the
    /// fade finished or not; `a2` is the animation id in the fade and removal calls.
    #[test]
    fn scrub_seq_boundary() {
        store_v0!(t, a_scrub_seq);
        run2(t, 0x0010_3be0, &|c, r| {
            bank_fixture(c, r);
            let (this, list) = (r.next_u32(), r.next_u32());
            let (key_pos, key_neg) = (r.next_u32() % 16, r.next_u32() % 16);
            args(c, &[this, list, SEQ, key_pos, key_neg]);
            c.f[12] = rf(r);
            c.f[13] = vf(r);
        });
    }

    /// Every state of the key table, states below and above it; the two lean magnitudes both
    /// ways round, below, inside and above the clamp; the fade finished or not.
    #[test]
    fn update_seq_type0b_boundary() {
        store_v0!(t, a_update_seq_type0b);
        run2(t, 0x0010_43f8, &|c, r| {
            rider_fixture(c, r);
            bank_fixture(c, r);
            for off in [RIDER_LEAN_A, RIDER_LEAN_B] {
                let v = lean(r);
                put32(c, ACTOR + off, v);
            }
            let state = if r.next_u32() % 5 == 0 {
                pick(r, &[0x128, 0x131, 0, 0xffff_ffff])
            } else {
                0x129 + r.next_u32() % 8
            };
            put32(c, SEQ + SEQ_ID, state);
            let (list, a3) = (r.next_u32(), r.next_u32());
            args(c, &[SELF, list, SEQ, a3]);
            c.f[12] = rf(r);
        });
    }

    /// Random speed and scale, the fade finished or not.
    #[test]
    fn update_seq_type08_boundary() {
        store_v0!(t, a_update_seq_type08);
        run2(t, 0x0010_45d8, &|c, r| {
            rider_fixture(c, r);
            seq_floats(c, r);
            put32(c, ACTOR + RIDER_DATA, RDATA);
            let v = rf(r);
            put32(c, RDATA + DATA_SCALE, v);
            let (list, a3) = (r.next_u32(), r.next_u32());
            args(c, &[SELF, list, SEQ, a3]);
            c.f[12] = rf(r);
        });
    }

    /// The states 0x19 and 0x21 (the inverted value, clamped: below, inside, above) and others
    /// (the raw value); the fade finished or not.
    #[test]
    fn update_seq_type0e_boundary() {
        store_v0!(t, a_update_seq_type0e);
        run2(t, 0x0010_4728, &|c, r| {
            rider_fixture(c, r);
            seq_floats(c, r);
            let v = lean(r);
            put32(c, ACTOR + RIDER_VALUE_0E, v);
            let state = pick(r, &[0x19, 0x21, 0x19, 0x21, 0, 0x20, 0x1a]);
            put32(c, SEQ + SEQ_ID, state);
            let (list, a3) = (r.next_u32(), r.next_u32());
            args(c, &[SELF, list, SEQ, a3]);
            c.f[12] = rf(r);
        });
    }

    /// The states 0x25 and 0x26 (`1 - |value|`) and others (`|value|`), clamped to [0, 1]
    /// (below, inside, above); the fade finished or not.
    #[test]
    fn update_seq_type0d_boundary() {
        store_v0!(t, a_update_seq_type0d);
        run2(t, 0x0010_47f0, &|c, r| {
            rider_fixture(c, r);
            seq_floats(c, r);
            let v = lean(r);
            put32(c, ACTOR + RIDER_VALUE_0D, v);
            let state = pick(r, &[0x25, 0x26, 0x25, 0x26, 0, 0x24, 0x27]);
            put32(c, SEQ + SEQ_ID, state);
            let (list, a3) = (r.next_u32(), r.next_u32());
            args(c, &[SELF, list, SEQ, a3]);
            c.f[12] = rf(r);
        });
    }

    /// The second list's tags follow the first's.
    #[test]
    fn tags2_cover_the_fakes() {
        assert_eq!(T_REPLACE, NTAGS);
        assert_eq!(T_ON_SOUND + 1, NTAGS2);
        assert!(
            T_CLEAR_PLAY < T_LIST_SAVE && T_LIST_SAVE < T_LIST_CLEAR && T_LIST_CLEAR < T_LIST_LOAD
        );
    }
}
