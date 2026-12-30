//! `replaycache` (replay), part 6 (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-replaycache-6`): the instrument-sequence heap wrappers and instance
//! life cycle (`InSeq_HeapNew`/`Delete`, the ramp track and channel start, instance stop, setup
//! and release, the pool constructor) and the replay save-out state machine's small steps
//! (`Replay_WriteSaveBlock` and the snapshot and cache writers).
//!
//! The sequence player's objects are typed (`ssx3_game_base::inseq_state`, issue #407): the
//! `InSeq` and its pool nodes (adopted in `InSeq_ctor`), the players ("instances", node `+0x8`),
//! the entities ("channels", adopted after `InSeq_InstanceSetup`'s `new[]`), the channels
//! ("tracks", adopted by the constructors `InSeq_ChannelStart` calls) and the object channel's
//! entries (adopted after their `HeapAlloc` in `InSeq_RampTrackStart`). What stays raw: the
//! heap word before a `HeapNew` object, the `new[]` cookies, the channel-pointer tables, the
//! channel vptrs and the loaded script data (headers, keys).
//!
//! Every callee (and every function of this unit that another function here calls) is a `gcall`
//! by address, so the call logs match the old bodies'. The tail-call wrappers
//! (`InSeq_HeapNewArray`, `InSeq_HeapDeleteArray`, `Replay_EndSave`, `Replay_ResetOnLoad`) pass
//! their four argument registers on.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames (the
//! one-word `flags` and Huffman size buffers are lent guest memory of 0x10 bytes,
//! `scratch::lend`), the stale argument registers the old bodies pass on to
//! callees that take fewer arguments, the jump-out of `Replay_WriteSaveBlock` for a table entry
//! that is none of the twelve real targets (the table in the image holds only those), the
//! `Replay_DebugPrintfStub` register spill (it lands in the stack window), and the register
//! leftovers. `Replay_WriteSaveBlock` halts with a message when it goes round a million times
//! without finishing (the old body would run on until the machine's event budget).

/// `InSeq_HeapAlloc(heap, size)`.
#[cfg(test)]
const IN_SEQ_HEAP_ALLOC: u32 = 0x0027_2308;
/// `InSeq_HeapNew(base, heap)`.
#[cfg(test)]
const IN_SEQ_HEAP_NEW: u32 = 0x0027_2488;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{
    ARRAY_COOKIE, ChannelKind, IN_SEQ_HEAP, NODE_PLAYER, ObjectEntry, ScriptMainNode,
    ScriptPlayerEntity, adopt_in_seq, adopt_object_entry, adopt_script_main_node,
    adopt_script_player_entity, read_channel_object, read_script_player, read_script_player_entity,
    with_channel_object, with_in_seq, with_script_main_node, with_script_player,
    with_script_player_entity,
};
use ssx3_game_base::replay::{Replay, read_frame, read_replay, with_replay};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `InSeq_HeapFree(heap, p)`.
#[cfg(test)]
const IN_SEQ_HEAP_FREE: u32 = 0x0027_23a8;
/// `InSeq_HeapDelete(p)`.
#[cfg(test)]
const IN_SEQ_HEAP_DELETE: u32 = 0x0027_24e8;
/// `InSeq_HeapNewArray(base, heap)`.
#[cfg(test)]
const IN_SEQ_HEAP_NEW_ARRAY: u32 = 0x0027_24c8;
/// `InSeq_HeapDeleteArray(p)`.
#[cfg(test)]
const IN_SEQ_HEAP_DELETE_ARRAY: u32 = 0x0027_2510;
/// `InSeq_HeapInit(heap, data, size)`.
#[cfg(test)]
const IN_SEQ_HEAP_INIT: u32 = 0x0027_22e0;
/// `InSeq_Instance_ctor(this)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_CTOR: u32 = 0x0027_4518;
/// The four track constructors: curve, ramp, span and event.
const IN_SEQ_CURVE_TRACK_CTOR: u32 = 0x0027_25b8;
const IN_SEQ_RAMP_TRACK_CTOR: u32 = 0x0027_34a8;
const IN_SEQ_SPAN_TRACK_CTOR: u32 = 0x0027_2d68;
const IN_SEQ_EVENT_TRACK_CTOR: u32 = 0x0027_3180;
/// `InSeq_InstanceGetListener(owner_or_instance)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_GET_LISTENER: u32 = 0x0027_4d70;
/// `InSeq_ChannelStop(channel)`, `InSeq_Channel_ctor(channel)`, `InSeq_ChannelSetup(channel,
/// data, listener)`, `InSeq_ChannelRelease(channel)`, `InSeq_Channel_dtor(channel, flags)`.
#[cfg(test)]
const IN_SEQ_CHANNEL_STOP: u32 = 0x0027_3dc0;
#[cfg(test)]
const IN_SEQ_CHANNEL_CTOR: u32 = 0x0027_3938;
#[cfg(test)]
const IN_SEQ_CHANNEL_SETUP: u32 = 0x0027_39b8;
#[cfg(test)]
const IN_SEQ_CHANNEL_RELEASE: u32 = 0x0027_3a00;
#[cfg(test)]
const IN_SEQ_CHANNEL_DTOR: u32 = 0x0027_3970;
/// `InSeq_InstanceStop(instance)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_STOP: u32 = 0x0027_4918;
/// `InSeq_RampTrackActivateKey(track, key)` and `InSeq_RampTrackNextKey(track)`.
#[cfg(test)]
const IN_SEQ_RAMP_TRACK_ACTIVATE_KEY: u32 = 0x0027_3860;
#[cfg(test)]
const IN_SEQ_RAMP_TRACK_NEXT_KEY: u32 = 0x0027_38f8;
/// `Replay_FreeSaveBuffers(replay)` and `Replay_ResetState(replay)`.
const REPLAY_FREE_SAVE_BUFFERS: u32 = 0x0027_0f78;
#[cfg(test)]
const REPLAY_RESET_STATE: u32 = 0x0026_f228;
/// The save-out steps `Replay_WriteSaveBlock` runs by state, in state order 0 to 9, and
/// `Replay_FlushSaveOutput`.
#[cfg(test)]
const REPLAY_FLUSH_SAVE_OUTPUT: u32 = 0x0027_0fc0;
const REPLAY_SAVE_STEPS: [u32; 10] = [
    0x0027_1228, // Replay_SaveBuildHeader
    0x0027_12c0, // Replay_SaveWriteHeader
    0x0027_1348, // Replay_SaveBeginSnapshots
    0x0027_1380, // Replay_SaveWriteSnapshot
    0x0027_14e0, // Replay_SaveBeginCaches
    0x0027_1510, // Replay_SaveWriteCache
    0x0027_1620, // Replay_SaveComputePadding
    0x0027_1688, // Replay_SaveWritePadding
    0x0027_16f0, // Replay_NextSaveBlock
    0x0027_1708, // Replay_SaveWriteFooter
];
/// `Replay_SaveEmit(replay, data, size)`.
#[cfg(test)]
const REPLAY_SAVE_EMIT: u32 = 0x0027_1058;
/// The Huffman encoder `(src, src_len, dst, &out)` returning the encoded size.
const HUFFMAN_ENCODE: u32 = 0x002c_a100;
/// `Replay_QueueFrame(frame, 1)` (called on the next frame of the write queue).
#[cfg(test)]
const REPLAY_QUEUE_FRAME: u32 = 0x0026_ed90;

// --- Guest data. --------------------------------------------------------------------------------

/// `gp` of the game; the word at `gp + 0x398` is the size of the header the heap puts in front
/// of an object (the heap pointer).
const GP_BASE: u32 = 0x004a_30f0;
const GP_HEAP_HEADER: u32 = 0x398;

/// `Replay.InputCache` (`+0x48c`): only for a slot index the game never reaches.
const INPUT_CACHE_AT: u32 = 0x48c;
// The replay words the fixtures set (`Replay` field offsets).
#[cfg(test)]
const R_SAVE_STATE: u32 = 0x638;
#[cfg(test)]
const R_SAVE_TMP: u32 = 0x640;
#[cfg(test)]
const R_SAVE_USED: u32 = 0x64c;
#[cfg(test)]
const R_SAVE_INDEX: u32 = 0x654;
#[cfg(test)]
const R_SAVE_LIMIT: u32 = 0x658;
#[cfg(test)]
const R_SAVE_FRAME: u32 = 0x65c;
#[cfg(test)]
const R_SNAP_BLOCK: u32 = 0x660;
#[cfg(test)]
const R_CACHE_BLOCK: u32 = 0x66c;
#[cfg(test)]
const R_CACHE_SETUP: u32 = 0x674;
#[cfg(test)]
const R_CACHES: u32 = INPUT_CACHE_AT;
#[cfg(test)]
const R_SAVE_FRAME_END: u32 = 0x3d0;
/// `Replay_WriteSaveBlock` stops filling a block once this many bytes are used.
const SAVE_BLOCK_SIZE: i32 = 16384;
/// The save-out state of the last step, and the one the table maps to the "advance" arm.
const SAVE_STATE_DONE: u32 = 0xb;
const SAVE_STATE_ADVANCE: u32 = 10;

/// The bytes of a pool node and of a script entity.
const NODE_SIZE: u32 = ScriptMainNode::SIZE;
const ENTITY_SIZE: u32 = ScriptPlayerEntity::SIZE;
/// An object channel's key list (script data): the key count at `+0`, the entry count at `+2`,
/// keys from `+4` (the key flags halfword is at `+4` of a key).
const RAMP_KEYS_FIRST: u32 = 4;

// --- Helpers. -----------------------------------------------------------------------------------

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

// --- Functions. ---------------------------------------------------------------------------------

