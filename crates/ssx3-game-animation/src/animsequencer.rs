//! `src/animation/animsequencer.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-animation-animsequencer-1`): the sequence's track setters, the sequence list (init,
//! append, push, collect, save, fade out), the trigger lists, and `MdfFile`'s constructor,
//! destructor, header parser and model lookup.
//!
//! `AnimSequence` and the sequencer (`AnimSeqList`) are typed (`ssx3_game_base::anim`):
//! the sequencer's count and first sequence, and the sequence's sub-animations, pose, mask, next
//! link and trigger list head go through `read_sequence`/`with_sequence`. The trigger nodes (0x10
//! bytes, linked through `+0xc`) and the samples `CollectTracks` writes stay guest. State stays in
//! guest RAM where the register-level code still reads it, through named offsets:
//!
//! - `MdfFile`: the buffer (owned, freed by `Free`) at `+0`, the header at `+4`, the model
//!   records (0x60 bytes each) at `+8` and the second section at `+0xc`.
//!
//! Calls into code that is still register-level are `gcall`s / `gvcall`s by address (also the
//! functions of this file that call each other, so the call logs match the old bodies'). A
//! callee's argument registers that the old body leaves set are passed on (the allocator's
//! flags to the sequence constructor, `key` to `delete`, ...), as the call log compares them.
//!
//! Floats are only copied (a time or weight word goes from a register to RAM, a callee's
//! result from `f0` to RAM), so they travel as bit patterns; nothing here does arithmetic.
//!
//! The count words the stream reads and writes (`AnimSequence_Save`/`_Load`, `AnimSeqList_Load`)
//! are lent guest memory (`scratch::lend`); a count read is taken into Rust right after the read.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the list walks, stack frames
//! and saved registers, the scratch values the old bodies left in registers, `LO`/`HI` after the
//! index multiply of the two track setters.
//! The list walks are unbounded, as the old ones (a cyclic list never ends in either).

/// `EA_MemAllocNamed(size, name, flags, align)`.
#[cfg(test)]
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `operator delete` (`__builtin_delete`).
#[cfg(test)]
const DELETE: u32 = 0x0031_7e50;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{
    Sequencer, read_sequence, read_sequencer, with_sequence, with_sequencer,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `EA_MemFree(ptr)`.
#[cfg(test)]
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `AnimSequence_ctor(seq, type)`.
#[cfg(test)]
const ANIM_SEQUENCE_CTOR: u32 = 0x0031_3508;
/// `AnimSequence_FadeOut(seq, float time)`.
#[cfg(test)]
const ANIM_SEQUENCE_FADE_OUT: u32 = 0x0031_3a20;
/// `AnimSequence_SetTrackAnim(seq, track, anim)`.
#[cfg(test)]
const SET_TRACK_ANIM: u32 = 0x0031_3c50;
/// `AnimSequence_SetTrackTime(seq, track, float time)`.
#[cfg(test)]
const SET_TRACK_TIME: u32 = 0x0031_3cf0;
/// `AnimSequence_SetTrackLoop(seq, track, loop)`.
#[cfg(test)]
const SET_TRACK_LOOP: u32 = 0x0031_3d40;
/// `float AnimSequence_GetTrackBlendWeight(seq, track)`.
#[cfg(test)]
const GET_TRACK_BLEND_WEIGHT: u32 = 0x0031_3d70;
/// `AnimSequence_Save(seq, stream)`.
#[cfg(test)]
const ANIM_SEQUENCE_SAVE: u32 = 0x0031_3dd0;
/// `AnimSeqList_PushNew(list, type)`.
#[cfg(test)]
const ANIM_SEQ_LIST_PUSH_NEW: u32 = 0x0031_42f8;
/// `MdfFile_Free(file)`.
#[cfg(test)]
const MDF_FILE_FREE: u32 = 0x0031_49d0;
/// `MdfFile_CreateModel(file, index)`.
#[cfg(test)]
const MDF_FILE_CREATE_MODEL: u32 = 0x0031_4cb0;
/// `strcasecmp(a, b)`.
const STRCASECMP: u32 = 0x0041_aa88;
/// `AnimSeqList_Append(list, seq)`.
#[cfg(test)]
const ANIM_SEQ_LIST_APPEND: u32 = 0x0031_4368;
/// `AnimSequence_Load(seq, stream)`.
#[cfg(test)]
const ANIM_SEQUENCE_LOAD: u32 = 0x0031_4050;
/// `AnimSequence_RemoveEventTrigger(seq, key)`.
#[cfg(test)]
const ANIM_SEQUENCE_REMOVE_EVENT_TRIGGER: u32 = 0x0031_3ba8;
/// `AnimSequence_FreeTriggers(seq)`.
#[cfg(test)]
const ANIM_SEQUENCE_FREE_TRIGGERS: u32 = 0x0031_3c08;
/// `MdfFile_ParseHeader(file, data)`.
#[cfg(test)]
const MDF_FILE_PARSE_HEADER: u32 = 0x0031_4aa0;
/// The EA file layer's pack loader (`FILE_loadpack(name, flags)`, the data pointer).
const FILE_LOADPACK: u32 = 0x003e_22f0;
/// `EA_MemSet(ptr, value, size)`.
#[cfg(test)]
const EA_MEM_SET: u32 = 0x003e_6448;

// --- Guest data. -------------------------------------------------------------------------------

// `AnimSequence`.
/// The bytes of one track (`SubAnim`), for an index past the three.
const TRACK_SIZE: u32 = 0x1c;
/// The number of tracks of a sequence.
const TRACKS: u32 = 3;
/// The trigger list head (`AnimSequence::triggers`), as the link of the list walks.
const SEQ_TRIGGERS: u32 = 0xac;
const SEQ_SIZE: u32 = 0xd0;
/// The allocation tag of a sequence (`0x490000 - 0x5a40`).
const SEQ_ALLOC_NAME: u32 = 0x0048_a5c0;
/// The allocation tag of a trigger node (`0x490000 - 0x5a50`).
const TRIGGER_ALLOC_NAME: u32 = 0x0048_a5b0;
/// The flags of both allocations.
const ALLOC_FLAGS: u32 = 0x2000_0000;

/// The fixed part `AnimSequence_Save` writes, in order: (offset, size). The trigger list follows.
const SAVE_FIELDS: [(u32, u32); 16] = [
    (0x0, 0x4),
    (0x4, 0x54),
    (0x60, 0x20),
    (0x80, 0x4),
    (0x84, 0x4),
    (0x88, 0x8),
    (0x90, 0x4),
    (0x94, 0x4),
    (0x98, 0x4),
    (0x9c, 0x4),
    (0xa0, 0x4),
    (0xa4, 0x4),
    (0xa8, 0x4),
    (0xb0, 0x10),
    (0xc0, 0x4),
    (0xc4, 0x4),
];

// A trigger node (0x10 bytes).
const TRIG_KEY: u32 = 0x0;
const TRIG_ACTIVE: u32 = 0x4;
const TRIG_TIME: u32 = 0x8;
const TRIG_NEXT: u32 = 0xc;
const TRIG_SIZE: u32 = 0x10;

// `AnimSeqList`.
/// The size of one sample `CollectTracks` writes, and its fields.
const SAMPLE_SIZE: u32 = 0x50;
const SAMPLE_ANIM: u32 = 0x0;
const SAMPLE_TIME: u32 = 0x4;
const SAMPLE_FLAGS: u32 = 0x8;
const SAMPLE_WEIGHT: u32 = 0xc;
const SAMPLE_USER: u32 = 0x10;
const SAMPLE_BLEND_A: u32 = 0x20;
const SAMPLE_BLEND_B: u32 = 0x30;
const SAMPLE_LAYER: u32 = 0x40;

// `MdfFile`.
const MDF_BUFFER: u32 = 0x0;
const MDF_HEADER: u32 = 0x4;
const MDF_MODELS: u32 = 0x8;
const MDF_SECOND: u32 = 0xc;
/// The model count of the header (a halfword).
const HEADER_MODEL_COUNT: u32 = 0x4;
/// The size of a model record (its name at `+0`).
const MODEL_SIZE: u32 = 0x60;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The first sequence of the list (`PlayList`).
fn first(c: &mut Cpu, list: u32) -> u32 {
    read_sequencer(c, list, |s| s.play_list)
}

fn set_first(c: &mut Cpu, list: u32, v: u32) {
    with_sequencer(c, list, |s| s.play_list = v);
}

fn count_of(c: &mut Cpu, list: u32) -> u32 {
    read_sequencer(c, list, |s| s.num_playing as u32)
}

fn set_count(c: &mut Cpu, list: u32, v: u32) {
    with_sequencer(c, list, |s| s.num_playing = v as i32);
}

/// The next sequence of `seq`.
fn next_of(c: &mut Cpu, seq: u32) -> u32 {
    read_sequence(c, seq, |s| s.next)
}

fn set_next(c: &mut Cpu, seq: u32, v: u32) {
    with_sequence(c, seq, |s| s.next = v);
}

/// The head of the trigger list of `seq`.
fn triggers_of(c: &mut Cpu, seq: u32) -> u32 {
    read_sequence(c, seq, |s| s.triggers)
}

fn set_triggers(c: &mut Cpu, seq: u32, v: u32) {
    with_sequence(c, seq, |s| s.triggers = v);
}

/// A trigger list link: the sequence's head word, or the `next` word of a node (guest).
fn link_rd(c: &mut Cpu, seq: u32, link: u32) -> u32 {
    if link == seq.wrapping_add(SEQ_TRIGGERS) {
        triggers_of(c, seq)
    } else {
        rd32(c, link)
    }
}

fn link_wr(c: &mut Cpu, seq: u32, link: u32, v: u32) {
    if link == seq.wrapping_add(SEQ_TRIGGERS) {
        set_triggers(c, seq, v);
    } else {
        wr32(c, link, v);
    }
}

// --- Track setters. ----------------------------------------------------------------------------

/// `void AnimSequence_SetTrackWeight(AnimSequence* seq, int track, float w)` (0x313d28): the
/// weight word of track `track` (the float's bits).
pub fn set_track_weight(c: &mut Cpu, seq: u32, track: u32, weight: u32) {
    if track < TRACKS {
        with_sequence(c, seq, |s| {
            s.sub_anims[track as usize].weight = f32::from_bits(weight)
        });
    } else {
        // An index past the three sub-animations lands in other fields (or other memory).
        let at = seq.wrapping_add(track.wrapping_mul(TRACK_SIZE));
        wr32(c, at.wrapping_add(0x14), weight);
    }
}

/// `void AnimSequence_SetTrackLoop(AnimSequence* seq, int track, uint loop)` (0x313d40).
pub fn set_track_loop(c: &mut Cpu, seq: u32, track: u32, looping: u32) {
    if track < TRACKS {
        with_sequence(c, seq, |s| {
            s.sub_anims[track as usize].kind = looping as i32
        });
    } else {
        let at = seq.wrapping_add(track.wrapping_mul(TRACK_SIZE));
        wr32(c, at.wrapping_add(0x1c), looping);
    }
}

// --- Trigger lists. ----------------------------------------------------------------------------

/// `void AnimSequence_AddTrigger(AnimSequence* seq, int key, float time)` (0x313a70): a new node
/// `{ key, 0, time, old head }` at the head of the trigger list. `time` is the float's bits.
pub fn add_trigger(c: &mut Cpu, seq: u32, key: u32, time: u32) -> R<()> {
    let node = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        TRIG_SIZE,
        TRIGGER_ALLOC_NAME,
        ALLOC_FLAGS,
        0,
    )?;
    let head = triggers_of(c, seq);
    set_triggers(c, seq, node);
    wr32(c, node + TRIG_KEY, key);
    wr32(c, node + TRIG_TIME, time);
    wr32(c, node + TRIG_NEXT, head);
    wr32(c, node + TRIG_ACTIVE, 0);
    Ok(())
}