/// `void* InSeq_HeapNew(base, heap)` (0x272488): `InSeq_HeapAlloc(heap, base + header)` with the
/// header size `gp[0x398]`; the heap pointer is stored at the block's first word (raw: allocator
/// metadata) and the object is the block advanced by the header size.
pub fn in_seq_heap_new(c: &mut Cpu, base: u32, heap: u32) -> R<u32> {
    let header = rd32(c, GP_BASE.wrapping_add(GP_HEAP_HEADER));
    let block = crate::replaycache::call_a5_heap_alloc(c, heap, base.wrapping_add(header))?;
    wr32(c, block, heap);
    Ok(block.wrapping_add(header))
}

/// `void InSeq_HeapDelete(p)` (0x2724e8): the heap pointer sits in the word `gp[0x398]` bytes
/// before `p`; `InSeq_HeapFree(*header, header)`.
pub fn in_seq_heap_delete(c: &mut Cpu, p: u32) -> R<()> {
    let header_size = rd32(c, GP_BASE.wrapping_add(GP_HEAP_HEADER));
    let header = p.wrapping_sub(header_size);
    let heap = rd32(c, header);
    crate::replaycache::call_in_seq_heap_free(c, heap, header)?;
    Ok(())
}

/// `void* InSeq_HeapNewArray(base, heap)` (0x2724c8): a tail call of `InSeq_HeapNew`, the
/// argument registers passed on.
pub fn in_seq_heap_new_array(c: &mut Cpu, a0: u32, a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    call_heap_new(c, a0, a1)
}

/// `void InSeq_HeapDeleteArray(p)` (0x272510): a tail call of `InSeq_HeapDelete`.
pub fn in_seq_heap_delete_array(c: &mut Cpu, a0: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    call_heap_delete(c, a0)
}

/// `int InSeq_ChannelGetHeaderField4(entity)` (0x274388, `cScriptPlayerEntity::GetNumVariations`):
/// the word at `+4` of the entity's block header (`mpBlockHeader->numVariations`, script data).
pub fn in_seq_channel_get_header_field4(c: &mut Cpu, entity: u32) -> u32 {
    let header = read_script_player_entity(c, entity, |e| e.block_header);
    rd32(c, header.wrapping_add(4))
}

/// `void* InSeq_InstanceSetUserData(player, data)` (0x274c10): swaps the player's `mpUserData`,
/// returning the old one.
pub fn in_seq_instance_set_user_data(c: &mut Cpu, player: u32, data: u32) -> u32 {
    with_script_player(c, player, |p| std::mem::replace(&mut p.user_data, data))
}

/// `void Replay_EndSave(replay)` (0x270ed8): `Replay_FreeSaveBuffers`, the argument registers
/// passed on.
pub fn replay_end_save(c: &mut Cpu, args: [u32; 4]) -> R<()> {
    gcall(c, REPLAY_FREE_SAVE_BUFFERS, args)?;
    Ok(())
}

/// `void Replay_ResetOnLoad(replay)` (0x270ef8): `Replay_ResetState`, the argument registers
/// passed on.
pub fn replay_reset_on_load(c: &mut Cpu, a0: u32, _a1: u32, _a2: u32, _a3: u32) -> R<()> {
    crate::frameptr::call_reset(c, a0)?;
    Ok(())
}

/// `void Replay_NextSaveBlock(replay)` (0x2716f0): clears the two save words at `+0x644` and
/// `+0x648` and advances the save state at `+0x638`. Returns the new state.
pub fn replay_next_save_block(c: &mut Cpu, replay: u32) -> u32 {
    with_replay(c, replay, advance_write_state)
}

/// Clear `WriteSrc` and `WriteSrcSize` and advance `WriteState`; the new state.
fn advance_write_state(r: &mut Replay) -> u32 {
    let state = r.write_state.wrapping_add(1);
    r.write_src = 0;
    r.write_src_size = 0;
    r.write_state = state;
    state
}

/// `Replay_DebugPrintfStub(fmt, ...)` (0x2718a8): returns `a0` (the compiled body only spills
/// the other argument registers into its own frame).
pub fn replay_debug_printf_stub(first: u32) -> u32 {
    first
}

/// The input cache in slot `index` (`replay.input_cache[index]`). The game only reaches the two
/// slots; any other index stays the old raw word read at that address.
fn input_cache_slot(c: &mut Cpu, replay: u32, index: u32) -> u32 {
    if index < 2 {
        read_replay(c, replay, |r| r.input_cache[index as usize])
    } else {
        rd32(
            c,
            replay.wrapping_add(index << 2).wrapping_add(INPUT_CACHE_AT),
        )
    }
}

/// Huffman-encode the pending block into `tmp + 4`, store the size word at `tmp` and emit it
/// (`Replay_SaveWriteSnapshot` and `_SaveWriteCache` share this).
fn encode_and_emit(c: &mut Cpu, this: u32, block: u32, len: u32, tmp: u32) -> R<()> {
    // The word `Huffman_Encode` is handed: guest memory.
    let size = lend(c, 0x10, |c, buf| {
        wr32(c, buf, 0);
        gcall(c, HUFFMAN_ENCODE, [block, len, tmp.wrapping_add(4), buf])
    })?;
    let tmp = read_replay(c, this, |r| r.write_tmp);
    wr32(c, tmp, size);
    crate::replaycache::call_save_emit(c, this, tmp, size.wrapping_add(4))?;
    Ok(())
}

/// `Replay_SaveWriteCache(replay)` (0x271510): one step of the cache write-out. Emits a pending
/// setup block, or Huffman-encodes the pending command frame and emits it, or starts the next
/// input cache's command frame, or moves on (the index past the limit counts the block).
pub fn replay_save_write_cache(c: &mut Cpu, this: u32) -> R<()> {
    let (setup, block, tmp, len, index, limit) = read_replay(c, this, |r| {
        (
            r.write_cache_save,
            r.write_cmd_frame,
            r.write_tmp,
            r.write_cmd_frame_size as u32,
            r.write_index,
            r.write_index_max,
        )
    });
    if setup != 0 {
        crate::replaycache::call_save_emit(c, this, setup, 8)?;
        with_replay(c, this, |r| r.write_cache_save = 0);
        return Ok(());
    }
    if block != 0 {
        // A pending command frame: Huffman-encode it into the temporary.
        encode_and_emit(c, this, block, len, tmp)?;
        with_replay(c, this, |r| r.write_cmd_frame = 0);
        return Ok(());
    }
    // No command frame: the next input cache, if any.
    if index >= limit {
        // Past the last index: count the block and finish.
        with_replay(c, this, |r| {
            advance_write_state(r);
        });
        return Ok(());
    }
    with_replay(c, this, |r| {
        r.write_cmd_frame = 0;
        r.write_cache_save = 0;
        r.write_cmd_frame_size = 0;
    });
    let cache = input_cache_slot(c, this, index as u32);
    if cache != 0 {
        // The slot holds a cache: start its command frame.
        let block = rd32(c, cache.wrapping_add(0xc));
        with_replay(c, this, |r| {
            r.write_cmd_frame = block;
            r.write_cache_save = tmp;
            r.write_cmd_frame_size = 0x8000;
        });
        wr32(c, tmp, 0x1111_1112);
        let first = rd32(c, cache);
        wr32(c, tmp.wrapping_add(4), first);
        with_replay(c, this, |r| r.write_index = index.wrapping_add(1));
        return Ok(());
    }
    with_replay(c, this, |r| {
        r.write_src = 0;
        r.write_index = index.wrapping_add(1);
        r.write_src_size = 0;
    });
    Ok(())
}

/// `Replay_SaveWriteSnapshot(replay)` (0x271380): write the next piece of the snapshot stream.
/// A pending encoded block is Huffman-encoded and emitted; otherwise the next frame of the
/// write queue is emitted as a header (its block queued); with no frame left the save state
/// advances.
pub fn replay_save_write_snapshot(c: &mut Cpu, this: u32) -> R<()> {
    let (block, tmp, len, frame) = read_replay(c, this, |r| {
        (
            r.write_block_data,
            r.write_tmp,
            r.write_block_data_size as u32,
            r.write_frame,
        )
    });
    if block != 0 {
        // A block is pending: encode it into the temporary + 4, store the size word, emit.
        encode_and_emit(c, this, block, len, tmp)?;
        with_replay(c, this, |r| r.write_block_data = 0);
        return Ok(());
    }
    // No block pending: the write queue.
    if frame == 0 {
        // Queue empty: advance the save state and clear the two words.
        with_replay(c, this, |r| {
            advance_write_state(r);
        });
        return Ok(());
    }
    // A frame: count it, queue its block, and emit its header.
    with_replay(c, this, |r| {
        r.write_frame_count = r.write_frame_count.wrapping_add(1);
    });
    crate::frameptr::call_snapshot_empty_hook_b(c)?;
    let (out, f) = read_replay(c, this, |r| (r.write_tmp, r.write_frame));
    wr32(c, out, 0x1111_1113);
    let (start, end, size, ranking, highlight_end) = read_frame(c, f, |fr| {
        (
            fr.frame_start_tick,
            fr.frame_end_tick,
            fr.size,
            fr.ranking,
            fr.highlight_end_tick,
        )
    });
    wr32(c, out.wrapping_add(0x8), start as u32);
    wr32(c, out.wrapping_add(0xc), end as u32);
    wr32(c, out.wrapping_add(0x24), 0x1111_1111);
    wr32(c, out.wrapping_add(0x4), size as u32);
    wr32(c, out.wrapping_add(0x14), ranking[0] as u32);
    wr32(c, out.wrapping_add(0x18), ranking[1] as u32);
    wr32(c, out.wrapping_add(0x1c), highlight_end[0] as u32);
    wr32(c, out.wrapping_add(0x20), highlight_end[1] as u32);
    wr32(c, out.wrapping_add(0x1c), highlight_end[0] as u32);
    crate::replaycache::call_save_emit(c, this, out, 0x28)?;
    // The frame's block becomes the pending one; the queue moves on.
    let f = read_replay(c, this, |r| r.write_frame);
    let (block, size, next) = read_frame(c, f, |fr| (fr.block, fr.size, fr.next));
    let end = with_replay(c, this, |r| {
        r.write_block_data = block;
        r.write_block_data_size = size;
        r.write_frame = next;
        r.save_frame
    });
    if next == 0 || next != end {
        return Ok(());
    }
    let after = read_frame(c, next, |fr| fr.next);
    with_replay(c, this, |r| r.write_frame = after);
    Ok(())
}