/// `void AnimSequence_AddEventTrigger(AnimSequence* seq, int key)` (0x313ad8): a new node
/// `{ key, 1, 0, old head }` at the head of the trigger list.
pub fn add_event_trigger(c: &mut Cpu, seq: u32, key: u32) -> R<()> {
    let node = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        TRIG_SIZE,
        TRIGGER_ALLOC_NAME,
        ALLOC_FLAGS,
        0,
    )?;
    let head = triggers_of(c, seq);
    set_triggers(c, seq, node);
    wr32(c, node + TRIG_KEY, key);
    wr32(c, node + TRIG_ACTIVE, 1);
    wr32(c, node + TRIG_NEXT, head);
    wr32(c, node + TRIG_TIME, 0);
    Ok(())
}

/// `void AnimSequence_RemoveEventTrigger(AnimSequence* seq, int key)` (0x313ba8): unlink and
/// delete the first node with `key` whose active flag is set.
pub fn remove_event_trigger(c: &mut Cpu, seq: u32, key: u32) -> R<()> {
    let mut link = seq.wrapping_add(SEQ_TRIGGERS);
    if link_rd(c, seq, link) == 0 {
        return Ok(());
    }
    loop {
        let node = link_rd(c, seq, link);
        let next = rd32(c, node + TRIG_NEXT);
        if rd32(c, node + TRIG_KEY) == key && rd32(c, node + TRIG_ACTIVE) != 0 {
            link_wr(c, seq, link, next);
            // `a1` is still the key and `a2` the link address here.
            ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
            return Ok(());
        }
        link = node.wrapping_add(TRIG_NEXT);
        if next == 0 {
            return Ok(());
        }
    }
}

/// `void AnimSequence_FreeTriggers(AnimSequence* seq)` (0x313c08): pop and delete every node of
/// the trigger list.
pub fn free_triggers(c: &mut Cpu, seq: u32) -> R<()> {
    if triggers_of(c, seq) == 0 {
        return Ok(());
    }
    loop {
        let node = triggers_of(c, seq);
        let next = rd32(c, node + TRIG_NEXT);
        set_triggers(c, seq, next);
        ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
        if triggers_of(c, seq) == 0 {
            return Ok(());
        }
    }
}

// --- The sequence list. ------------------------------------------------------------------------

/// `void AnimSeqList_Init(AnimSeqList* list)` (0x3142e8): no sequences.
pub fn list_init(c: &mut Cpu, list: u32) {
    let s = c.object::<Sequencer>(list);
    s.play_list = 0;
    s.num_playing = 0;
}

/// `void AnimSeqList_Append(AnimSeqList* list, AnimSequence* seq)` (0x314368): `seq` at the end
/// of the list (the head when empty), its link cleared, the count up by one.
pub fn list_append(c: &mut Cpu, list: u32, seq: u32) {
    let head = first(c, list);
    if head == 0 {
        set_first(c, list, seq);
    } else {
        let mut node = head;
        loop {
            let next = next_of(c, node);
            if next == 0 {
                set_next(c, node, seq);
                break;
            }
            node = next;
        }
    }
    set_next(c, seq, 0);
    let count = count_of(c, list);
    set_count(c, list, count.wrapping_add(1));
}

/// `AnimSequence* AnimSeqList_PushNew(AnimSeqList* list, int type)` (0x3142f8): allocate and
/// construct a sequence of `type`, link it at the head of the list, count it; the sequence.
pub fn list_push_new(c: &mut Cpu, list: u32, ty: u32) -> R<u32> {
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        SEQ_SIZE,
        SEQ_ALLOC_NAME,
        ALLOC_FLAGS,
        0,
    )?;
    // The allocator's flags and zero are still in `a2` and `a3`.
    let seq = crate::rideranimbase::call_anim_sequence_ctor(c, mem, ty)?;
    let head = first(c, list);
    set_next(c, seq, head);
    set_first(c, list, seq);
    let count = count_of(c, list);
    set_count(c, list, count.wrapping_add(1));
    Ok(seq)
}

/// The two push functions: a new sequence (`PushNew(list, arg)`) whose track 0 plays `anim` from
/// `time` (the float's bits), looping or not; the sequence.
fn push_track0(c: &mut Cpu, list: u32, arg1: u32, anim: u32, time: u32, looping: u32) -> R<u32> {
    // `a2` (the animation) goes to `PushNew` untouched.
    let seq = call_list_push_new(c, list, arg1)?;
    crate::track_blend::call_set_track_anim(c, seq, 0, anim)?;
    c.f[12] = time;
    // `a2` is still the animation here.
    crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, c.f[12])?;
    call_set_track_loop(c, seq, 0, looping)?;
    Ok(seq)
}

/// `AnimSequence* AnimSeqList_PushAnim(AnimSeqList* list, int arg, int anim, float time)`
/// (0x314518): track 0 plays `anim` once.
pub fn list_push_anim(c: &mut Cpu, list: u32, arg1: u32, anim: u32, time: u32) -> R<u32> {
    push_track0(c, list, arg1, anim, time, 0)
}

/// `AnimSequence* AnimSeqList_PushLoopingAnim(AnimSeqList* list, int arg, int anim, float time)`
/// (0x314588): track 0 plays `anim` looping.
pub fn list_push_looping_anim(c: &mut Cpu, list: u32, arg1: u32, anim: u32, time: u32) -> R<u32> {
    push_track0(c, list, arg1, anim, time, 1)
}