/// `bool Replay_WriteSaveBlock(replay, &buffer, &size)` (0x2710a8): fill the next block of the
/// save stream. At the last state nothing is written (size 0, false). Otherwise: flush, and
/// while fewer than 16384 bytes are used and the save state is not the last one, run the step
/// of the current state (0 to 9 the twelve-entry table's real targets, 10 advances to 11, the
/// rest do nothing); hands back the block (`+0x63c`) and its used size (true).
pub fn replay_write_save_block(c: &mut Cpu, this: u32, out_buffer: u32, out_size: u32) -> R<bool> {
    match replay_write_save_block_value(c, this)? {
        None => {
            wr32(c, out_size, 0);
            Ok(false)
        }
        Some((buffer, used)) => {
            wr32(c, out_size, used);
            wr32(c, out_buffer, buffer);
            Ok(true)
        }
    }
}

/// `Replay_WriteSaveBlock` as an owned result: `None` at the last state (nothing written; also
/// when the save state never finishes, which halts), else the block (`+0x63c`) and its used size.
/// The typed memory-card write callback consumes this instead of two out-pointers.
pub fn replay_write_save_block_value(c: &mut Cpu, this: u32) -> R<Option<(u32, u32)>> {
    let started = with_replay(c, this, |r| {
        if r.write_state == SAVE_STATE_DONE {
            return false;
        }
        r.write_size = 0;
        r.write_data = r.write_block;
        true
    });
    if !started {
        return Ok(None);
    }
    let mut rounds = 0u32;
    loop {
        crate::replaycache::call_flush_save_output(c, this)?;
        let (used, state) = read_replay(c, this, |r| (r.write_size, r.write_state));
        if used >= SAVE_BLOCK_SIZE {
            break;
        }
        if let Some(&step) = REPLAY_SAVE_STEPS.get(state as usize) {
            gcall(c, step, [this])?;
        } else if state == SAVE_STATE_ADVANCE {
            with_replay(c, this, |r| r.write_state = state.wrapping_add(1));
        }
        let (used, state) = read_replay(c, this, |r| (r.write_size, r.write_state));
        if used >= SAVE_BLOCK_SIZE {
            break;
        }
        if state == SAVE_STATE_DONE {
            break;
        }
        rounds += 1;
        if rounds >= 1 << 20 {
            (c.hooks.fatal)(
                c,
                0x0027_10a8,
                "Replay_WriteSaveBlock: the save state never finishes",
            );
            return Ok(None);
        }
    }
    let (used, buffer) = read_replay(c, this, |r| (r.write_size, r.write_block));
    Ok(Some((buffer, used as u32)))
}

/// `bool InSeq_RampTrackStart(this, keys, entity, flags)` (0x273530,
/// `cScriptPlayerChannelObject::Play`): starts an object channel. Stores `keys` (`mpData` and
/// `mpHeader`) and the entity (`mpOwner`); with keys, allocates the key list's entry count of
/// [`ObjectEntry`]s from the sequence heap (the entity's player's `InSeq`) into `mpObjectArray`
/// (each entry adopted), resets the key index and puts `mpNextKey` on the first key. While that
/// key has no flags it sets bit 0 of `*flags`, activates the next key and advances, until a key
/// with flags or the end. Returns whether the key list is non-empty.
pub fn in_seq_ramp_track_start(
    c: &mut Cpu,
    this: u32,
    keys: u32,
    entity: u32,
    flags: u32,
) -> R<u32> {
    with_channel_object(c, this, |t| {
        t.data = keys;
        t.owner = entity;
        t.header = keys;
    });
    if rd16(c, keys) != 0 {
        let records = rd16(c, keys.wrapping_add(2));
        let player = read_script_player_entity(c, entity, |e| e.owner);
        let heap = read_script_player(c, player, |p| p.manager).wrapping_add(IN_SEQ_HEAP);
        let block = crate::replaycache::call_a5_heap_alloc(
            c,
            heap,
            records.wrapping_mul(ObjectEntry::SIZE),
        )?;
        if block != 0 {
            for i in 0..records {
                adopt_object_entry(c, block.wrapping_add(i * ObjectEntry::SIZE));
            }
        }
        let (keys, first) = with_channel_object(c, this, |t| {
            t.object_array = block;
            t.next_key_index = 0;
            t.next_key = t.header.wrapping_add(RAMP_KEYS_FIRST);
            (t.header, t.next_key)
        });
        if first != 0 && rd16(c, keys.wrapping_add(8)) == 0 {
            loop {
                let word = rd32(c, flags);
                wr32(c, flags, word | 1);
                let cursor = read_channel_object(c, this, |t| t.next_key);
                crate::replaycache::call_ramp_track_activate_key(c, this, cursor)?;
                crate::replaycache::call_ramp_track_next_key(c, this)?;
                let cursor = read_channel_object(c, this, |t| t.next_key);
                if cursor == 0 || rd16(c, cursor.wrapping_add(4)) != 0 {
                    break;
                }
            }
        }
    }
    let keys = read_channel_object(c, this, |t| t.header);
    Ok((rd16(c, keys) != 0) as u32)
}

/// The channel kind of a channel record's type halfword, with its constructor.
fn channel_kind(kind: u32) -> Option<(ChannelKind, u32)> {
    match kind {
        0 => Some((ChannelKind::Spline, IN_SEQ_CURVE_TRACK_CTOR)),
        1 => Some((ChannelKind::Object, IN_SEQ_RAMP_TRACK_CTOR)),
        2 => Some((ChannelKind::Block, IN_SEQ_SPAN_TRACK_CTOR)),
        3 => Some((ChannelKind::Event, IN_SEQ_EVENT_TRACK_CTOR)),
        _ => None,
    }
}

/// `bool InSeq_ChannelStart(entity)` (0x273aa8, `cScriptPlayerEntity::SetupPlay`): builds the
/// entity's channels (one per record of its system header: spline, object, block or event, each
/// allocated with `InSeq_HeapNew` and built by its constructor, which adopts it; other kinds
/// only start what the channel-pointer table holds) and starts each through its virtual `Play`
/// (vtable at `+4`, slot `+8`; keys left and event bits accumulate), then sets `mIsPlaying`, asks
/// the player's comm interface for the entity comm (vtable `+0x30`) and notifies it (vtable
/// `+8`). Returns `mIsPlaying`.
pub fn in_seq_channel_start(c: &mut Cpu, this: u32) -> R<u32> {
    let (header, owner) = with_script_player_entity(c, this, |e| {
        e.setup_script_has_keys_left = 0;
        e.setup_script_initial_event_bits = 0;
        (e.system_header, e.owner)
    });
    if rd8(c, header.wrapping_add(2)) != 0 {
        let heap = read_script_player(c, owner, |p| p.manager).wrapping_add(IN_SEQ_HEAP);
        let count = rd8(c, header.wrapping_add(2));
        let tracks = crate::replaycache::call_a5_heap_alloc(c, heap, count << 2)?;
        let header = with_script_player_entity(c, this, |e| {
            e.channel_players = tracks;
            e.system_header
        });
        let first = rd16(c, header);
        let mut record = header.wrapping_add(first);
        if rd8(c, header.wrapping_add(2)) != 0 {
            let mut i = 0u32;
            loop {
                let this_record = record;
                let kind = rd16(c, this_record);
                record = record.wrapping_add(4);
                if let Some((kind, ctor)) = channel_kind(kind) {
                    let table = read_script_player_entity(c, this, |e| e.channel_players);
                    let slot = table.wrapping_add(i << 2);
                    let object = call_heap_new(c, kind.size(), heap)?;
                    let made = gcall(c, ctor, [object])?;
                    wr32(c, slot, made);
                }
                // Start the channel: vtable at +4 (raw), delta at +8, function at +0xc.
                let table = read_script_player_entity(c, this, |e| e.channel_players);
                let object = rd32(c, table.wrapping_add(i << 2));
                let vtable = rd32(c, object.wrapping_add(4));
                let delta = c.lh(vtable.wrapping_add(8)) as u32;
                let target = rd32(c, vtable.wrapping_add(0xc));
                // The flags word the channel's start fills: guest memory, read once after it.
                let (result, flags) = lend(c, 0x10, |c, buf| -> R<(u32, u32)> {
                    wr32(c, buf, 0);
                    let r = gcall(c, target, [object.wrapping_add(delta), record, this, buf])?;
                    Ok((r, rd32(c, buf)))
                })?;
                i += 1;
                let header = with_script_player_entity(c, this, |e| {
                    let left = result != 0 || e.setup_script_has_keys_left != 0;
                    e.setup_script_has_keys_left = left as i32;
                    e.setup_script_initial_event_bits |= flags as i32;
                    e.system_header
                });
                let size = rd16(c, this_record.wrapping_add(2));
                let more = (i as i32) < rd8(c, header.wrapping_add(2)) as i32;
                record = record.wrapping_add(size);
                if !more {
                    break;
                }
            }
        }
    }
    // Playing: ask the player's comm interface for the entity comm and notify it.
    let owner = with_script_player_entity(c, this, |e| {
        e.is_playing = 1;
        e.owner
    });
    let listener = crate::replaycache::call_a5_instance_get_listener(c, owner)?;
    if listener != 0 {
        let vtable = rd32(c, listener);
        let header = read_script_player_entity(c, this, |e| e.system_header);
        let delta = c.lh(vtable.wrapping_add(0x30)) as u32;
        let target = rd32(c, vtable.wrapping_add(0x34));
        let id = rd8(c, header.wrapping_add(3));
        let comm = gcall(c, target, [listener.wrapping_add(delta), this, id, header])?;
        with_script_player_entity(c, this, |e| e.entity_comm = comm);
    }
    let (comm, header) = read_script_player_entity(c, this, |e| (e.entity_comm, e.system_header));
    if comm != 0 {
        let vtable = rd32(c, comm);
        let delta = c.lh(vtable.wrapping_add(8)) as u32;
        let target = rd32(c, vtable.wrapping_add(0xc));
        let id = rd8(c, header.wrapping_add(3));
        gcall(c, target, [comm.wrapping_add(delta), this, id, target])?;
    }
    Ok(with_script_player_entity(c, this, |e| {
        e.waiting_play_exec = 1;
        e.is_playing as u32
    }))
}