/// `void AnimSeqList_FadeOutAll(AnimSeqList* list, float time)` (0x3146d0): `FadeOut(seq, time)`
/// along the list.
pub fn list_fade_out_all(c: &mut Cpu, list: u32, time: u32) -> R<()> {
    let mut seq = first(c, list);
    while seq != 0 {
        crate::track_blend::call_fade_out(c, seq, time)?;
        seq = next_of(c, seq);
    }
    Ok(())
}

/// `int AnimSeqList_CollectTracks(AnimSeqList* list, TrackSample* out)` (0x314418): for every
/// sequence of the list and each of its three tracks that is active, one 0x50-byte sample at
/// `out`: anim id, time, the sequence's flags, the track's blend weight (from
/// `AnimSequence_GetTrackBlendWeight`), the user doubleword, the two blend quadwords and the
/// layer. Returns the number of samples.
pub fn list_collect_tracks(c: &mut Cpu, list: u32, out: u32) -> R<u32> {
    let mut count: u32 = 0;
    let mut seq = first(c, list);
    if seq == 0 {
        return Ok(0);
    }
    loop {
        for track in 0..TRACKS {
            let (active, anim, time, blend_a, blend_b, layer, flags) = read_sequence(c, seq, |s| {
                let t = &s.sub_anims[track as usize];
                (
                    t.is_active,
                    t.anim_id,
                    t.time.to_bits(),
                    s.orientation_offset[0].map(f32::to_bits),
                    s.orientation_offset[1].map(f32::to_bits),
                    s.is_flipped,
                    s.priority,
                )
            });
            if active == 0 {
                continue;
            }
            let o = out.wrapping_add(SAMPLE_SIZE.wrapping_mul(count));
            wr32(c, o + SAMPLE_ANIM, anim);
            count = count.wrapping_add(1);
            wr32(c, o + SAMPLE_TIME, time);
            for (i, w) in blend_a.into_iter().enumerate() {
                wr32(c, ((o + SAMPLE_BLEND_A) & !15) | (4 * i as u32), w);
            }
            for (i, w) in blend_b.into_iter().enumerate() {
                wr32(c, ((o + SAMPLE_BLEND_B) & !15) | (4 * i as u32), w);
            }
            wr32(c, o + SAMPLE_LAYER, layer as u32);
            wr32(c, o + SAMPLE_FLAGS, flags as u32);
            crate::track_blend::call_get_track_blend_weight(c, seq, track)?;
            let weight = c.f[0];
            wr32(c, o + SAMPLE_WEIGHT, weight);
            let user = read_sequence(c, seq, |s| s.mask);
            c.sd(o + SAMPLE_USER, user);
        }
        seq = next_of(c, seq);
        if seq == 0 {
            return Ok(count);
        }
    }
}

/// `void AnimSequence_Save(AnimSequence* seq, cAsStream* s)` (0x313dd0): through the stream's
/// virtual `Write(data, size)` (vtable slot `+8`): the sixteen fixed fields, the number of
/// triggers (a lent word), then each trigger node's 16 bytes.
pub fn sequence_save(c: &mut Cpu, seq: u32, stream: u32) -> R<()> {
    // The stream's `Write` reads the sequence's bytes.
    c.lend_span(seq, SEQ_SIZE, |c| {
        for (off, size) in SAVE_FIELDS {
            gvcall(c, stream, 0, 1, &[seq.wrapping_add(off), size])?;
        }
        Ok(())
    })?;
    let mut count: u32 = 0;
    let mut node = triggers_of(c, seq);
    while node != 0 {
        count = count.wrapping_add(1);
        node = rd32(c, node + TRIG_NEXT);
    }
    lend(c, 0x10, |c, buf| {
        wr32(c, buf, count);
        gvcall(c, stream, 0, 1, &[buf, 4])
    })?;
    let mut node = triggers_of(c, seq);
    while node != 0 {
        gvcall(c, stream, 0, 1, &[node, TRIG_SIZE])?;
        node = rd32(c, node + TRIG_NEXT);
    }
    Ok(())
}

/// `void AnimSeqList_Save(AnimSeqList* list, cAsStream* s)` (0x3147f0): `s->Write(list, 4)`,
/// then `AnimSequence_Save` for each of the list's `count` sequences.
pub fn list_save(c: &mut Cpu, list: u32, stream: u32) -> R<()> {
    // The stream's `Write` reads the list's count word.
    c.lend_span(list, 8, |c| gvcall(c, stream, 0, 1, &[list, 4]))?;
    let count = count_of(c, list) as i32;
    let mut seq = first(c, list);
    if count > 0 {
        let mut i: i32 = 0;
        loop {
            // `a2` still holds the 4 of the `Write` call.
            call_sequence_save(c, seq, stream)?;
            i = i.wrapping_add(1);
            let count = count_of(c, list) as i32;
            seq = next_of(c, seq);
            if i >= count {
                break;
            }
        }
    }
    Ok(())
}

// --- MdfFile. ----------------------------------------------------------------------------------

/// `MdfFile* MdfFile_ctor(MdfFile* this)` (0x314978): the buffer word cleared; `this`.
pub fn mdf_file_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this + MDF_BUFFER, 0);
    this
}