/// `void InSeq_InstanceStop(player)` (0x274918, `cScriptPlayerMain::Stop`): nothing when the
/// play state is stopped; while an entity update runs only flags a deferred stop; otherwise
/// stops every entity (the system header's byte `+1` of them), clears the play state, frame,
/// pause and step counts (`mJumpFrame` and `mScriptLength` to -1) and tells the comm interface
/// (`GetListener`, vtable `+0x20`/`+0x24`).
pub fn in_seq_instance_stop(c: &mut Cpu, this: u32) -> R<()> {
    let go = with_script_player(c, this, |p| {
        if p.play_state == 0 {
            return false;
        }
        if p.entity_update_in_progress != 0 {
            p.do_stop_in_entity_update = 1;
            return false;
        }
        true
    });
    if !go {
        return Ok(());
    }
    let header = read_script_player(c, this, |p| p.system_header);
    if rd8(c, header.wrapping_add(1)) != 0 {
        let (mut i, mut off) = (0u32, 0u32);
        loop {
            let base = read_script_player(c, this, |p| p.entity_players);
            crate::replaycache::call_a5_channel_stop(c, base.wrapping_add(off))?;
            i += 1;
            off = off.wrapping_add(ENTITY_SIZE);
            let header = read_script_player(c, this, |p| p.system_header);
            if (i as i32) >= rd8(c, header.wrapping_add(1)) as i32 {
                break;
            }
        }
    }
    with_script_player(c, this, |p| {
        p.play_state = 0;
        p.curr_frame = 0.0;
        p.num_paused = 0;
        p.num_steps = 0;
        p.jump_frame = -1;
        p.script_length = -1;
    });
    let listener = crate::replaycache::call_a5_instance_get_listener(c, this)?;
    if listener != 0 {
        let vtable = rd32(c, listener);
        let delta = c.lh(vtable.wrapping_add(0x20)) as u32;
        let target = rd32(c, vtable.wrapping_add(0x24));
        gcall(c, target, [listener.wrapping_add(delta), this, listener])?;
    }
    Ok(())
}

/// `int InSeq_InstanceSetup(player, data, owner, player_id)` (0x2745c0,
/// `cScriptPlayerMain::Init`): binds a player to its script. Stores `player_id`, the `InSeq`
/// `owner`, `data` (also the system header), the defaults (`mJumpFrame` -1, `mNumSteps` and
/// `mLoopScript` 0) and the data header (`data + 0xc`) when the header is 13 bytes or more; for
/// the header's byte `+1` entities allocates the entity array (`InSeq_HeapNewArray(0x3c n +
/// 0x10, owner + 8)`, the count in the cookie), adopts and constructs each entity and sets each
/// up from the data after the header (`ChannelSetup` returns the bytes it used). Returns the
/// header's word `+8`.
pub fn in_seq_instance_setup(
    c: &mut Cpu,
    this: u32,
    data: u32,
    owner: u32,
    player_id: u32,
) -> R<u32> {
    let has_data_header = rd16(c, data.wrapping_add(2)) >= 0xd;
    with_script_player(c, this, |p| {
        p.id = player_id as i32;
        p.manager = owner;
        p.data = data;
        p.system_header = data;
        p.jump_frame = -1;
        p.num_steps = 0;
        p.loop_script = 0;
        if has_data_header {
            p.data_header = data.wrapping_add(0xc);
        }
    });
    let header_size = rd16(c, data.wrapping_add(2));
    let count = rd8(c, data.wrapping_add(1));
    let mut entity = data.wrapping_add(header_size);
    if count != 0 {
        let size = count.wrapping_mul(ENTITY_SIZE);
        let array = call_heap_new_array(
            c,
            size.wrapping_add(ARRAY_COOKIE),
            owner.wrapping_add(IN_SEQ_HEAP),
            0,
            0,
        )?;
        let entities = array.wrapping_add(ARRAY_COOKIE);
        wr32(c, array, count);
        let mut at = entities;
        for _ in 0..count {
            if array != 0 {
                adopt_script_player_entity(c, at);
            }
            crate::replaycache::call_channel_ctor(c, at)?;
            at = at.wrapping_add(ENTITY_SIZE);
        }
        let header = with_script_player(c, this, |p| {
            p.entity_players = entities;
            p.system_header
        });
        if rd8(c, header.wrapping_add(1)) != 0 {
            let (mut i, mut off) = (0u32, 0u32);
            loop {
                let base = read_script_player(c, this, |p| p.entity_players);
                let used = crate::replaycache::call_channel_setup(
                    c,
                    base.wrapping_add(off),
                    entity,
                    this,
                )?;
                entity = entity.wrapping_add(used);
                i += 1;
                off = off.wrapping_add(ENTITY_SIZE);
                let header = read_script_player(c, this, |p| p.system_header);
                if (i as i32) >= rd8(c, header.wrapping_add(1)) as i32 {
                    break;
                }
            }
        }
    }
    let header = read_script_player(c, this, |p| p.system_header);
    Ok(rd32(c, header.wrapping_add(8)))
}

/// `void InSeq_InstanceRelease(player)` (0x2746f8, `cScriptPlayerMain::DeInit`): when the
/// player has data, stops it, releases every entity, destroys the entity array backwards (the
/// count from its cookie) and deletes it, then resets the player to idle (`-1` ids, `1.0f`
/// speed, everything else 0).
pub fn in_seq_instance_release(c: &mut Cpu, this: u32) -> R<()> {
    if read_script_player(c, this, |p| p.data) == 0 {
        return Ok(());
    }
    call_instance_stop(c, this)?;
    let header = read_script_player(c, this, |p| p.system_header);
    if rd8(c, header.wrapping_add(1)) != 0 {
        let (mut i, mut off) = (0u32, 0u32);
        loop {
            let base = read_script_player(c, this, |p| p.entity_players);
            crate::replaycache::call_channel_release(c, base.wrapping_add(off))?;
            i += 1;
            off = off.wrapping_add(ENTITY_SIZE);
            let header = read_script_player(c, this, |p| p.system_header);
            if (i as i32) >= rd8(c, header.wrapping_add(1)) as i32 {
                break;
            }
        }
    }
    let array = read_script_player(c, this, |p| p.entity_players);
    if array != 0 {
        let count = rd32(c, array.wrapping_sub(ARRAY_COOKIE));
        let end = array.wrapping_add(count.wrapping_mul(ENTITY_SIZE));
        if array != end {
            let mut entity = end.wrapping_sub(ENTITY_SIZE);
            loop {
                crate::replaycache::call_channel_dtor(c, entity, 0)?;
                let first = read_script_player(c, this, |p| p.entity_players);
                let more = first != entity;
                entity = entity.wrapping_sub(ENTITY_SIZE);
                if !more {
                    break;
                }
            }
        }
        let array = read_script_player(c, this, |p| p.entity_players);
        call_heap_delete_array(c, array.wrapping_sub(ARRAY_COOKIE), 0, 0, 0)?;
    }
    with_script_player(c, this, |p| {
        p.jump_frame = -1;
        p.play_speed = 1.0;
        p.num_steps = 0;
        p.id = -1;
        p.data = 0;
        p.manager = 0;
        p.user_data = 0;
        p.system_header = 0;
        p.data_header = 0;
        p.entity_players = 0;
        p.loop_script = 0;
        p.play_state = 0;
        p.curr_frame = 0.0;
        p.num_paused = 0;
        p.script_length = -1;
    });
    Ok(())
}

/// `InSeq* InSeq_ctor(this, heap_data, heap_size, max_scripts, comm)` (0x272788,
/// `cInSeq::cInSeq`): initialises the heap (`this + 8`) over `heap_data`/`heap_size`, stores the
/// comm interface and `max_scripts`, allocates the node pool (`max_scripts * 0x58 + 0x10`, the
/// count in the cookie), adopts the `InSeq` and every node, constructs each node's player
/// (`InSeq_Instance_ctor(node + 8)`) and links the nodes into the unused list (`index = i`,
/// `pNext`/`pPrev` the neighbours, the first `pPrev` and the last `pNext` 0); the used list is
/// empty. Returns `this`.
pub fn in_seq_ctor(
    c: &mut Cpu,
    this: u32,
    heap_data: u32,
    heap_size: u32,
    max_scripts: u32,
    comm: u32,
) -> R<u32> {
    let heap = this.wrapping_add(IN_SEQ_HEAP);
    crate::replaycache::call_in_seq_heap_init(c, heap, heap_data, heap_size)?;
    with_in_seq(c, this, |s| {
        s.comm_interface = comm;
        s.max_scripts = max_scripts;
        s.script_heap = 0;
        s.script_unused = 0;
    });
    let array = call_heap_new_array(
        c,
        max_scripts
            .wrapping_mul(NODE_SIZE)
            .wrapping_add(ARRAY_COOKIE),
        heap,
        0,
        0,
    )?;
    let nodes = array.wrapping_add(ARRAY_COOKIE);
    wr32(c, array, max_scripts);
    adopt_in_seq(c, this);
    let mut node = nodes;
    for _ in 0..max_scripts {
        if array != 0 {
            adopt_script_main_node(c, node);
        }
        crate::replaycache::call_instance_ctor(c, node.wrapping_add(NODE_PLAYER))?;
        node = node.wrapping_add(NODE_SIZE);
    }
    let count = with_in_seq(c, this, |s| {
        s.script_heap = nodes;
        s.max_scripts
    });
    // Link the nodes: index, next and previous.
    if count != 0 {
        // The old loop compares the running index with the count as sign-extended 64-bit words.
        let mut i = 0u32;
        loop {
            let at = nodes.wrapping_add(i.wrapping_mul(NODE_SIZE));
            with_script_main_node(c, at, |n| {
                n.index = i as i32;
                n.next = at.wrapping_add(NODE_SIZE);
                n.prev = at.wrapping_sub(NODE_SIZE);
            });
            i = i.wrapping_add(1);
            if (i as i32 as i64 as u64) >= (count as i32 as i64 as u64) {
                break;
            }
        }
    }
    with_script_main_node(c, nodes, |n| n.prev = 0);
    let last = nodes
        .wrapping_add(count.wrapping_mul(NODE_SIZE))
        .wrapping_sub(NODE_SIZE);
    with_script_main_node(c, last, |n| n.next = 0);
    with_in_seq(c, this, |s| {
        s.script_used = 0;
        s.script_unused = s.script_heap;
    });
    Ok(this)
}

// --- Adapters. ----------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! adapter {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            let ra = $c.g[RA][0];
            let r: R<u32> = $call;
            done($c, ra, r);
        }
    };
}

fn four(c: &Cpu) -> [u32; 4] {
    [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)]
}