/// `void MdfFile_dtor(MdfFile* f, int flags)` (0x314988): free the file and, when bit 0 of
/// `flags` is set, delete the object.
pub fn mdf_file_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    // `a1` is the flags for both calls (the old body never overwrote it).
    call_mdf_file_free(c, this)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void MdfFile_Free(MdfFile* f)` (0x3149d0): release the buffer (when there is one) and zero
/// the four words.
pub fn mdf_file_free(c: &mut Cpu, this: u32) -> R<()> {
    let buffer = rd32(c, this + MDF_BUFFER);
    if buffer != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
    }
    wr32(c, this + MDF_SECOND, 0);
    wr32(c, this + MDF_BUFFER, 0);
    wr32(c, this + MDF_HEADER, 0);
    wr32(c, this + MDF_MODELS, 0);
    Ok(())
}

/// `void MdfFile_ParseHeader(MdfFile* this, const u8* data)` (0x314aa0): the header pointer, the
/// model records (`data + (i16)data[6..]`) and the second section (`data + *(u32*)(data + 8)`).
pub fn mdf_file_parse_header(c: &mut Cpu, this: u32, data: u32) {
    wr32(c, this + MDF_HEADER, data);
    let models = data.wrapping_add(c.lh(data.wrapping_add(6)) as u32);
    wr32(c, this + MDF_MODELS, models);
    let second = data.wrapping_add(rd32(c, data.wrapping_add(8)));
    wr32(c, this + MDF_SECOND, second);
}

/// `Model* MdfFile_CreateModelByName(MdfFile* this, const char* name)` (0x314c00): the first
/// model record whose name equals `name` (case-insensitive) gets `MdfFile_CreateModel(this,
/// index)`; its result, or 0 when none matches.
pub fn mdf_file_create_model_by_name(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let header = rd32(c, this + MDF_HEADER);
    if (c.lh(header.wrapping_add(HEADER_MODEL_COUNT)) as i64) <= 0 {
        return Ok(0);
    }
    let mut index: u32 = 0;
    loop {
        let records = rd32(c, this + MDF_MODELS);
        let record = records.wrapping_add(index.wrapping_mul(MODEL_SIZE));
        if gcall(c, STRCASECMP, [name, record])? == 0 {
            return crate::mdfarchive::call_create_model(c, this, index);
        }
        index = index.wrapping_add(1);
        let header = rd32(c, this + MDF_HEADER);
        let count = c.lh(header.wrapping_add(HEADER_MODEL_COUNT)) as i64;
        if (index as i32 as i64) >= count {
            return Ok(0);
        }
    }
}

// --- List 2: the rest of the sequencer. --------------------------------------------------------

/// `void AnimSeqList::RemoveEventTrigger(int key)` (0x314718): `AnimSequence_RemoveEventTrigger(
/// seq, key)` for every sequence of the list.
pub fn list_remove_event_trigger(c: &mut Cpu, list: u32, key: u32) -> R<()> {
    let mut seq = first(c, list);
    while seq != 0 {
        call_remove_event_trigger(c, seq, key)?;
        seq = next_of(c, seq);
    }
    Ok(())
}

/// `void AnimSeqList_Clear(AnimSeqList* list)` (0x314668): until the list is empty, unlink the
/// head, free its triggers, `delete` it and count it off.
pub fn list_clear(c: &mut Cpu, list: u32) -> R<()> {
    if first(c, list) == 0 {
        return Ok(());
    }
    loop {
        let node = first(c, list);
        let next = next_of(c, node);
        // The unlink happens even for a null node (as the old delay-slot store did).
        set_first(c, list, next);
        if node != 0 {
            call_free_triggers(c, node)?;
            ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
        }
        let count = count_of(c, list);
        let head = first(c, list);
        set_count(c, list, count.wrapping_sub(1));
        if head == 0 {
            return Ok(());
        }
    }
}

/// `void MdfFile_SetData(MdfFile* f, void* data)` (0x314a18): the owned buffer word, then the
/// header parse.
pub fn mdf_file_set_data(c: &mut Cpu, this: u32, data: u32) -> R<()> {
    wr32(c, this + MDF_BUFFER, data);
    call_mdf_file_parse_header(c, this, data)?;
    Ok(())
}

/// `void MdfFile_SetBorrowedData(MdfFile* f, void* data)` (0x314a40): no owned buffer, then the
/// header parse of the borrowed data (`data` goes through in `a1`).
pub fn mdf_file_set_borrowed_data(c: &mut Cpu, this: u32, data: u32) -> R<()> {
    wr32(c, this + MDF_BUFFER, 0);
    call_mdf_file_parse_header(c, this, data)?;
    Ok(())
}

/// `void AnimSequence_RemoveTrigger(AnimSequence* seq, int key, float time)` (0x313b38): unlink
/// and delete the first trigger with `key` and `time` (a PS2 float compare) whose active flag is 0.
pub fn sequence_remove_trigger(c: &mut Cpu, seq: u32, key: u32, time: u32) -> R<()> {
    let mut link = seq.wrapping_add(SEQ_TRIGGERS);
    if link_rd(c, seq, link) == 0 {
        return Ok(());
    }
    loop {
        let node = link_rd(c, seq, link);
        let next = rd32(c, node.wrapping_add(TRIG_NEXT));
        if rd32(c, node) == key {
            let t = rd32(c, node.wrapping_add(TRIG_TIME));
            if FpuF32(t).eq_s(FpuF32(time)) && rd32(c, node.wrapping_add(TRIG_ACTIVE)) == 0 {
                link_wr(c, seq, link, next);
                // `a1` is still the key and `a2` the link address here.
                ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
                return Ok(());
            }
        }
        link = node.wrapping_add(TRIG_NEXT);
        if next == 0 {
            return Ok(());
        }
    }
}

/// `void MdfFile_Load(MdfFile* f, int name, int flags)` (0x314a60): the pack loader's data
/// pointer is the buffer, then the header parse.
pub fn mdf_file_load(c: &mut Cpu, this: u32, name: u32, flags: u32) -> R<()> {
    // `a2` still holds the flags for the loader.
    let data = gcall(c, FILE_LOADPACK, [name, flags, flags])?;
    wr32(c, this + MDF_BUFFER, data);
    call_mdf_file_parse_header(c, this, data)?;
    Ok(())
}

/// `bool MdfFile_HasModel(MdfFile* f, const char* name)` (0x314ae0): some model record's name
/// equals `name` (case-insensitive).
pub fn mdf_file_has_model(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let header = rd32(c, this + MDF_HEADER);
    if (c.lh(header.wrapping_add(HEADER_MODEL_COUNT)) as i64) <= 0 {
        return Ok(0);
    }
    let mut index: u32 = 0;
    loop {
        let records = rd32(c, this + MDF_MODELS);
        let record = records.wrapping_add(index.wrapping_mul(MODEL_SIZE));
        if gcall(c, STRCASECMP, [name, record])? == 0 {
            return Ok(1);
        }
        index = index.wrapping_add(1);
        let header = rd32(c, this + MDF_HEADER);
        let count = c.lh(header.wrapping_add(HEADER_MODEL_COUNT)) as i64;
        if (index as i32 as i64) >= count {
            return Ok(0);
        }
    }
}

/// `const char* MdfFile_FindModel(MdfFile* f, const char* name)` (0x314b70): the first model
/// record whose name equals `name` (case-insensitive), or 0.
pub fn mdf_file_find_model(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let header = rd32(c, this + MDF_HEADER);
    if (c.lh(header.wrapping_add(HEADER_MODEL_COUNT)) as i64) <= 0 {
        return Ok(0);
    }
    let mut index: u32 = 0;
    loop {
        let records = rd32(c, this + MDF_MODELS);
        let record = records.wrapping_add(index.wrapping_mul(MODEL_SIZE));
        if gcall(c, STRCASECMP, [name, record])? == 0 {
            // The record pointer is read again after the call, as the old body did.
            let records = rd32(c, this + MDF_MODELS);
            return Ok(records.wrapping_add(index.wrapping_mul(MODEL_SIZE)));
        }
        index = index.wrapping_add(1);
        let header = rd32(c, this + MDF_HEADER);
        let count = c.lh(header.wrapping_add(HEADER_MODEL_COUNT)) as i64;
        if (index as i32 as i64) >= count {
            return Ok(0);
        }
    }
}

/// `stream->Read(dst, len)`: the stream's virtual method at vtable slot `+0x10`.
fn stream_read(c: &mut Cpu, stream: u32, dst: u32, len: u32) -> R<()> {
    gvcall(c, stream, 0, 2, &[dst, len])?;
    Ok(())
}

/// `void AnimSequence_Load(AnimSequence* seq, cAsStream* s)` (0x314050): the sixteen fixed fields
/// ([`SAVE_FIELDS`], as `Save` writes them), the trigger count (a lent word), then one
/// 16-byte node per trigger, chained from `seq + 0xac` (or from the previous node).
pub fn sequence_load(c: &mut Cpu, seq: u32, stream: u32) -> R<()> {
    // The stream's `Read` writes into the sequence.
    c.lend_span(seq, SEQ_SIZE, |c| {
        for (off, size) in SAVE_FIELDS {
            stream_read(c, stream, seq.wrapping_add(off), size)?;
        }
        Ok(())
    })?;
    let count = read_count(c, stream)?;
    let mut prev = triggers_of(c, seq);
    if count <= 0 {
        return Ok(());
    }
    let mut i: i32 = 0;
    loop {
        let node = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            TRIG_SIZE,
            TRIGGER_ALLOC_NAME,
            ALLOC_FLAGS,
            0,
        )?;
        stream_read(c, stream, node, TRIG_SIZE)?;
        if triggers_of(c, seq) == 0 {
            set_triggers(c, seq, node);
        } else {
            wr32(c, prev.wrapping_add(TRIG_NEXT), node);
        }
        i = i.wrapping_add(1);
        prev = node;
        if i >= count {
            return Ok(());
        }
    }
}

/// A count word read from the stream into lent memory (nothing writes it after the read).
fn read_count(c: &mut Cpu, stream: u32) -> R<i32> {
    lend(c, 0x10, |c, buf| {
        stream_read(c, stream, buf, 4)?;
        Ok(rd32(c, buf) as i32)
    })
}