adapter!(a_heap_new, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_heap_new(c, a, b)
});
adapter!(a_heap_delete, |c| {
    let a = arg(c, 0);
    in_seq_heap_delete(c, a).map(|_| 0)
});
adapter!(a_heap_new_array, |c| {
    let (a0, a1, a2, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    in_seq_heap_new_array(c, a0, a1, a2, a3)
});
adapter!(a_heap_delete_array, |c| {
    let (a0, a1, a2, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    in_seq_heap_delete_array(c, a0, a1, a2, a3)
});
fn a_channel_get_header_field4(c: &mut Cpu) {
    adapt(c, e_channel_get_header_field4)
}

fn e_channel_get_header_field4(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_channel_get_header_field4(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_instance_set_user_data(c: &mut Cpu) {
    adapt(c, e_instance_set_user_data)
}

fn e_instance_set_user_data(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        in_seq_instance_set_user_data(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

adapter!(a_end_save, |c| {
    let a = four(c);
    replay_end_save(c, a).map(|_| 0)
});
adapter!(a_reset_on_load, |c| {
    let (a0, a1, a2, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    replay_reset_on_load(c, a0, a1, a2, a3).map(|_| 0)
});
fn a_empty_load_hook(c: &mut Cpu) {
    ret(c);
}
fn a_next_save_block(c: &mut Cpu) {
    adapt(c, e_next_save_block)
}

fn e_next_save_block(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        replay_next_save_block(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_debug_printf_stub(c: &mut Cpu) {
    adapt(c, e_debug_printf_stub)
}

fn e_debug_printf_stub(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        replay_debug_printf_stub(a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

adapter!(a_save_write_cache, |c| {
    let a = arg(c, 0);
    replay_save_write_cache(c, a).map(|_| 0)
});
adapter!(a_save_write_snapshot, |c| {
    let a = arg(c, 0);
    replay_save_write_snapshot(c, a).map(|_| 0)
});
adapter!(a_write_save_block, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_write_save_block(c, a, b, d).map(|v| v as u32)
});
adapter!(a_ramp_track_start, |c| {
    let (a, b, d, e) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    in_seq_ramp_track_start(c, a, b, d, e)
});
adapter!(a_channel_start, |c| {
    let a = arg(c, 0);
    in_seq_channel_start(c, a)
});
adapter!(a_instance_stop, |c| {
    let a = arg(c, 0);
    in_seq_instance_stop(c, a).map(|_| 0)
});
adapter!(a_instance_setup, |c| {
    let (a, b, d, e) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    in_seq_instance_setup(c, a, b, d, e)
});
adapter!(a_instance_release, |c| {
    let a = arg(c, 0);
    in_seq_instance_release(c, a).map(|_| 0)
});
adapter!(a_ctor, |c| {
    let (a, b, d, e, f) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    in_seq_ctor(c, a, b, d, e, f)
});

/// The replacements of this unit: (address, adapter, name).
/// InSeq_HeapNew called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_heap_new(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_heap_new)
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
        let r: R<u32> = {
            let (a, b) = (x0, x1);
            in_seq_heap_new(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_HeapDelete called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_heap_delete(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002724e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_heap_delete)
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
        let r: R<u32> = {
            let a = x0;
            in_seq_heap_delete(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelGetHeaderField4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_get_header_field4(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274388;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_get_header_field4)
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
        let v: u32 = {
            let a = x0;
            in_seq_channel_get_header_field4(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceStop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274918;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_stop)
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
        let r: R<u32> = {
            let a = x0;
            in_seq_instance_stop(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceSetUserData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_set_user_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274c10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_set_user_data)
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
        let v: u32 = {
            let (a, b) = (x0, x1);
            in_seq_instance_set_user_data(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_EmptyLoadHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_empty_load_hook(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270f18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_empty_load_hook)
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
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r: R<u32> = {
            let (a, b, d, e, f) = (x0, x1, x2, x3, x4);
            in_seq_ctor(c, a, b, d, e, f)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceSetup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_setup(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002745c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_setup)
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
        let r: R<u32> = {
            let (a, b, d, e) = (x0, x1, x2, x3);
            in_seq_instance_setup(c, a, b, d, e)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceRelease called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_release(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002746f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_release)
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
        let r: R<u32> = {
            let a = x0;
            in_seq_instance_release(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_ResetOnLoad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset_on_load(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270ef8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset_on_load)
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
        let r: R<u32> = {
            let (a0, a1, a2, a3) = (x0, x1, x2, x3);
            replay_reset_on_load(c, a0, a1, a2, a3).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_HeapNewArray called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_heap_new_array(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002724c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_heap_new_array)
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
        let r: R<u32> = {
            let (a0, a1, a2, a3) = (x0, x1, x2, x3);
            in_seq_heap_new_array(c, a0, a1, a2, a3)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_HeapDeleteArray called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_heap_delete_array(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272510;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_heap_delete_array)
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
        let r: R<u32> = {
            let (a0, a1, a2, a3) = (x0, x1, x2, x3);
            in_seq_heap_delete_array(c, a0, a1, a2, a3)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0027_2488, a_heap_new, "InSeq_HeapNew"),
    (0x0027_24e8, a_heap_delete, "InSeq_HeapDelete"),
    (0x0027_3530, a_ramp_track_start, "InSeq_RampTrackStart"),
    (0x0027_3aa8, a_channel_start, "InSeq_ChannelStart"),
    (0x0027_4918, a_instance_stop, "InSeq_InstanceStop"),
    (0x0027_45c0, a_instance_setup, "InSeq_InstanceSetup"),
    (0x0027_46f8, a_instance_release, "InSeq_InstanceRelease"),
    (0x0027_2788, a_ctor, "InSeq_ctor"),
    (0x0027_24c8, a_heap_new_array, "InSeq_HeapNewArray"),
    (0x0027_2510, a_heap_delete_array, "InSeq_HeapDeleteArray"),
    (
        0x0027_4388,
        a_channel_get_header_field4,
        "InSeq_ChannelGetHeaderField4",
    ),
    (
        0x0027_4c10,
        a_instance_set_user_data,
        "InSeq_InstanceSetUserData",
    ),
    (0x0027_0ed8, a_end_save, "Replay_EndSave"),
    (0x0027_0ef8, a_reset_on_load, "Replay_ResetOnLoad"),
    (0x0027_0f18, a_empty_load_hook, "Replay_EmptyLoadHook"),
    (0x0027_10a8, a_write_save_block, "Replay_WriteSaveBlock"),
    (
        0x0027_1380,
        a_save_write_snapshot,
        "Replay_SaveWriteSnapshot",
    ),
    (0x0027_1510, a_save_write_cache, "Replay_SaveWriteCache"),
    (0x0027_16f0, a_next_save_block, "Replay_NextSaveBlock"),
    (0x0027_18a8, a_debug_printf_stub, "Replay_DebugPrintfStub"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, maybe_stale, store32};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::{InSeq, ScriptChannelObject};
    use ssx3_game_base::replay::{
        FRAME_LIST_AT, FRAMES, FREE_FRAME_LIST_AT, HIGHLIGHTS, ReplayFrame, ReplayFrameList,
        ReplayHighlight, frame_addr, highlight_addr,
    };

    const SEEDS: u32 = 200;
    const MAGIC: u32 = 0x6d00_c3a7;
    /// The player words the fixtures set (`ScriptPlayerMain`: data, system header, entity
    /// players, play state, entity update in progress).
    const IS_DATA: u32 = 0x4;
    const IS_HEADER: u32 = 0x10;
    const IS_CHANNELS: u32 = 0x18;
    const IS_STATE: u32 = 0x20;
    const IS_UPDATING: u32 = 0x3c;
    /// The entity words the fixtures set (`ScriptPlayerEntity`: owner, system header, entity
    /// comm, keys left).
    const CH_OWNER: u32 = 0x8;
    const CH_HEADER: u32 = 0x1c;
    const CH_PLAYER: u32 = 0x2c;
    const CH_DONE: u32 = 0x30;
    /// Gate, call counter, the answer seed, the listener the `GetListener` fake answers, the
    /// bump pointer of the heap fakes, the end of the ramp key list, the save-out step effect
    /// sizes, and where the wrappers store `v0` (this file's own words).
    const GATE6: u32 = DATA + 0x7f40;
    const COUNTER6: u32 = DATA + 0x7f44;
    const SEED6: u32 = DATA + 0x7f48;
    const LISTENER6: u32 = DATA + 0x7f4c;
    const BUMP6: u32 = DATA + 0x7f50;
    const END6: u32 = DATA + 0x7f54;
    const STEP_W: u32 = DATA + 0x7f58;
    const FLUSH_W: u32 = DATA + 0x7f5c;
    const RES6: u32 = DATA + 0x7f60;

    const THIS: u32 = DATA + 0x60000;
    const CACHE: u32 = DATA + 0x60800;
    const BUF: u32 = DATA + 0x61000;
    const FRAME: u32 = DATA + 0x61400;
    const NEXT: u32 = DATA + 0x61500;
    const OWNER: u32 = DATA + 0x62000;
    const HEAPA: u32 = DATA + 0x62100;
    const HDR: u32 = DATA + 0x62400;
    const KEYS: u32 = DATA + 0x62800;
    const SEQ: u32 = DATA + 0x62a00;
    const FLAGS: u32 = DATA + 0x62c00;
    const LISTEN: u32 = DATA + 0x63000;
    const VTL: u32 = DATA + 0x63100;
    const PLAYER: u32 = DATA + 0x63200;
    const VTP: u32 = DATA + 0x63300;
    const ARR: u32 = DATA + 0x63410;
    const OUT_A: u32 = DATA + 0x63800;
    const OUT_B: u32 = DATA + 0x63810;
    /// The track objects' shared vtable: a track object (or a table entry) pointing here is
    /// its own vtable at `+4`; the start slot (delta `+8`, function `+0xc`) is `T_START`.
    const VT: u32 = DATA + 0x63500;
    /// The heap fakes' pool: 16 slots of 0x400 bytes whose first four words point at `VT`.
    const POOL: u32 = DATA + 0x70000;
    const POOL_SLOT: u32 = 0x400;

    /// Dummy targets (no code: the `miss` hook answers them).
    const T_START: u32 = 0x0000_4a00;
    const T_LISTENER_STOP: u32 = 0x0000_4900;
    const T_LISTENER_PLAYER: u32 = 0x0000_4940;
    const T_PLAYER_START: u32 = 0x0000_4980;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES6, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    /// Half of the seeds: the replay at `at` (header, lists, highlights and the 16 frames) is
    /// live typed objects (their blocks stale). After every raw fixture write.
    fn maybe_adopt_replay(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 0 {
            adopt_replay_stale(c, at);
        }
    }

    fn adopt_replay_stale(c: &mut Cpu, at: u32) {
        adopt_stale::<Replay>(c, at);
        adopt_stale::<ReplayFrameList>(c, at + FRAME_LIST_AT);
        adopt_stale::<ReplayFrameList>(c, at + FREE_FRAME_LIST_AT);
        for i in 0..HIGHLIGHTS {
            adopt_stale::<ReplayHighlight>(c, highlight_addr(at, i));
        }
        for k in 0..FRAMES {
            adopt_stale::<ReplayFrame>(c, frame_addr(at, k));
        }
    }

    /// Half of the seeds: the frame at `at` is a live typed object (its block stale).
    fn maybe_adopt_frame(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 0 {
            adopt_stale::<ReplayFrame>(c, at);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn zero_or_word(r: &mut Rng) -> u32 {
        let w = r.next_u32() | 1;
        pick(r, &[0, w])
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            put32(c, at + 4 * w, r.next_u32());
        }
    }

    // --- Fakes. ----------------------------------------------------------------------------------

    /// A hash from the call index, the target and the fixture's seed only (the old and typed
    /// bodies leave different stale registers).
    fn rnd6(c: &mut Cpu, addr: u32) -> u64 {
        let n = c.bus.read32(COUNTER6);
        c.bus.write32(COUNTER6, n + 1);
        fakes::mix(((n as u64) << 32) ^ addr as u64 ^ c.bus.read32(SEED6) as u64)
    }

    fn fake_answer6(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER6);
        let h = rnd6(c, addr);
        let this = c.g[A0][0] as u32;
        let mut v0 = DATA + 0x10000 + (h as u32 & 0x3fff0);
        match addr {
            IN_SEQ_HEAP_ALLOC | IN_SEQ_HEAP_NEW | IN_SEQ_HEAP_NEW_ARRAY => {
                let p = c.bus.read32(BUMP6);
                c.bus.write32(BUMP6, p + POOL_SLOT);
                v0 = p;
            }
            IN_SEQ_CURVE_TRACK_CTOR
            | IN_SEQ_RAMP_TRACK_CTOR
            | IN_SEQ_SPAN_TRACK_CTOR
            | IN_SEQ_EVENT_TRACK_CTOR
            | IN_SEQ_CHANNEL_CTOR
            | IN_SEQ_INSTANCE_CTOR => v0 = this,
            IN_SEQ_INSTANCE_GET_LISTENER => v0 = c.bus.read32(LISTENER6),
            IN_SEQ_CHANNEL_SETUP => v0 = h as u32 & 0x1c,
            HUFFMAN_ENCODE => v0 = h as u32 & 0xff0,
            IN_SEQ_RAMP_TRACK_NEXT_KEY => {
                let end = c.bus.read32(END6);
                with_channel_object(c, this, |t| {
                    let next = t.next_key + 8;
                    t.next_key = if next == end { 0 } else { next };
                });
            }
            REPLAY_FLUSH_SAVE_OUTPUT => {
                let w = c.bus.read32(FLUSH_W);
                let used = c.peek_span(this + R_SAVE_USED, 4, |c| c.bus.read32(this + R_SAVE_USED));
                store32(c, this + R_SAVE_USED, used.wrapping_add(w));
            }
            a if REPLAY_SAVE_STEPS.contains(&a) => {
                let w = c.bus.read32(STEP_W);
                if w != 0 {
                    let used =
                        c.peek_span(this + R_SAVE_USED, 4, |c| c.bus.read32(this + R_SAVE_USED));
                    store32(c, this + R_SAVE_USED, used.wrapping_add(w));
                    if n % 3 == 2 {
                        let state = c.peek_span(this + R_SAVE_STATE, 4, |c| {
                            c.bus.read32(this + R_SAVE_STATE)
                        });
                        store32(c, this + R_SAVE_STATE, state.wrapping_add(1));
                    }
                }
            }
            _ => {}
        }
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    /// The `miss` hook of the fixtures: the dummy targets (vtable slots). A zero or a pointer
    /// from the hash; the track start also sets `done` and the flags word like the real one.
    fn miss6(c: &mut Cpu, target: u32) {
        if c.bus.read32(GATE6) != MAGIC {
            return fakes::fake_call(c, target);
        }
        let h = rnd6(c, target);
        if target == T_START {
            let (a2, a3) = (c.g[A2][0] as u32, c.g[A3][0] as u32);
            if h & 0x10 != 0 {
                store32(c, a2 + CH_DONE, 1);
            }
            c.bus.write32(a3, (h >> 20) as u32 & 0x6);
        }
        fakes::fake_call(c, target);
        c.g[V0][0] = if h & 1 == 0 {
            0
        } else {
            sx(DATA + 0x10000 + (h as u32 & 0x3fff0))
        };
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE6) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer6(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm6(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE6, MAGIC);
            }
        };
    }

    gate_fakes! {
        (fk1, PV1, IN_SEQ_HEAP_ALLOC, ssx3_ee::s07::OVERRIDE_00272308, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2, PV2, IN_SEQ_HEAP_NEW, ssx3_ee::s07::OVERRIDE_00272488, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3, PV3, IN_SEQ_HEAP_FREE, ssx3_ee::s07::OVERRIDE_002723A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk4, PV4, IN_SEQ_HEAP_DELETE, ssx3_ee::s07::OVERRIDE_002724E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk5, PV5, IN_SEQ_HEAP_NEW_ARRAY, ssx3_ee::s07::OVERRIDE_002724C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk6, PV6, IN_SEQ_HEAP_DELETE_ARRAY, ssx3_ee::s07::OVERRIDE_00272510, ssx3_game_base::difftest::fakes::deleted_body),
        (fk7, PV7, IN_SEQ_HEAP_INIT, ssx3_ee::s07::OVERRIDE_002722E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk8, PV8, IN_SEQ_INSTANCE_CTOR, ssx3_ee::s07::OVERRIDE_00274518, ssx3_game_base::difftest::fakes::deleted_body),
        (fk9, PV9, IN_SEQ_CURVE_TRACK_CTOR, ssx3_ee::s07::OVERRIDE_002725B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk10, PV10, IN_SEQ_RAMP_TRACK_CTOR, ssx3_ee::s07::OVERRIDE_002734A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk11, PV11, IN_SEQ_SPAN_TRACK_CTOR, ssx3_ee::s07::OVERRIDE_00272D68, ssx3_game_base::difftest::fakes::deleted_body),
        (fk12, PV12, IN_SEQ_EVENT_TRACK_CTOR, ssx3_ee::s07::OVERRIDE_00273180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk13, PV13, IN_SEQ_INSTANCE_GET_LISTENER, ssx3_ee::s07::OVERRIDE_00274D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk14, PV14, IN_SEQ_CHANNEL_STOP, ssx3_ee::s07::OVERRIDE_00273DC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk15, PV15, IN_SEQ_CHANNEL_CTOR, ssx3_ee::s07::OVERRIDE_00273938, ssx3_game_base::difftest::fakes::deleted_body),
        (fk16, PV16, IN_SEQ_CHANNEL_SETUP, ssx3_ee::s07::OVERRIDE_002739B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk17, PV17, IN_SEQ_CHANNEL_RELEASE, ssx3_ee::s07::OVERRIDE_00273A00, ssx3_game_base::difftest::fakes::deleted_body),
        (fk18, PV18, IN_SEQ_CHANNEL_DTOR, ssx3_ee::s07::OVERRIDE_00273970, ssx3_game_base::difftest::fakes::deleted_body),
        (fk19, PV19, IN_SEQ_INSTANCE_STOP, ssx3_ee::s07::OVERRIDE_00274918, ssx3_game_base::difftest::fakes::deleted_body),
        (fk20, PV20, IN_SEQ_RAMP_TRACK_ACTIVATE_KEY, ssx3_ee::s07::OVERRIDE_00273860, ssx3_game_base::difftest::fakes::deleted_body),
        (fk21, PV21, IN_SEQ_RAMP_TRACK_NEXT_KEY, ssx3_ee::s07::OVERRIDE_002738F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk22, PV22, REPLAY_FREE_SAVE_BUFFERS, ssx3_ee::s07::OVERRIDE_00270F78, ssx3_game_base::difftest::fakes::deleted_body),
        (fk23, PV23, REPLAY_RESET_STATE, ssx3_ee::s07::OVERRIDE_0026F228, ssx3_game_base::difftest::fakes::deleted_body),
        (fk24, PV24, REPLAY_FLUSH_SAVE_OUTPUT, ssx3_ee::s07::OVERRIDE_00270FC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk25, PV25, REPLAY_SAVE_EMIT, ssx3_ee::s07::OVERRIDE_00271058, ssx3_game_base::difftest::fakes::deleted_body),
        (fk26, PV26, HUFFMAN_ENCODE, ssx3_ee::s09::OVERRIDE_002CA100, ssx3_game_base::difftest::fakes::deleted_body),
        (fk27, PV27, REPLAY_QUEUE_FRAME, ssx3_ee::s07::OVERRIDE_0026ED90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk28, PV28, REPLAY_SAVE_STEPS[0], ssx3_ee::s07::OVERRIDE_00271228, ssx3_game_base::difftest::fakes::deleted_body),
        (fk29, PV29, REPLAY_SAVE_STEPS[1], ssx3_ee::s07::OVERRIDE_002712C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk30, PV30, REPLAY_SAVE_STEPS[2], ssx3_ee::s07::OVERRIDE_00271348, ssx3_game_base::difftest::fakes::deleted_body),
        (fk31, PV31, REPLAY_SAVE_STEPS[3], ssx3_ee::s07::OVERRIDE_00271380, ssx3_game_base::difftest::fakes::deleted_body),
        (fk32, PV32, REPLAY_SAVE_STEPS[4], ssx3_ee::s07::OVERRIDE_002714E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk33, PV33, REPLAY_SAVE_STEPS[5], ssx3_ee::s07::OVERRIDE_00271510, ssx3_game_base::difftest::fakes::deleted_body),
        (fk34, PV34, REPLAY_SAVE_STEPS[6], ssx3_ee::s07::OVERRIDE_00271620, ssx3_game_base::difftest::fakes::deleted_body),
        (fk35, PV35, REPLAY_SAVE_STEPS[7], ssx3_ee::s07::OVERRIDE_00271688, ssx3_game_base::difftest::fakes::deleted_body),
        (fk36, PV36, REPLAY_SAVE_STEPS[8], ssx3_ee::s07::OVERRIDE_002716F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk37, PV37, REPLAY_SAVE_STEPS[9], ssx3_ee::s07::OVERRIDE_00271708, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// The common machine: the fakes armed, the answer seed, the heap pool (every slot's first
    /// four words point at `VT`), the track vtable, the listener and player objects and the
    /// table `Replay_WriteSaveBlock` dispatches through.
    fn base6(c: &mut Cpu, r: &mut Rng) {
        arm6(c);
        put32(c, SEED6, r.next_u32());
        put32(c, BUMP6, POOL);
        for slot in 0..16 {
            for word in 0..4 {
                put32(c, POOL + POOL_SLOT * slot + 4 * word, VT);
            }
        }
        let delta = pick(r, &[0, 8, 0xffff_fff8]);
        put32(c, VT + 4, VT);
        c.bus.write16(VT + 8, delta as u16);
        put32(c, VT + 0xc, T_START);
        // The listener: vtable slots 0x20 (stop notice) and 0x30 (player factory); the player.
        put32(c, LISTEN, VTL);
        for (slot, target) in [(0x20u32, T_LISTENER_STOP), (0x30, T_LISTENER_PLAYER)] {
            let delta = pick(r, &[0, 8, 0xffff_fff8]);
            c.bus.write16(VTL + slot, delta as u16);
            put32(c, VTL + slot + 4, target);
        }
        put32(c, PLAYER, VTP);
        let delta = pick(r, &[0, 8, 0xffff_fff8]);
        c.bus.write16(VTP + 8, delta as u16);
        put32(c, VTP + 0xc, T_PLAYER_START);
        let listener = pick(r, &[0, LISTEN]);
        put32(c, LISTENER6, listener);
        for (i, target) in [
            0x0027_1134u32,
            0x0027_1144,
            0x0027_1154,
            0x0027_1164,
            0x0027_1174,
            0x0027_1184,
            0x0027_1194,
            0x0027_11a4,
            0x0027_11b4,
            0x0027_11c4,
            0x0027_11d4,
            0x0027_11dc,
        ]
        .into_iter()
        .enumerate()
        {
            put32(c, 0x0048_1820 + 4 * i as u32, target);
        }
        put32(c, GAME_GP + GP_HEAP_HEADER, pick(r, &[0, 8, 0x10]));
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6d00_0000 ^ entry as u64, 0);
                c.hooks.miss = miss6;
                c.pc = entry;
                base6(c, &mut r);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// A header at `HDR`: the instance channel count in byte 1, the header size in the halfword
    /// at +2 (the channel header's records offset / count / id use the same bytes differently,
    /// each fixture writes what it needs).
    fn set_bytes(c: &mut Cpu, at: u32, lo: u32, hi: u32) {
        c.bus.write16(at, ((hi << 8) | lo) as u16);
    }

    // --- Tests. ----------------------------------------------------------------------------------

    /// A zero, small and larger header size; random base and heap.
    #[test]
    fn in_seq_heap_new_boundary() {
        store_v0!(t, a_heap_new);
        run(t, 0x0027_2488, SEEDS, &|c, r, _| {
            let (base, heap) = (r.next_u32(), r.next_u32() & !3);
            args(c, &[base, heap]);
        });
    }

    #[test]
    fn in_seq_heap_delete_boundary() {
        run(a_heap_delete, 0x0027_24e8, SEEDS, &|c, r, _| {
            let header = c.bus.read32(GAME_GP + GP_HEAP_HEADER);
            let p = DATA + 0x65000 + 0x10 * (r.next_u32() & 0xff) + header;
            let heap = r.next_u32();
            put32(c, p - header, heap);
            args(c, &[p]);
        });
    }

    /// The four argument registers all random (a tail call passes them on).
    #[test]
    fn in_seq_heap_new_array_boundary() {
        store_v0!(t, a_heap_new_array);
        run(t, 0x0027_24c8, SEEDS, &|c, r, _| {
            let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    #[test]
    fn in_seq_heap_delete_array_boundary() {
        store_v0!(t, a_heap_delete_array);
        run(t, 0x0027_2510, SEEDS, &|c, r, _| {
            let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    #[test]
    fn in_seq_channel_get_header_field4_boundary() {
        store_v0!(t, a_channel_get_header_field4);
        run(t, 0x0027_4388, 40, &|c, r, _| {
            fill(c, r, THIS, 0x10);
            put32(c, THIS + 0x10, HDR);
            fill(c, r, HDR, 8);
            maybe_stale::<ScriptPlayerEntity>(c, r, THIS);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn in_seq_instance_set_user_data_boundary() {
        store_v0!(t, a_instance_set_user_data);
        run(t, 0x0027_4c10, 40, &|c, r, _| {
            fill(c, r, THIS, 0x10);
            let data = r.next_u32();
            maybe_stale::<ScriptMainNode>(c, r, THIS - NODE_PLAYER);
            args(c, &[THIS, data]);
        });
    }

    #[test]
    fn replay_end_save_boundary() {
        run(a_end_save, 0x0027_0ed8, 40, &|c, r, _| {
            let a = [THIS, r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    #[test]
    fn replay_reset_on_load_boundary() {
        run(a_reset_on_load, 0x0027_0ef8, 40, &|c, r, _| {
            let a = [THIS, r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    #[test]
    fn replay_empty_load_hook_boundary() {
        run(a_empty_load_hook, 0x0027_0f18, 8, &|c, r, _| {
            fill(c, r, THIS, 8);
            args(c, &[THIS, r.next_u32()]);
        });
    }

    /// The state word at its extremes (the increment wraps).
    #[test]
    fn replay_next_save_block_boundary() {
        store_v0!(t, a_next_save_block);
        run(t, 0x0027_16f0, 60, &|c, r, _| {
            fill(c, r, THIS, 0x1a0);
            let state = pick(r, &[0, 3, 0xb, 0xffff_ffff, 0x7fff_ffff]);
            put32(c, THIS + R_SAVE_STATE, state);
            maybe_adopt_replay(c, r, THIS);
            args(c, &[THIS]);
        });
    }

    /// Returns `a0`; the other registers random.
    #[test]
    fn replay_debug_printf_stub_boundary() {
        store_v0!(t, a_debug_printf_stub);
        run(t, 0x0027_18a8, 40, &|c, r, _| {
            let a = [
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
            ];
            args(c, &a);
        });
    }

    /// Branches: a pending setup block; a pending command frame (Huffman, emit); no frame with
    /// the index at/past the limit (the block count), below it with an empty slot and with a
    /// cache in the slot; negative index and limit.
    #[test]
    fn replay_save_write_cache_boundary() {
        run(a_save_write_cache, 0x0027_1510, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x1a0);
            put32(c, THIS + R_SAVE_TMP, BUF);
            let setup = zero_or_word(r);
            put32(c, THIS + R_CACHE_SETUP, setup);
            let block = zero_or_word(r);
            put32(c, THIS + R_CACHE_BLOCK, block);
            let index = pick(r, &[0, 1, 2, 3, 5, 0xffff_ffff]);
            let limit = pick(r, &[0, 2, 4, 0xffff_fffe]);
            put32(c, THIS + R_SAVE_INDEX, index);
            put32(c, THIS + R_SAVE_LIMIT, limit);
            for i in 0..8u32 {
                let cache = pick(r, &[0, CACHE]);
                put32(c, THIS + R_CACHES - 4 + 4 * i, cache);
            }
            fill(c, r, CACHE, 8);
            // A slot past the two input caches is never reached by the game and stays a raw
            // word read: adopt only when no such slot is read (index >= limit, or 0 / 1).
            if (index as i32) >= (limit as i32) || index < 2 {
                maybe_adopt_replay(c, r, THIS);
            }
            args(c, &[THIS]);
        });
    }

    /// Branches: a pending block (Huffman, emit); no pending block and no frame (the state
    /// advances); a frame with no next frame; with a next frame that is not the save frame
    /// (`+0x3d0`); with a next frame that is it (skipped).
    #[test]
    fn replay_save_write_snapshot_boundary() {
        run(a_save_write_snapshot, 0x0027_1380, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x1a0);
            put32(c, THIS + R_SAVE_TMP, BUF);
            let block = zero_or_word(r);
            put32(c, THIS + R_SNAP_BLOCK, block);
            let frame = pick(r, &[0, FRAME, FRAME]);
            put32(c, THIS + R_SAVE_FRAME, frame);
            fill(c, r, FRAME, 0x10);
            let next = pick(r, &[0, NEXT, NEXT]);
            put32(c, FRAME + 0x14, next);
            fill(c, r, NEXT, 0x10);
            let end = pick(r, &[0, NEXT, 0x1234_5678]);
            put32(c, THIS + R_SAVE_FRAME_END, end);
            maybe_adopt_replay(c, r, THIS);
            maybe_adopt_frame(c, r, FRAME);
            maybe_adopt_frame(c, r, NEXT);
            args(c, &[THIS]);
        });
    }

    /// Every state 0 to 9 (the step, with growing sizes and the state advancing every third
    /// call), 10 (advance), 11 at the start (nothing written) and 12 and above (flush alone
    /// fills the block); a flush that fills the block at once; and the outputs.
    #[test]
    fn replay_write_save_block_boundary() {
        store_v0!(t, a_write_save_block);
        run(t, 0x0027_10a8, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x1a0);
            let state = pick(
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
                    0,
                    3,
                    5,
                    10,
                    0xb,
                    0xc,
                    0xd,
                    0xffff_ffff,
                    0x8000_0000,
                ],
            );
            put32(c, THIS + R_SAVE_STATE, state);
            let (step, flush) = if state > 0xb {
                (0, 0x5000)
            } else {
                (
                    pick(r, &[0x600, 0x1000, 0x2000, 0x3f00, 0x5000]),
                    pick(r, &[0, 0, 0x100, 0x5000]),
                )
            };
            put32(c, STEP_W, step);
            put32(c, FLUSH_W, flush);
            maybe_adopt_replay(c, r, THIS);
            args(c, &[THIS, OUT_A, OUT_B]);
        });
    }

    /// No keys (nothing); keys with the first key flagged (no activation); unflagged keys
    /// activated until a flagged key or the end; the record count zero and large.
    #[test]
    fn in_seq_ramp_track_start_boundary() {
        store_v0!(t, a_ramp_track_start);
        run(t, 0x0027_3530, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x10);
            let count = pick(r, &[0, 1, 2, 3, 4]);
            c.bus.write16(KEYS, count as u16);
            let records = pick(r, &[0, 1, 5, 100]);
            c.bus.write16(KEYS + 2, records as u16);
            for i in 0..4u32 {
                let flag = if i == 0 {
                    pick(r, &[0, 0, 1])
                } else {
                    pick(r, &[0, 0, 3])
                };
                c.bus.write16(KEYS + 4 + 8 * i + 4, flag as u16);
            }
            put32(c, END6, KEYS + 4 + 8 * count);
            put32(c, SEQ + 8, HEAPA);
            put32(c, HEAPA + 8, r.next_u32());
            let flags = r.next_u32();
            put32(c, FLAGS, flags);
            maybe_stale::<ScriptChannelObject>(c, r, THIS);
            maybe_stale::<ScriptPlayerEntity>(c, r, SEQ);
            maybe_stale::<ScriptMainNode>(c, r, HEAPA - NODE_PLAYER);
            args(c, &[THIS, KEYS, SEQ, FLAGS]);
        });
    }

    /// Zero to four track records of kinds 0 to 3 and others (the object constructed or not),
    /// the started object answering zero or not (and setting done and flags), a listener or
    /// none (the player from the factory or the one already there), the player started or not.
    #[test]
    fn in_seq_channel_start_boundary() {
        store_v0!(t, a_channel_start);
        run(t, 0x0027_3aa8, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x10);
            put32(c, THIS + CH_HEADER, HDR);
            put32(c, THIS + CH_OWNER, OWNER);
            put32(c, OWNER + 8, HEAPA);
            put32(c, HEAPA + 8, r.next_u32());
            let player = pick(r, &[0, PLAYER]);
            put32(c, THIS + CH_PLAYER, player);
            let count = pick(r, &[0, 1, 2, 3, 4]);
            let id = r.next_u32() & 0xff;
            c.bus.write16(HDR, 0x10);
            set_bytes(c, HDR + 2, count, id);
            let mut at = HDR + 0x10;
            for _ in 0..4 {
                let kind = pick(r, &[0, 1, 2, 3, 4, 9]);
                let size = pick(r, &[0, 4, 8]);
                c.bus.write16(at, kind as u16);
                c.bus.write16(at + 2, size as u16);
                at += 4 + size;
            }
            maybe_stale::<ScriptPlayerEntity>(c, r, THIS);
            maybe_stale::<ScriptMainNode>(c, r, OWNER - NODE_PLAYER);
            args(c, &[THIS]);
        });
    }

    /// Idle (nothing); updating (the deferred stop); stopping zero to three channels, with a
    /// listener (the notice) and without.
    #[test]
    fn in_seq_instance_stop_boundary() {
        run(a_instance_stop, 0x0027_4918, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            let state = pick(r, &[0, 1, 2]);
            put32(c, THIS + IS_STATE, state);
            let updating = pick(r, &[0, 0, 1]);
            put32(c, THIS + IS_UPDATING, updating);
            put32(c, THIS + IS_HEADER, HDR);
            let count = pick(r, &[0, 1, 2, 3]);
            set_bytes(c, HDR, 0, count);
            put32(c, THIS + IS_CHANNELS, ARR);
            maybe_stale::<ScriptMainNode>(c, r, THIS - NODE_PLAYER);
            args(c, &[THIS]);
        });
    }

    /// No channels, one to three; a header below and at 13 bytes; the return value.
    #[test]
    fn in_seq_instance_setup_boundary() {
        store_v0!(t, a_instance_setup);
        run(t, 0x0027_45c0, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            let count = pick(r, &[0, 1, 2, 3]);
            set_bytes(c, HDR, 0, count);
            let size = pick(r, &[8, 0xc, 0xd, 0x10, 0x14]);
            c.bus.write16(HDR + 2, size as u16);
            let word = r.next_u32();
            put32(c, HDR + 8, word);
            put32(c, OWNER + 8, HEAPA);
            let id = r.next_u32();
            maybe_stale::<ScriptMainNode>(c, r, THIS - NODE_PLAYER);
            args(c, &[THIS, HDR, OWNER, id]);
        });
    }

    /// Idle (nothing); live with no channels or array; live with one to three channels and the
    /// array (released, destroyed backwards, deleted); an empty array.
    #[test]
    fn in_seq_instance_release_boundary() {
        run(a_instance_release, 0x0027_46f8, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            let data = zero_or_word(r);
            put32(c, THIS + IS_DATA, data);
            put32(c, THIS + IS_HEADER, HDR);
            let count = pick(r, &[0, 1, 2, 3]);
            set_bytes(c, HDR, 0, count);
            let array = pick(r, &[0, ARR]);
            put32(c, THIS + IS_CHANNELS, array);
            let items = pick(r, &[0, 1, 2, 3]);
            put32(c, ARR - 0x10, items);
            maybe_stale::<ScriptMainNode>(c, r, THIS - NODE_PLAYER);
            args(c, &[THIS]);
        });
    }

    /// Item counts 0, 1, 2 and 5; the heap data and size words and the tag random.
    #[test]
    fn in_seq_ctor_boundary() {
        store_v0!(t, a_ctor);
        run(t, 0x0027_2788, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            let count = pick(r, &[0, 1, 2, 5]);
            let a = [THIS, r.next_u32(), r.next_u32(), count, r.next_u32()];
            maybe_stale::<InSeq>(c, r, THIS);
            args(c, &a);
        });
    }
}