/// `void AnimSeqList_Load(AnimSeqList* list, cAsStream* s)` (0x314880): the sequence count
/// (a lent word), the list's count cleared, then per sequence: a 0xd0-byte block
/// zeroed, `AnimSequence_Load` and `AnimSeqList_Append`.
pub fn list_load(c: &mut Cpu, list: u32, stream: u32) -> R<()> {
    let count = read_count(c, stream)?;
    set_count(c, list, 0);
    if count <= 0 {
        return Ok(());
    }
    let mut i: i32 = 0;
    loop {
        let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            SEQ_SIZE,
            SEQ_ALLOC_NAME,
            ALLOC_FLAGS,
            0,
        )?;
        i = i.wrapping_add(1);
        ssx3_game_libc::mem::call_ea_mem_set(c, mem, 0, SEQ_SIZE)?;
        call_sequence_load(c, mem, stream)?;
        call_list_append(c, list, mem)?;
        if i >= count {
            return Ok(());
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_set_track_weight(c: &mut Cpu) {
    adapt(c, e_set_track_weight)
}

fn e_set_track_weight(c: &mut Cpu, a: &Args) -> Done {
    let w = a.f(0).0;
    set_track_weight(c, a.w(0), a.w(1), w);
    Ok(Out::VOID)
}

fn a_set_track_loop(c: &mut Cpu) {
    adapt(c, e_set_track_loop)
}

fn e_set_track_loop(c: &mut Cpu, a: &Args) -> Done {
    set_track_loop(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_add_trigger(c: &mut Cpu) {
    adapt(c, e_add_trigger)
}

fn e_add_trigger(c: &mut Cpu, a: &Args) -> Done {
    let time = a.f(0).0;
    add_trigger(c, a.w(0), a.w(1), time)?;
    Ok(Out::VOID)
}

fn a_add_event_trigger(c: &mut Cpu) {
    adapt(c, e_add_event_trigger)
}

fn e_add_event_trigger(c: &mut Cpu, a: &Args) -> Done {
    add_event_trigger(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_remove_event_trigger(c: &mut Cpu) {
    adapt(c, e_remove_event_trigger)
}

fn e_remove_event_trigger(c: &mut Cpu, a: &Args) -> Done {
    remove_event_trigger(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_free_triggers(c: &mut Cpu) {
    adapt(c, e_free_triggers)
}

fn e_free_triggers(c: &mut Cpu, a: &Args) -> Done {
    free_triggers(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_list_init(c: &mut Cpu) {
    adapt(c, e_list_init)
}

fn e_list_init(c: &mut Cpu, a: &Args) -> Done {
    list_init(c, a.w(0));
    Ok(Out::VOID)
}

fn a_list_append(c: &mut Cpu) {
    adapt(c, e_list_append)
}

fn e_list_append(c: &mut Cpu, a: &Args) -> Done {
    list_append(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_list_push_new(c: &mut Cpu) {
    adapt(c, e_list_push_new)
}

fn e_list_push_new(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(list_push_new(c, a.w(0), a.w(1))?))
}

fn a_list_push_anim(c: &mut Cpu) {
    adapt(c, e_list_push_anim)
}

fn e_list_push_anim(c: &mut Cpu, a: &Args) -> Done {
    let time = a.f(0).0;
    Ok(Out::word(list_push_anim(c, a.w(0), a.w(1), a.w(2), time)?))
}

fn a_list_push_looping_anim(c: &mut Cpu) {
    adapt(c, e_list_push_looping_anim)
}

fn e_list_push_looping_anim(c: &mut Cpu, a: &Args) -> Done {
    let time = a.f(0).0;
    Ok(Out::word(list_push_looping_anim(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        time,
    )?))
}

fn a_list_fade_out_all(c: &mut Cpu) {
    adapt(c, e_list_fade_out_all)
}

fn e_list_fade_out_all(c: &mut Cpu, a: &Args) -> Done {
    let time = a.f(0).0;
    list_fade_out_all(c, a.w(0), time)?;
    Ok(Out::VOID)
}

fn a_list_collect_tracks(c: &mut Cpu) {
    adapt(c, e_list_collect_tracks)
}

fn e_list_collect_tracks(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(list_collect_tracks(c, a.w(0), a.w(1))?))
}

fn a_sequence_save(c: &mut Cpu) {
    adapt(c, e_sequence_save)
}

fn e_sequence_save(c: &mut Cpu, a: &Args) -> Done {
    sequence_save(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_list_save(c: &mut Cpu) {
    adapt(c, e_list_save)
}

fn e_list_save(c: &mut Cpu, a: &Args) -> Done {
    list_save(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_mdf_file_ctor(c: &mut Cpu) {
    adapt(c, e_mdf_file_ctor)
}

fn e_mdf_file_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mdf_file_ctor(c, a.w(0))))
}

fn a_mdf_file_dtor(c: &mut Cpu) {
    adapt(c, e_mdf_file_dtor)
}

fn e_mdf_file_dtor(c: &mut Cpu, a: &Args) -> Done {
    mdf_file_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_mdf_file_free(c: &mut Cpu) {
    adapt(c, e_mdf_file_free)
}

fn e_mdf_file_free(c: &mut Cpu, a: &Args) -> Done {
    mdf_file_free(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_mdf_file_parse_header(c: &mut Cpu) {
    adapt(c, e_mdf_file_parse_header)
}

fn e_mdf_file_parse_header(c: &mut Cpu, a: &Args) -> Done {
    mdf_file_parse_header(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_mdf_file_create_model_by_name(c: &mut Cpu) {
    adapt(c, e_mdf_file_create_model_by_name)
}

fn e_mdf_file_create_model_by_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mdf_file_create_model_by_name(c, a.w(0), a.w(1))?))
}

fn a_list_remove_event_trigger(c: &mut Cpu) {
    adapt(c, e_list_remove_event_trigger)
}

fn e_list_remove_event_trigger(c: &mut Cpu, a: &Args) -> Done {
    list_remove_event_trigger(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_list_clear(c: &mut Cpu) {
    adapt(c, e_list_clear)
}

fn e_list_clear(c: &mut Cpu, a: &Args) -> Done {
    list_clear(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_mdf_file_set_data(c: &mut Cpu) {
    adapt(c, e_mdf_file_set_data)
}

fn e_mdf_file_set_data(c: &mut Cpu, a: &Args) -> Done {
    mdf_file_set_data(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_mdf_file_set_borrowed_data(c: &mut Cpu) {
    adapt(c, e_mdf_file_set_borrowed_data)
}

fn e_mdf_file_set_borrowed_data(c: &mut Cpu, a: &Args) -> Done {
    mdf_file_set_borrowed_data(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_sequence_remove_trigger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let time = c.f[12];
    let r = sequence_remove_trigger(c, arg(c, 0), arg(c, 1), time);
    done_void(c, ra, r);
}

fn a_mdf_file_load(c: &mut Cpu) {
    adapt(c, e_mdf_file_load)
}

fn e_mdf_file_load(c: &mut Cpu, a: &Args) -> Done {
    mdf_file_load(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_mdf_file_has_model(c: &mut Cpu) {
    adapt(c, e_mdf_file_has_model)
}

fn e_mdf_file_has_model(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mdf_file_has_model(c, a.w(0), a.w(1))?))
}

fn a_mdf_file_find_model(c: &mut Cpu) {
    adapt(c, e_mdf_file_find_model)
}

fn e_mdf_file_find_model(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mdf_file_find_model(c, a.w(0), a.w(1))?))
}

fn a_sequence_load(c: &mut Cpu) {
    adapt(c, e_sequence_load)
}

fn e_sequence_load(c: &mut Cpu, a: &Args) -> Done {
    sequence_load(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_list_load(c: &mut Cpu) {
    adapt(c, e_list_load)
}

fn e_list_load(c: &mut Cpu, a: &Args) -> Done {
    list_load(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AnimSequence_AddEventTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_event_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313ad8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_event_trigger)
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
        let r = add_event_trigger(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_RemoveEventTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_event_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313ba8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_event_trigger)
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
        let r = remove_event_trigger(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_FreeTriggers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_triggers(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313c08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_triggers)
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
        let r = free_triggers(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_SetTrackLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_track_loop(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313d40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_track_loop)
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
        set_track_loop(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_Load called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sequence_load(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314050;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sequence_load)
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
        let r = sequence_load(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003142e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_init)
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
        list_init(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_Append called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_append(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314368;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_append)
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
        list_append(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_clear(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314668;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_clear)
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
        let r = list_clear(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_RemoveEventTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_remove_event_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314718;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_remove_event_trigger)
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
        let r = list_remove_event_trigger(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MdfFile_ParseHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mdf_file_parse_header(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mdf_file_parse_header)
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
        mdf_file_parse_header(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MdfFile_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mdf_file_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314978;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mdf_file_ctor)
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
        let this = mdf_file_ctor(c, x0);
        set_ret(c, this);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MdfFile_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mdf_file_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mdf_file_dtor)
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
        let r = mdf_file_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MdfFile_SetData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mdf_file_set_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314a18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mdf_file_set_data)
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
        let r = mdf_file_set_data(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MdfFile_CreateModelByName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mdf_file_create_model_by_name(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mdf_file_create_model_by_name)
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
        let r = mdf_file_create_model_by_name(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_Save called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sequence_save(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313dd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sequence_save)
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
        let r = sequence_save(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_PushNew called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_push_new(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003142f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_push_new)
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
        let r = list_push_new(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_CollectTracks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_collect_tracks(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314418;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_collect_tracks)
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
        let r = list_collect_tracks(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_Save called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_save(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003147f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_save)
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
        let r = list_save(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_Load called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_load(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314880;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_load)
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
        let r = list_load(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MdfFile_Free called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mdf_file_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003149d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mdf_file_free)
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
        let r = mdf_file_free(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_AddTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313a70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_trigger)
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
        let time = ssx3_game_base::ps2f::FpuF32(f0).0;
        let r = add_trigger(c, x0, x1, time);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_SetTrackWeight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_track_weight(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313d28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_track_weight)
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
        let w = ssx3_game_base::ps2f::FpuF32(f0).0;
        set_track_weight(c, x0, x1, w);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_FadeOutAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_fade_out_all(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003146d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_fade_out_all)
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
        let time = ssx3_game_base::ps2f::FpuF32(f0).0;
        let r = list_fade_out_all(c, x0, time);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_PushAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_push_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314518;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_push_anim)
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
        let time = ssx3_game_base::ps2f::FpuF32(f0).0;
        let r = list_push_anim(c, x0, x1, x2, time);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_PushLoopingAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_push_looping_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314588;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_push_looping_anim)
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
        let time = ssx3_game_base::ps2f::FpuF32(f0).0;
        let r = list_push_looping_anim(c, x0, x1, x2, time);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_3d28,
        a_set_track_weight,
        "AnimSequence_SetTrackWeight",
    ),
    (0x0031_3d40, a_set_track_loop, "AnimSequence_SetTrackLoop"),
    (0x0031_42e8, a_list_init, "AnimSeqList_Init"),
    (0x0031_4368, a_list_append, "AnimSeqList_Append"),
    (
        0x0031_4418,
        a_list_collect_tracks,
        "AnimSeqList_CollectTracks",
    ),
    (0x0031_4978, a_mdf_file_ctor, "MdfFile_ctor"),
    (0x0031_4988, a_mdf_file_dtor, "MdfFile_dtor"),
    (0x0031_49d0, a_mdf_file_free, "MdfFile_Free"),
    (0x0031_4aa0, a_mdf_file_parse_header, "MdfFile_ParseHeader"),
    (
        0x0031_4c00,
        a_mdf_file_create_model_by_name,
        "MdfFile_CreateModelByName",
    ),
    (0x0031_3dd0, a_sequence_save, "AnimSequence_Save"),
    (
        0x0031_3ba8,
        a_remove_event_trigger,
        "AnimSequence_RemoveEventTrigger",
    ),
    (0x0031_47f0, a_list_save, "AnimSeqList_Save"),
    (0x0031_3c08, a_free_triggers, "AnimSequence_FreeTriggers"),
    (0x0031_42f8, a_list_push_new, "AnimSeqList_PushNew"),
    (
        0x0031_4588,
        a_list_push_looping_anim,
        "AnimSeqList_PushLoopingAnim",
    ),
    (0x0031_3a70, a_add_trigger, "AnimSequence_AddTrigger"),
    (0x0031_4518, a_list_push_anim, "AnimSeqList_PushAnim"),
    (
        0x0031_3ad8,
        a_add_event_trigger,
        "AnimSequence_AddEventTrigger",
    ),
    (0x0031_46d0, a_list_fade_out_all, "AnimSeqList_FadeOutAll"),
    (
        0x0031_4718,
        a_list_remove_event_trigger,
        "AnimSeqList_RemoveEventTrigger",
    ),
    (0x0031_4668, a_list_clear, "AnimSeqList_Clear"),
    (0x0031_4a18, a_mdf_file_set_data, "MdfFile_SetData"),
    (
        0x0031_4a40,
        a_mdf_file_set_borrowed_data,
        "MdfFile_SetBorrowedData",
    ),
    (
        0x0031_3b38,
        a_sequence_remove_trigger,
        "AnimSequence_RemoveTrigger",
    ),
    (0x0031_4a60, a_mdf_file_load, "MdfFile_Load"),
    (0x0031_4ae0, a_mdf_file_has_model, "MdfFile_HasModel"),
    (0x0031_4b70, a_mdf_file_find_model, "MdfFile_FindModel"),
    (0x0031_4050, a_sequence_load, "AnimSequence_Load"),
    (0x0031_4880, a_list_load, "AnimSeqList_Load"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the fake callees (the real bodies run when it is off), their call counter,
    /// and the bits `strcasecmp` answers from.
    const GATE: u32 = DATA + 0x5000;
    const COUNTER: u32 = DATA + 0x5004;
    const SC_BITS: u32 = DATA + 0x5008;
    const MAGIC: u32 = 0x5d00_0003;
    /// The memory the faked allocator hands out (0x40 bytes a call).
    const ALLOC_MEM: u32 = DATA + 0x8000;
    /// The list, the sequences (0x100 apart), the trigger nodes (0x10 apart), the sample buffer,
    /// the stream and its vtable, the file and its data.
    const LIST_COUNT: u32 = 0x0;
    const LIST_FIRST: u32 = 0x4;
    const SEQ_NEXT: u32 = 0xc8;
    const TRACK_ACTIVE: u32 = 0x18;
    const LIST: u32 = DATA + 0x100;
    const SEQS: u32 = DATA + 0x1000;
    const TRIGS: u32 = DATA + 0x600;
    const OUT: u32 = DATA + 0x2000;
    const STREAM: u32 = DATA + 0x300;
    const VTABLE: u32 = DATA + 0x400;
    const FILE: u32 = DATA + 0x500;
    const MDF_DATA: u32 = DATA + 0x3000;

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

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero (the old bodies pass entry registers on to their callees, which the call
    /// log compares).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 8] = [0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 100.0, -77.25];
        if r.next_u32() % 7 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 8) as usize].to_bits()
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers: the allocator a fresh block, the constructor its `this`,
    /// `strcasecmp` a bit of the script (0: equal), everything else a hash of the call index;
    /// `f0` depends on the arguments.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h =
            fakes::mix(((n as u64) << 32) ^ addr as u64 ^ c.g[A0][0] ^ c.g[A1][0].rotate_left(9));
        let v0 = match addr {
            EA_MEM_ALLOC_NAMED => ALLOC_MEM + 0x40 * (n % 64),
            ANIM_SEQUENCE_CTOR => c.g[A0][0] as u32,
            STRCASECMP => (c.bus.read32(SC_BITS) >> (n % 32)) & 1,
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.f[0] = h as u32;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes! {
        (fk_alloc, PV_ALLOC, EA_MEM_ALLOC_NAMED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free, PV_MEM_FREE, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_ctor, PV_CTOR, ANIM_SEQUENCE_CTOR, ssx3_ee::s10::OVERRIDE_00313508, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_fade_out, PV_FADE_OUT, ANIM_SEQUENCE_FADE_OUT, ssx3_ee::s10::OVERRIDE_00313A20, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_anim, PV_SET_ANIM, SET_TRACK_ANIM, ssx3_ee::s10::OVERRIDE_00313C50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_time, PV_SET_TIME, SET_TRACK_TIME, ssx3_ee::s10::OVERRIDE_00313CF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_loop, PV_SET_LOOP, SET_TRACK_LOOP, ssx3_ee::s10::OVERRIDE_00313D40, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_blend, PV_BLEND, GET_TRACK_BLEND_WEIGHT, ssx3_ee::s10::OVERRIDE_00313D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_seq_save, PV_SEQ_SAVE, ANIM_SEQUENCE_SAVE, ssx3_ee::s10::OVERRIDE_00313DD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_push_new, PV_PUSH_NEW, ANIM_SEQ_LIST_PUSH_NEW, ssx3_ee::s10::OVERRIDE_003142F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mdf_free, PV_MDF_FREE, MDF_FILE_FREE, ssx3_ee::s10::OVERRIDE_003149D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_create_model, PV_CREATE_MODEL, MDF_FILE_CREATE_MODEL, ssx3_ee::s10::OVERRIDE_00314CB0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_strcasecmp, PV_STRCASECMP, STRCASECMP, ssx3_ee::s15::OVERRIDE_0041AA88, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The sequence `i` (0x100 apart).
    fn seq_at(i: u32) -> u32 {
        SEQS + 0x100 * i
    }

    /// `n` sequences linked from the list head (`n` may be 0); every word of them random, the
    /// track flags 0, 1 or 7; the count right, one too many, or -1.
    fn list_of(c: &mut Cpu, r: &mut Rng, n: u32) {
        let count = pick(r, &[n, n, n + 1, 0xffff_ffff]);
        put32(c, LIST + LIST_COUNT, count);
        put32(c, LIST + LIST_FIRST, if n == 0 { 0 } else { seq_at(0) });
        for i in 0..n {
            let s = seq_at(i);
            for w in 0..0x34 {
                let v = r.next_u32();
                put32(c, s + 4 * w, v);
            }
            for t in 0..TRACKS {
                let active = pick(r, &[0, 1, 1, 7]);
                put32(c, s + TRACK_SIZE * t + TRACK_ACTIVE, active);
            }
            put32(c, s + SEQ_NEXT, if i + 1 < n { seq_at(i + 1) } else { 0 });
            put32(c, s + SEQ_TRIGGERS, 0);
        }
    }

    /// `n` trigger nodes linked from the sequence's list head; keys from a small set, flags 0 or 1.
    fn triggers(c: &mut Cpu, r: &mut Rng, seq: u32, n: u32) {
        put32(c, seq + SEQ_TRIGGERS, if n == 0 { 0 } else { TRIGS });
        for i in 0..n {
            let t = TRIGS + TRIG_SIZE * i;
            put32(c, t + TRIG_KEY, pick(r, &[1, 2, 3]));
            put32(c, t + TRIG_ACTIVE, pick(r, &[0, 1, 1]));
            put32(c, t + TRIG_TIME, r.next_u32());
            put32(c, t + TRIG_NEXT, if i + 1 < n { t + TRIG_SIZE } else { 0 });
        }
    }

    /// The stream: a vtable whose slot `+8` is `{ delta, FAKE }`.
    fn stream(c: &mut Cpu, r: &mut Rng) {
        put32(c, STREAM, VTABLE);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VTABLE + 8, delta as u16);
        put32(c, VTABLE + 12, fakes::FAKE);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// Tracks 0, 1, 2 and further (and a wrapping index); random weight bits.
    #[test]
    fn set_track_weight_boundary() {
        run(a_set_track_weight, 0x0031_3d28, SEEDS, &|c, r, _| {
            let track = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[SEQS, track]);
            c.f[12] = rf(r);
        });
    }

    #[test]
    fn set_track_loop_boundary() {
        run(a_set_track_loop, 0x0031_3d40, SEEDS, &|c, r, _| {
            let track = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            let looping = pick(r, &[0, 1, 5]);
            args(c, &[SEQS, track, looping]);
        });
    }

    /// A list with random words in it.
    #[test]
    fn list_init_boundary() {
        run(a_list_init, 0x0031_42e8, 40, &|c, r, _| {
            list_of(c, r, 2);
            args(c, &[LIST]);
        });
    }

    #[test]
    fn mdf_file_ctor_boundary() {
        store_v0!(t, a_mdf_file_ctor);
        run(t, 0x0031_4978, 40, &|c, r, _| {
            put32(c, FILE, r.next_u32());
            args(c, &[FILE]);
        });
    }

    /// Positive and negative model-section offsets (the halfword is signed), any second offset.
    #[test]
    fn mdf_file_parse_header_boundary() {
        run(a_mdf_file_parse_header, 0x0031_4aa0, SEEDS, &|c, r, _| {
            for w in 0..8 {
                let v = r.next_u32();
                put32(c, FILE + 4 * w, v);
            }
            let half = pick(r, &[0x10, 0x7ffc, 0x8000, 0xfff0, 0xffff, 0]);
            c.bus.write16(MDF_DATA + 6, half as u16);
            let any = r.next_u32();
            let second = pick(r, &[0, 0x40, 0xffff_ff00, any]);
            put32(c, MDF_DATA + 8, second);
            args(c, &[FILE, MDF_DATA]);
        });
    }

    /// Empty list (head only), one, two and four sequences already in it; a bad count.
    #[test]
    fn list_append_boundary() {
        run(a_list_append, 0x0031_4368, SEEDS, &|c, r, _| {
            let n = pick(r, &[0, 1, 2, 4]);
            list_of(c, r, n);
            let new = seq_at(5);
            put32(c, new + SEQ_NEXT, r.next_u32());
            args(c, &[LIST, new]);
        });
    }

    /// No sequences, one and several; every track active or not, random user doublewords,
    /// layers, flags, blend quadwords and times (the weight comes from the faked callee).
    #[test]
    fn list_collect_tracks_boundary() {
        store_v0!(t, a_list_collect_tracks);
        run(t, 0x0031_4418, SEEDS, &|c, r, _| {
            arm(c);
            let n = pick(r, &[0, 1, 2, 3]);
            list_of(c, r, n);
            args(c, &[LIST, OUT]);
        });
    }

    /// Lists of 0, 1, 2 and 3 sequences; random time bits.
    #[test]
    fn list_fade_out_all_boundary() {
        run(a_list_fade_out_all, 0x0031_46d0, SEEDS, &|c, r, _| {
            arm(c);
            let n = pick(r, &[0, 1, 2, 3]);
            list_of(c, r, n);
            args(c, &[LIST]);
            c.f[12] = rf(r);
        });
    }

    /// An empty list, and lists with one, two and three triggers; every node taken off.
    #[test]
    fn free_triggers_boundary() {
        run(a_free_triggers, 0x0031_3c08, SEEDS, &|c, r, _| {
            arm(c);
            list_of(c, r, 1);
            let n = pick(r, &[0, 1, 2, 3]);
            triggers(c, r, seq_at(0), n);
            args(c, &[seq_at(0)]);
        });
    }

    /// Empty list; a key that is first, later or not there; active and inactive nodes (an
    /// inactive match is skipped for a later active one).
    #[test]
    fn remove_event_trigger_boundary() {
        run(a_remove_event_trigger, 0x0031_3ba8, SEEDS, &|c, r, _| {
            arm(c);
            list_of(c, r, 1);
            let n = pick(r, &[0, 1, 2, 3, 4]);
            triggers(c, r, seq_at(0), n);
            let key = pick(r, &[1, 2, 3, 4]);
            args(c, &[seq_at(0), key]);
        });
    }

    #[test]
    fn add_trigger_boundary() {
        run(a_add_trigger, 0x0031_3a70, SEEDS, &|c, r, _| {
            arm(c);
            list_of(c, r, 1);
            let n = pick(r, &[0, 1, 2]);
            triggers(c, r, seq_at(0), n);
            args(c, &[seq_at(0), r.next_u32()]);
            c.f[12] = rf(r);
        });
    }

    #[test]
    fn add_event_trigger_boundary() {
        run(a_add_event_trigger, 0x0031_3ad8, SEEDS, &|c, r, _| {
            arm(c);
            list_of(c, r, 1);
            let n = pick(r, &[0, 1, 2]);
            triggers(c, r, seq_at(0), n);
            args(c, &[seq_at(0), r.next_u32()]);
        });
    }

    /// Empty list and lists with sequences; the constructor answers its `this`.
    #[test]
    fn list_push_new_boundary() {
        store_v0!(t, a_list_push_new);
        run(t, 0x0031_42f8, SEEDS, &|c, r, _| {
            arm(c);
            let n = pick(r, &[0, 1, 2]);
            list_of(c, r, n);
            let ty = pick(r, &[0, 1, 5, 0xffff_ffff]);
            args(c, &[LIST, ty]);
        });
    }

    #[test]
    fn list_push_anim_boundary() {
        store_v0!(t, a_list_push_anim);
        run(t, 0x0031_4518, SEEDS, &|c, r, _| {
            arm(c);
            let n = pick(r, &[0, 1]);
            list_of(c, r, n);
            args(c, &[LIST, r.next_u32(), r.next_u32()]);
            c.f[12] = rf(r);
        });
    }

    #[test]
    fn list_push_looping_anim_boundary() {
        store_v0!(t, a_list_push_looping_anim);
        run(t, 0x0031_4588, SEEDS, &|c, r, _| {
            arm(c);
            let n = pick(r, &[0, 1]);
            list_of(c, r, n);
            args(c, &[LIST, r.next_u32(), r.next_u32()]);
            c.f[12] = rf(r);
        });
    }

    /// Sequences with no, one and several triggers; the stream's `Write` is a fake address.
    #[test]
    fn sequence_save_boundary() {
        run(a_sequence_save, 0x0031_3dd0, SEEDS, &|c, r, _| {
            list_of(c, r, 1);
            let n = pick(r, &[0, 1, 2, 4]);
            triggers(c, r, seq_at(0), n);
            stream(c, r);
            args(c, &[seq_at(0), STREAM]);
        });
    }

    /// Counts 0, 1, 2, 3, one too many and a negative one; the faked `AnimSequence_Save` per
    /// sequence.
    #[test]
    fn list_save_boundary() {
        run(a_list_save, 0x0031_47f0, SEEDS, &|c, r, _| {
            arm(c);
            let n = pick(r, &[0, 1, 2, 3]);
            list_of(c, r, n);
            stream(c, r);
            args(c, &[LIST, STREAM]);
        });
    }

    /// The buffer there or not; the destructor with and without the delete bit.
    #[test]
    fn mdf_file_dtor_boundary() {
        run(a_mdf_file_dtor, 0x0031_4988, SEEDS, &|c, r, _| {
            arm(c);
            let buffer = pick(r, &[0, ALLOC_MEM]);
            put32(c, FILE, buffer);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[FILE, flags]);
        });
    }

    #[test]
    fn mdf_file_free_boundary() {
        run(a_mdf_file_free, 0x0031_49d0, SEEDS, &|c, r, _| {
            arm(c);
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, FILE + 4 * w, v);
            }
            let buffer = pick(r, &[0, ALLOC_MEM]);
            put32(c, FILE, buffer);
            args(c, &[FILE]);
        });
    }

    /// No models (also a negative count), one and several; `strcasecmp` equal at the first, a
    /// later and no record (the answer bits).
    #[test]
    fn mdf_file_create_model_by_name_boundary() {
        store_v0!(t, a_mdf_file_create_model_by_name);
        run(t, 0x0031_4c00, SEEDS, &|c, r, _| {
            arm(c);
            put32(c, FILE + MDF_HEADER, MDF_DATA);
            put32(c, FILE + MDF_MODELS, MDF_DATA + 0x100);
            let count = pick(r, &[0, 1, 2, 3, 0xffff, 0x8000]);
            c.bus.write16(MDF_DATA + HEADER_MODEL_COUNT, count as u16);
            let any = r.next_u32() | 1;
            let bits = pick(
                r,
                &[0xffff_ffff, 0xffff_fffe, 0xffff_fffc, 0xffff_fff8, 0, any],
            );
            put32(c, SC_BITS, bits);
            args(c, &[FILE, DATA + 0x200]);
        });
    }

    // --- List 2. ---------------------------------------------------------------------------------

    /// The second batch of gated fakes (their own module: `gate_fakes!` defines `arm`).
    mod g2 {
        use super::*;

        gate_fakes! {
            (fk_remove_event, PV_REMOVE_EVENT, ANIM_SEQUENCE_REMOVE_EVENT_TRIGGER, ssx3_ee::s10::OVERRIDE_00313BA8, ssx3_game_base::difftest::fakes::deleted_body),
            (fk_free_triggers, PV_FREE_TRIGGERS, ANIM_SEQUENCE_FREE_TRIGGERS, ssx3_ee::s10::OVERRIDE_00313C08, ssx3_game_base::difftest::fakes::deleted_body),
            (fk_parse_header, PV_PARSE_HEADER, MDF_FILE_PARSE_HEADER, ssx3_ee::s10::OVERRIDE_00314AA0, ssx3_game_base::difftest::fakes::deleted_body),
            (fk_append, PV_APPEND, ANIM_SEQ_LIST_APPEND, ssx3_ee::s10::OVERRIDE_00314368, ssx3_game_base::difftest::fakes::deleted_body),
            (fk_seq_load, PV_SEQ_LOAD, ANIM_SEQUENCE_LOAD, ssx3_ee::s10::OVERRIDE_00314050, ssx3_game_base::difftest::fakes::deleted_body),
            (fk_loadpack, PV_LOADPACK, FILE_LOADPACK, ssx3_ee::s14::OVERRIDE_003E22F0, ssx3_game_base::difftest::fakes::deleted_body),
            (fk_mem_set, PV_MEM_SET, EA_MEM_SET, ssx3_ee::s14::OVERRIDE_003E6448, ssx3_game_base::difftest::fakes::deleted_body),
        }

        /// Both batches on.
        pub fn arm_all(c: &mut Cpu) {
            super::arm(c);
            arm(c);
        }
    }

    /// A stream whose `Read` (vtable slot `+0x10`) is a fake address, and the word the read of the
    /// count leaves where each side reads it (the old frame's `sp - 0x80`, the typed side's lent
    /// word at `sp - 0x10`; nothing writes them, the fakes do not read).
    fn read_stream(c: &mut Cpu, r: &mut Rng, count: u32) {
        put32(c, STREAM, VTABLE);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VTABLE + 0x10, delta as u16);
        put32(c, VTABLE + 0x14, fakes::FAKE);
        put32(c, crate::difftest::SP - 0x80, count);
        put32(c, crate::difftest::SP - 0x10, count);
    }

    /// Lists of 0, 1, 2 and 3 sequences; keys that are and are not in range.
    #[test]
    fn list_remove_event_trigger_boundary() {
        run(
            a_list_remove_event_trigger,
            0x0031_4718,
            SEEDS,
            &|c, r, _| {
                g2::arm_all(c);
                let n = pick(r, &[0, 1, 2, 3]);
                list_of(c, r, n);
                args(c, &[LIST, r.next_u32()]);
            },
        );
    }

    /// An empty list (leaves at once) and lists of one, two and three sequences (counts right,
    /// one too many, -1).
    #[test]
    fn list_clear_boundary() {
        run(a_list_clear, 0x0031_4668, SEEDS, &|c, r, _| {
            g2::arm_all(c);
            let n = pick(r, &[0, 1, 2, 3]);
            list_of(c, r, n);
            args(c, &[LIST]);
        });
    }

    #[test]
    fn mdf_file_set_data_boundary() {
        run(a_mdf_file_set_data, 0x0031_4a18, SEEDS, &|c, r, _| {
            g2::arm_all(c);
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, FILE + 4 * w, v);
            }
            let x = r.next_u32();
            let d = pick(r, &[MDF_DATA, 0, x]);
            args(c, &[FILE, d]);
        });
    }

    #[test]
    fn mdf_file_set_borrowed_data_boundary() {
        run(
            a_mdf_file_set_borrowed_data,
            0x0031_4a40,
            SEEDS,
            &|c, r, _| {
                g2::arm_all(c);
                for w in 0..4 {
                    let v = r.next_u32();
                    put32(c, FILE + 4 * w, v);
                }
                let x = r.next_u32();
                let d = pick(r, &[MDF_DATA, 0, x]);
                args(c, &[FILE, d]);
            },
        );
    }

    /// No triggers; keys that match first, later or not; times equal (also +0 and -0, which
    /// compare equal) or different; active and inactive nodes.
    #[test]
    fn sequence_remove_trigger_boundary() {
        run(a_sequence_remove_trigger, 0x0031_3b38, SEEDS, &|c, r, _| {
            g2::arm_all(c);
            list_of(c, r, 1);
            let n = pick(r, &[0, 1, 2, 3, 4]);
            triggers(c, r, seq_at(0), n);
            const T: [u32; 4] = [0, 0x8000_0000, 0x3f80_0000, 0x4040_0000];
            for i in 0..n {
                let t = pick(r, &T);
                put32(c, TRIGS + TRIG_SIZE * i + TRIG_TIME, t);
            }
            let key = pick(r, &[1, 2, 3, 4]);
            args(c, &[seq_at(0), key]);
            c.f[12] = pick(r, &T);
        });
    }

    /// The loader's data pointer becomes the buffer.
    #[test]
    fn mdf_file_load_boundary() {
        run(a_mdf_file_load, 0x0031_4a60, SEEDS, &|c, r, _| {
            g2::arm_all(c);
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, FILE + 4 * w, v);
            }
            args(c, &[FILE, r.next_u32(), r.next_u32()]);
        });
    }

    /// As `create_model_by_name`: no models (also a negative count), one and several; equal at
    /// the first, a later and no record.
    #[test]
    fn mdf_file_has_model_boundary() {
        store_v0!(t, a_mdf_file_has_model);
        run(t, 0x0031_4ae0, SEEDS, &|c, r, _| {
            g2::arm_all(c);
            put32(c, FILE + MDF_HEADER, MDF_DATA);
            put32(c, FILE + MDF_MODELS, MDF_DATA + 0x100);
            let count = pick(r, &[0, 1, 2, 3, 0xffff, 0x8000]);
            c.bus.write16(MDF_DATA + HEADER_MODEL_COUNT, count as u16);
            let any = r.next_u32() | 1;
            let bits = pick(
                r,
                &[0xffff_ffff, 0xffff_fffe, 0xffff_fffc, 0xffff_fff8, 0, any],
            );
            put32(c, SC_BITS, bits);
            args(c, &[FILE, DATA + 0x200]);
        });
    }

    #[test]
    fn mdf_file_find_model_boundary() {
        store_v0!(t, a_mdf_file_find_model);
        run(t, 0x0031_4b70, SEEDS, &|c, r, _| {
            g2::arm_all(c);
            put32(c, FILE + MDF_HEADER, MDF_DATA);
            put32(c, FILE + MDF_MODELS, MDF_DATA + 0x100);
            let count = pick(r, &[0, 1, 2, 3, 0xffff, 0x8000]);
            c.bus.write16(MDF_DATA + HEADER_MODEL_COUNT, count as u16);
            let any = r.next_u32() | 1;
            let bits = pick(
                r,
                &[0xffff_ffff, 0xffff_fffe, 0xffff_fffc, 0xffff_fff8, 0, any],
            );
            put32(c, SC_BITS, bits);
            args(c, &[FILE, DATA + 0x200]);
        });
    }

    /// Trigger counts 0, 1, 2, 3 and -1; the sequence's list empty (first node becomes the head)
    /// or not (the first node hangs off the old head).
    #[test]
    fn sequence_load_boundary() {
        run(a_sequence_load, 0x0031_4050, SEEDS, &|c, r, _| {
            g2::arm_all(c);
            list_of(c, r, 1);
            let n = pick(r, &[0, 0, 1, 2]);
            triggers(c, r, seq_at(0), n);
            let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            read_stream(c, r, count);
            args(c, &[seq_at(0), STREAM]);
        });
    }

    /// Sequence counts 0, 1, 2, 3 and -1 (the list's own count is cleared in all).
    #[test]
    fn list_load_boundary() {
        run(a_list_load, 0x0031_4880, SEEDS, &|c, r, _| {
            g2::arm_all(c);
            let n = pick(r, &[0, 1, 2]);
            list_of(c, r, n);
            let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            read_stream(c, r, count);
            args(c, &[LIST, STREAM]);
        });
    }
}
