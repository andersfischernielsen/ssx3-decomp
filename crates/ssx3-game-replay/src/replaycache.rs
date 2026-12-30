//! `src/replay/replaycache.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-replaycache-1`): the replay's snapshot list and instant-replay bookkeeping,
//! the highlight triggers the riders call, and a few small instrument-sequence helpers that the
//! unit shares an object file with.
//!
//! The replay's own words, its snapshot frames, the two frame lists and the highlight slots are
//! typed (`ssx3_game_base::replay`: `Replay`, `ReplayFrame`, `ReplayFrameList`,
//! `ReplayHighlight`, each keyed at its address, so a pointer the game passes is the key). A
//! snapshot node is a `ReplayFrame`: its next pointer, frame type, rankings and start tick are
//! fields. The world comes from `SSXApp->Game->World`: the rider count at `+0x7c`, the rider
//! pointers from `+0x40`. The rider stats the callers pass (`data`) stay raw.
//!
//! The in-game sequence player's objects are typed too (`ssx3_game_base::inseq_state`, issue
//! #407): the `InSeq` and its heap header, the pool nodes and their players ("instances"), the
//! entities ("channels" here), the four channel kinds ("tracks": curve = spline, span = block,
//! event, ramp = object) and their entry records. The track constructors adopt their channel,
//! the span and event starts their entries; `InSeq_HeapAlloc` forgets the objects of the block it
//! hands out, `InSeq_HeapFree` writes back and drops those of the block it takes back. Raw: the
//! free-block headers, a channel's vptr, the channel-pointer tables, the listeners (guest objects)
//! and the script data the pointers lead to (headers, keys, curve segments).
//!
//! Every callee (and every function of this file that another function here calls) is a `gcall`
//! by address, so the call logs match the old bodies'.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames, the
//! stale argument registers the old bodies pass on to callees that take fewer arguments, the
//! jump-out of `Replay_IsPaused` for a table entry that is none of the four real targets (the
//! table in the image holds only those), and the register leftovers.

/// `EA_MemAllocNamed(size, tag, 0, 0)` (`operator new`), as `Player_AllocReplayCache` calls it.
#[cfg(test)]
const OPERATOR_NEW_TAGGED: u32 = 0x0031_7d70;
/// `InSeq_HeapAlloc(heap, size)`.
#[cfg(test)]
const IN_SEQ_HEAP_ALLOC: u32 = 0x0027_2308;
/// `Replay_HighlightSlotClear(slot, index)`.
#[cfg(test)]
const HIGHLIGHT_SLOT_CLEAR: u32 = 0x0026_e800;
#[cfg(test)]
const IN_SEQ_CHANNEL_GET_LENGTH: u32 = 0x0027_4348;
/// `Replay_HighlightSlotDetach(slot)`.
#[cfg(test)]
const HIGHLIGHT_SLOT_DETACH: u32 = 0x0026_e7f8;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_game_base::inseq_state::{
    BLOCK_VTABLE, BlockEntry, CHANNEL_VPTR, EVENT_VTABLE, EventEntry, FREE_BLOCK_HEADER,
    IN_SEQ_HEAP, NODE_PLAYER, OBJECT_VTABLE, ObjectEntry, PLAY_ENDING, PLAY_EXECUTING,
    PLAY_PENDING, PLAY_PLAYING, SPLINE_VTABLE, ScriptChannelBlock, ScriptChannelEvent,
    ScriptChannelObject, ScriptMainNode, ScriptPlayerEntity, adopt_channel_block,
    adopt_channel_event, adopt_channel_object, adopt_channel_spline, read_block_entry,
    read_channel_block, read_channel_event, read_channel_object, read_channel_spline, read_in_seq,
    read_object_entry, read_script_heap, read_script_main_node, read_script_player,
    read_script_player_entity, with_block_entry, with_channel_block, with_channel_event,
    with_channel_object, with_channel_spline, with_event_entry, with_in_seq, with_object_entry,
    with_script_heap, with_script_main_node, with_script_player, with_script_player_entity,
};
use ssx3_game_base::race::metrix::RiderStats;
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::replay::{
    FRAME_LIST_AT, FREE_FRAME_LIST_AT, HIGHLIGHT_STRIDE, HIGHLIGHTS_AT, read_frame,
    read_frame_list, read_highlight, read_replay, with_frame, with_highlight, with_replay,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `ReplayCache_ctor(memory)`.
#[cfg(test)]
const REPLAY_CACHE_CTOR: u32 = 0x0026_d0a0;
/// `ReplayCache_dtor(cache, mode)`.
#[cfg(test)]
const REPLAY_CACHE_DTOR: u32 = 0x0026_d0e8;
/// `Replay_RecycleOldestSnapshot(replay)`.
#[cfg(test)]
const REPLAY_RECYCLE_OLDEST_SNAPSHOT: u32 = 0x0027_01a0;
/// `SnapshotList_PopFront(list)`.
#[cfg(test)]
const SNAPSHOT_LIST_POP_FRONT: u32 = 0x0026_e670;
/// `Replay_FindSnapshot(replay, frame_limit)`.
const REPLAY_FIND_SNAPSHOT: u32 = 0x0026_e448;

/// The frame limit `Replay_SeekToEnd` looks the oldest snapshot up with.
const FRAME_LIMIT: u32 = 100_000_000;
/// `RunList_Seek(run_list, position)`.
#[cfg(test)]
const RUN_LIST_SEEK: u32 = 0x0026_d4d8;
/// `Replay_FreeSnapshot(replay, node)`.
#[cfg(test)]
const REPLAY_FREE_SNAPSHOT: u32 = 0x0027_0238;
/// `Replay_RequestInstantReplay(replay)`.
#[cfg(test)]
const REPLAY_REQUEST_INSTANT_REPLAY: u32 = 0x0027_0658;
/// `Replay_EndPlayback(replay)`.
const REPLAY_END_PLAYBACK: u32 = 0x0026_f980;
/// The rider-side call `Replay_EndInstantReplay` makes on the first rider's `+0x790` object.
const APP_SOMETHING: u32 = 0x0011_73b8;
/// `Replay_SetState(replay, state)`.
#[cfg(test)]
const REPLAY_SET_STATE: u32 = 0x0026_f4a0;
/// `Replay_FindRiderIndex(rider_id)`.
#[cfg(test)]
const REPLAY_FIND_RIDER_INDEX: u32 = 0x0027_0730;
/// `Replay_BeginHighlight(replay, slot, data)`.
#[cfg(test)]
const REPLAY_BEGIN_HIGHLIGHT: u32 = 0x0027_0b88;
/// `Replay_EmptyRiderHook(replay, data)`.
#[cfg(test)]
const REPLAY_EMPTY_RIDER_HOOK: u32 = 0x0027_05a8;
/// `Replay_EndHighlight(replay, slot, data, flag)`.
#[cfg(test)]
const REPLAY_END_HIGHLIGHT: u32 = 0x0027_0ce8;
/// `Replay_CheckInstantReplay(replay, data, alt)`.
#[cfg(test)]
const REPLAY_CHECK_INSTANT_REPLAY: u32 = 0x0027_05b0;

// --- Guest data. --------------------------------------------------------------------------------

/// `SSXApp` pointer (`gp - 0x848`), its `Game` at `+0x84` and the game's world at `+0xc` of that.
const SSX_APP: u32 = 0x004a_28a8;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_WORLD: u32 = 0xc;
/// The world: the rider count and the rider pointers.
#[cfg(test)]
const WORLD_RIDER_COUNT: u32 = 0x7c;
#[cfg(test)]
const WORLD_RIDERS: u32 = 0x40;
/// A rider's object is the ground motion's `_vb$6cRider` word at `+0x18` (a typed `VbPtr`, read
/// with `vbase`); the object's replay-id part (the `cBeing` vtable pointer first, a guest word)
/// is at `+0x6c0` and its replay part at `+0x790`.
const RIDER_OBJECT: u32 = 0x18;
const OBJECT_ID_PART: u32 = 0x6c0;
/// The vtable slot of the id getter (`{ i16 delta; i16; u32 fn }` at `+0x38`).
const ID_GETTER_SLOT: u32 = 0x38;
/// The allocation tag and the size of a replay cache.
const REPLAY_CACHE_TAG: u32 = 0x0048_17b0;
const REPLAY_CACHE_SIZE: u32 = 0x10;
/// Instant replays only count after this many ms of recording.
const INSTANT_REPLAY_MIN: i32 = 1000;

// A `Replay`.
#[cfg(test)]
const R_STATE: u32 = 0x0;
#[cfg(test)]
const R_BIT_COUNT: u32 = 0x10;
#[cfg(test)]
const R_LIVE_LIST: u32 = 0x3b0;
#[cfg(test)]
const R_LIVE_TAIL: u32 = 0x3b4;
#[cfg(test)]
const R_FREE_COUNT: u32 = 0x3c4;
#[cfg(test)]
const R_RECORD_TICK: u32 = 0x3cc;
#[cfg(test)]
const R_INSTANT_PENDING: u32 = 0x3d4;
#[cfg(test)]
const R_START_ALT: u32 = 0x474;
#[cfg(test)]
const R_START: u32 = 0x47c;
#[cfg(test)]
const R_PLAYBACK_TICK: u32 = 0x484;
#[cfg(test)]
const R_CACHES: u32 = 0x48c;
#[cfg(test)]
const R_CHECKPOINT_MASKS: u32 = 0x5fc;
#[cfg(test)]
const R_NEXT_FRAME: u32 = 0x604;
#[cfg(test)]
const R_END_REPLAY: u32 = 0x60c;
#[cfg(test)]
const R_REPLAY_ERROR: u32 = 0x610;
#[cfg(test)]
const R_AUTO_REPLAY: u32 = 0x61c;
#[cfg(test)]
const R_INSTANT_REPLAY: u32 = 0x620;
/// `Replay` state 9: the menu is open.
const STATE_MENU: u32 = 9;
// A snapshot node.
#[cfg(test)]
const N_NEXT: u32 = 0x14;
#[cfg(test)]
const N_KEEP_HALF: u32 = 0x1c;
#[cfg(test)]
const N_KEEP_A: u32 = 0x1e;
#[cfg(test)]
const N_KEEP_B: u32 = 0x1f;
/// A free block's next pointer (`{ size, next }`, raw allocator metadata).
const HEAP_BLOCK_NEXT: u32 = 0x4;
// An entity (`cScriptPlayerEntity`): the variation header and the channel-pointer table.
#[cfg(test)]
const CH_TRACK: u32 = 0x1c;
#[cfg(test)]
const CH_TRACK_TABLE: u32 = 0x24;

// --- Helpers. -----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `SSXApp->Game->World`.
fn world_ptr(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    c.read_object::<GameModule, _>(game, |g| g.ai)
}

/// The `index`th entry of the AI's rider list (`players` then `computers`, one run of words from
/// `+0x40`), or none past the end of the two arrays.
fn ai_rider_slot(c: &mut Cpu, world: u32, index: u32) -> Option<u32> {
    c.read_object::<Ai, _>(world, |a| {
        let i = index as usize;
        if i < a.players.len() {
            Some(a.players[i])
        } else {
            a.computers.get(i - a.players.len()).copied()
        }
    })
}

// --- Functions. ---------------------------------------------------------------------------------

/// `WorldStateStream* WorldStateStream_Reset(this)` (0x26d628): the counters and links of a
/// stream back to empty. The compiled body leaves `-1` in `v0`; returned as is.
pub fn world_state_stream_reset(c: &mut Cpu, this: u32) -> u32 {
    with_frame(c, this, |f| {
        f.frame_start_tick = 0;
        f.frame_end_tick = -1;
        // The four bytes at +0x1c: a zeroed descriptor (moved with swl/swr by the compiled body).
        f.set_frame_type_word(0);
        f.highlight_end_tick[1] = -1;
        f.size = 0;
        f.ranking = [-1, -1];
        f.highlight_end_tick[0] = -1;
        f.write_data = 0;
        f.read_data = 0;
    });
    u32::MAX
}

/// `void Replay_EmptyRiderHook(Replay*, data)` (0x2705a8): an empty hook.
pub fn replay_empty_rider_hook() {}

/// `cScriptHeap* InSeq_HeapInit(heap, data, size)` (0x2722e0): the heap's buffer and first free
/// block at `data`, its size; the block's header (raw allocator metadata) gets no next block and
/// the free size `size - 8`, stored through the first free block as it is read back (a buffer
/// over the heap itself behaves as the compiled code did). Returns `heap`.
pub fn in_seq_heap_init(c: &mut Cpu, heap: u32, data: u32, size: u32) -> u32 {
    with_script_heap(c, heap, |h| {
        h.top_free_block = data;
        h.heap = data;
        h.heap_size = size as i32;
    });
    wr32(c, data.wrapping_add(HEAP_BLOCK_NEXT), 0);
    let first = read_script_heap(c, heap, |h| h.top_free_block);
    wr32(c, first, size.wrapping_sub(8));
    heap
}

/// `cScriptPlayerChannel* InSeq_ChannelGetTrack(entity, index)` (0x2742c8): entry `index` of the
/// entity's channel-pointer table (`mpChannelPlayers`, raw words).
pub fn in_seq_channel_get_track(c: &mut Cpu, channel: u32, index: u32) -> u32 {
    let table = read_script_player_entity(c, channel, |e| e.channel_players);
    rd32(c, table.wrapping_add(index << 2))
}

/// `int InSeq_ChannelGetLength(entity)` (0x274348): the frame count at `+0x4` of the entity's
/// variation header (script data).
pub fn in_seq_channel_get_length(c: &mut Cpu, channel: u32) -> u32 {
    let header = read_script_player_entity(c, channel, |e| e.system_header);
    rd32(c, header.wrapping_add(4))
}

/// `int InSeq_ChannelGetId(entity)` (0x2743c8): the id byte at `+0x3` of the entity's variation
/// header.
pub fn in_seq_channel_get_id(c: &mut Cpu, channel: u32) -> u32 {
    let header = read_script_player_entity(c, channel, |e| e.system_header);
    c.lbu(header.wrapping_add(3)) as u32
}

/// `ReplayCache* Player_AllocReplayCache(player)` (0x270070): build a replay cache in the first
/// empty one of the two slots at `+0x48c`; 0 when both are taken.
pub fn player_alloc_replay_cache(c: &mut Cpu, player: u32) -> R<u32> {
    let slots = read_replay(c, player, |r| r.input_cache);
    for (i, slot) in slots.into_iter().enumerate() {
        if slot == 0 {
            let memory = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                REPLAY_CACHE_SIZE,
                REPLAY_CACHE_TAG,
                0,
                0,
            )?;
            let cache = crate::playbackman::call_cache_ctor(c, memory)?;
            with_replay(c, player, |r| r.input_cache[i] = cache);
            return Ok(cache);
        }
    }
    Ok(0)
}

/// `void Player_FreeReplayCache(player, cache)` (0x2700d8): find `cache` in the two slots,
/// destroy it (`ReplayCache_dtor(cache, 3)`) and clear the slot.
pub fn player_free_replay_cache(c: &mut Cpu, player: u32, cache: u32) -> R<()> {
    if cache == 0 {
        return Ok(());
    }
    let slots = read_replay(c, player, |r| r.input_cache);
    for (i, found) in slots.into_iter().enumerate() {
        if found == cache {
            if found != 0 {
                crate::playbackman::call_cache_dtor(c, found, 3)?;
            }
            with_replay(c, player, |r| r.input_cache[i] = 0);
            return Ok(());
        }
    }
    Ok(())
}

/// `Snapshot* Replay_AllocSnapshot(replay)` (0x270130): take a snapshot from the free list
/// (recycling the oldest one when the list is empty) and reset it: the descriptor cleared, the
/// frame links and the index `-1`, the use count cleared. Returns the node.
pub fn replay_alloc_snapshot(c: &mut Cpu, replay: u32) -> R<u32> {
    let free_list = replay.wrapping_add(FREE_FRAME_LIST_AT);
    if read_frame_list(c, free_list, |l| l.num_frames) <= 0 {
        crate::replaycache_8::call_recycle_oldest_snapshot(c, replay)?;
    }
    let node = crate::replay::call_snapshot_list_pop_front(c, free_list)?;
    with_frame(c, node, |f| {
        f.set_frame_type_word(0);
        f.frame_end_tick = -1;
        f.ranking = [-1, -1];
        f.frame_start_tick = 0;
    });
    Ok(node)
}

/// `bool Replay_IsPaused(replay)` (0x270280): the state word picks the answer through the table
/// at 0x4817c0 of the image: states 1 and 7 compare the two counters (the playback position at
/// `+0x484` against the record tick at `+0x3cc`: paused unless `+0x604` is set and the playback
/// has not caught up), state 4 is "caught up", states 3, 5, 6, 8 and 9 are paused, every other
/// state (and any state >= 0x10) is not.
pub fn replay_is_paused(c: &mut Cpu, replay: u32) -> bool {
    read_replay(c, replay, |r| match r.state {
        1 | 7 => r.next_frame == 0 || r.playback_tick >= r.end_record_tick,
        4 => r.playback_tick >= r.end_record_tick,
        3 | 5 | 6 | 8 | 9 => true,
        _ => false,
    })
}

/// `void Replay_SeekToEnd(replay)` (0x270378): find the oldest snapshot (frame limit
/// 100000000), record it and its position, then seek the two replay caches to that position.
pub fn replay_seek_to_end(c: &mut Cpu, replay: u32) -> R<()> {
    with_replay(c, replay, |r| r.next_frame = 0);
    let node = gcall(c, REPLAY_FIND_SNAPSHOT, [replay, FRAME_LIMIT])?;
    let position = read_frame(c, node, |f| f.frame_start_tick);
    with_replay(c, replay, |r| {
        r.playback_frame = node;
        r.playback_tick = position;
    });
    for i in 0..2 {
        let (cache, position) = read_replay(c, replay, |r| (r.input_cache[i], r.playback_tick));
        if cache != 0 {
            crate::playbackman::call_run_list_seek(c, cache, position as u32)?;
        }
    }
    Ok(())
}

/// `void Replay_PruneSnapshots(replay)` (0x270538): free every live snapshot nothing keeps (the
/// halfword at `+0x1c` and the bytes at `+0x1f` and `+0x1e` all zero). The next pointer is read
/// before the free unlinks the node.
pub fn replay_prune_snapshots(c: &mut Cpu, replay: u32) -> R<()> {
    let mut node = read_frame_list(c, replay.wrapping_add(FRAME_LIST_AT), |l| l.tail);
    while node != 0 {
        let (next, kept) = read_frame(c, node, |f| {
            (
                f.next,
                f.frame_type != 0 || f.chapter != 0 || f.highlights != 0,
            )
        });
        if !kept {
            crate::snapshot_control::call_free_snapshot(c, replay, node)?;
        }
        node = next;
    }
    Ok(())
}

/// `void Replay_CheckInstantReplay(replay, data, alt)` (0x2705b0): when a request is pending and
/// the world has exactly one rider, request the instant replay once the recorded span (the
/// rider's `+0xa4` against `+0x47c`, or with `alt` its `+0x9c` against `+0x474`) reaches 1000,
/// otherwise clear the request.
pub fn replay_check_instant_replay(c: &mut Cpu, replay: u32, data: u32, alt: u32) -> R<()> {
    if read_replay(c, replay, |r| r.instant_replay_frame) == 0 {
        return Ok(());
    }
    let world = world_ptr(c);
    if c.read_object::<Ai, _>(world, |a| a.players_allocated) != 1 {
        return Ok(());
    }
    // The rider's stats are the caller's; the recorded start is the replay's.
    let (now, start) = if alt == 0 {
        (
            rd32(c, data.wrapping_add(0xa4)),
            read_replay(c, replay, |r| {
                r.instant_replay_stats.total_points_lost_to_wipeouts as u32
            }),
        )
    } else {
        (
            rd32(c, data.wrapping_add(0x9c)),
            read_replay(c, replay, |r| r.instant_replay_stats.total_points as u32),
        )
    };
    if (now.wrapping_sub(start) as i32) < INSTANT_REPLAY_MIN {
        with_replay(c, replay, |r| r.instant_replay_frame = 0);
    } else {
        call_request_instant_replay(c, replay)?;
    }
    Ok(())
}

/// `void Replay_RequestInstantReplay(replay)` (0x270658): request an instant replay unless one is
/// running. The compiled body leaves `1` in `v0`.
pub fn replay_request_instant_replay(c: &mut Cpu, replay: u32) -> u32 {
    with_replay(c, replay, |r| {
        if r.instant_replay == 0 {
            r.start_instant_replay = 1;
        }
    });
    1
}

/// `void Replay_EndInstantReplay(replay)` (0x270670): when an instant replay is running, end the
/// playback and clear the HUD messages of the first rider's object.
pub fn replay_end_instant_replay(c: &mut Cpu, replay: u32) -> R<()> {
    if read_replay(c, replay, |r| r.instant_replay) != 0 {
        gcall(c, REPLAY_END_PLAYBACK, [replay])?;
        let world = world_ptr(c);
        let rider = c.read_object::<Ai, _>(world, |a| a.players[0]);
        let object = vbase(c, rider.wrapping_add(RIDER_OBJECT));
        let metrix = read_rider(c, object, |r| r.metrix);
        gcall(c, APP_SOMETHING, [metrix])?;
    }
    Ok(())
}

/// `void Replay_OpenMenu(replay)` (0x2706b8): open the replay menu (state 9) unless an auto
/// replay is running or it is open already.
pub fn replay_open_menu(c: &mut Cpu, replay: u32) -> R<()> {
    let (auto_replay, state) = read_replay(c, replay, |r| (r.auto_replay, r.state));
    if auto_replay != 0 || state == STATE_MENU {
        return Ok(());
    }
    crate::replay_stream::call_set_state(c, replay, STATE_MENU)?;
    Ok(())
}

/// `int Replay_FindRiderIndex(id)` (0x270730): the index of the rider whose replay id (virtual
/// getter at slot `0x38` of the id part at `+0x6c0` of the rider's object) is `id`, or -1. The
/// world and the rider count are read again after every call, as the compiled loop did.
pub fn replay_find_rider_index(c: &mut Cpu, id: u32) -> R<u32> {
    let mut index: u32 = 0;
    loop {
        let world = world_ptr(c);
        let count = c.read_object::<Ai, _>(world, |a| a.players_allocated);
        if (index as i32) >= count {
            return Ok(u32::MAX);
        }
        let Some(rider) = ai_rider_slot(c, world, index) else {
            (c.hooks.fatal)(
                c,
                0x0027_0730,
                "Replay_FindRiderIndex: the rider index is past the AI's rider lists",
            );
            return Ok(u32::MAX);
        };
        let object = vbase(c, rider.wrapping_add(RIDER_OBJECT));
        let id_part = object.wrapping_add(OBJECT_ID_PART);
        let vtable = rd32(c, id_part);
        let delta = c.lh(vtable.wrapping_add(ID_GETTER_SLOT)) as u32;
        let getter = rd32(c, vtable.wrapping_add(ID_GETTER_SLOT + 4));
        let got = gcall(c, getter, [id_part.wrapping_add(delta)])?;
        if got == id {
            return Ok(index);
        }
        index = index.wrapping_add(1);
    }
}

/// Whether the replay lets a rider event through: none of the busy flags (`+0x61c`, `+0x620` and,
/// when `errors` is set, `+0x610` and `+0x60c`) nor the state word is set.
fn replay_idle(c: &mut Cpu, replay: u32, errors: bool) -> bool {
    read_replay(c, replay, |r| {
        r.auto_replay == 0
            && r.instant_replay == 0
            && (!errors || (r.replay_error == 0 && r.end_replay == 0))
            && r.state == 0
    })
}

/// `void Replay_OnRiderLaunch(replay, rider_id, data)` (0x2707e0): unless the replay is busy,
/// find the rider's index and begin a highlight for it (then the empty rider hook).
pub fn replay_on_rider_launch(c: &mut Cpu, replay: u32, rider_id: u32, data: u32) -> R<()> {
    if !replay_idle(c, replay, true) {
        return Ok(());
    }
    let index = call_find_rider_index(c, rider_id)?;
    if (index as i32) >= 0 {
        call_a5_begin_highlight(c, replay, index, data)?;
        call_empty_rider_hook(c)?;
    }
    Ok(())
}

/// `void Replay_OnRiderLand(replay, rider_id, data)` (0x270870): when the replay is idle, find
/// the rider's index and close its highlight, then check for an instant replay.
pub fn replay_on_rider_land(c: &mut Cpu, replay: u32, rider_id: u32, data: u32) -> R<()> {
    if !replay_idle(c, replay, false) {
        return Ok(());
    }
    let index = call_find_rider_index(c, rider_id)?;
    if (index as i32) >= 0 {
        call_end_highlight(c, replay, index, data, 1)?;
        call_check_instant_replay(c, replay, data, 1)?;
    }
    Ok(())
}

/// `void Replay_OnRiderCheckpoint(replay, rider_id, bit)` (0x270ab0): when the replay is idle
/// and the rider known, set checkpoint `bit` in the rider's mask (`+0x5fc + index * 4`) and the
/// rider's bit in the byte at `+0x1f` of the snapshot at `+0x3b4`, unless the bit is out of range
/// (`bit < 0` or `bit >= +0x10`) or already set.
pub fn replay_on_rider_checkpoint(c: &mut Cpu, replay: u32, rider_id: u32, bit: u32) -> R<()> {
    if !replay_idle(c, replay, true) {
        return Ok(());
    }
    let index = call_find_rider_index(c, rider_id)?;
    if (index as i32) < 0 || (bit as i32) < 0 {
        return Ok(());
    }
    if (bit as i32) >= read_replay(c, replay, |r| r.max_chapters) {
        return Ok(());
    }
    let bits = chapter_mask(c, replay, index);
    if (bits >> (bit & 31)) & 1 != 0 {
        return Ok(());
    }
    let newest = read_frame_list(c, replay.wrapping_add(FRAME_LIST_AT), |l| l.head);
    with_frame(c, newest, |f| {
        f.chapter = (f.chapter as u32 | (1u32 << (index & 31))) as u8;
    });
    let bits = chapter_mask(c, replay, index);
    set_chapter_mask(c, replay, index, bits | (1u32 << (bit & 31)));
    Ok(())
}

/// The checkpoint mask of rider `index`: `chapters[index]`. A rider index past the two riders
/// (the game never reaches one) reads the word where the old raw access did.
fn chapter_mask(c: &mut Cpu, replay: u32, index: u32) -> u32 {
    match read_replay(c, replay, |r| r.chapters.get(index as usize).copied()) {
        Some(mask) => mask,
        None => rd32(c, chapter_mask_at(replay, index)),
    }
}

fn set_chapter_mask(c: &mut Cpu, replay: u32, index: u32, mask: u32) {
    if index < 2 {
        with_replay(c, replay, |r| r.chapters[index as usize] = mask);
    } else {
        wr32(c, chapter_mask_at(replay, index), mask);
    }
}

fn chapter_mask_at(replay: u32, index: u32) -> u32 {
    replay.wrapping_add(0x5fc).wrapping_add(index << 2)
}

// --- The highlight and save-writer functions (list `list-n6-replay-replaycache-2`). ---------------

/// `Replay_HighlightSlotScore(slot, data, mode)`: non-zero when the highlight is worth keeping.
#[cfg(test)]
const HIGHLIGHT_SLOT_SCORE: u32 = 0x0026_e838;
/// `Replay_CountHighlights(replay, slot, positive)`.
#[cfg(test)]
const REPLAY_COUNT_HIGHLIGHTS: u32 = 0x0027_0bd8;
/// `Replay_GetMaxHighlights(replay, positive)`.
#[cfg(test)]
const REPLAY_GET_MAX_HIGHLIGHTS: u32 = 0x0027_0c40;
/// `Replay_FindWeakestHighlight(replay, slot, node, positive)`.
#[cfg(test)]
const REPLAY_FIND_WEAKEST_HIGHLIGHT: u32 = 0x0027_0c58;
/// `Replay_AllocSaveBuffers(replay)`.
#[cfg(test)]
const REPLAY_ALLOC_SAVE_BUFFERS: u32 = 0x0027_0f20;
/// `Replay_SaveEmit(replay, data, size)`.
#[cfg(test)]
const REPLAY_SAVE_EMIT: u32 = 0x0027_1058;
/// `Replay_CountSaveSnapshots(replay)`.
#[cfg(test)]
const REPLAY_COUNT_SAVE_SNAPSHOTS: u32 = 0x0027_12f8;
/// `AI_GetSyncWords(world, dst)`.
const AI_GET_SYNC_WORDS: u32 = 0x0012_baf0;
/// `BELibrary_GetInstance()`.
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetSaveDataSize(library)`.
const BELIBRARY_GET_SAVE_DATA_SIZE: u32 = 0x0014_e048;
/// `operator_new_named(size, tag, flags, 0)`.
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `EA_MemFree(ptr)`.
#[cfg(test)]
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `EA_MemSet(dst, value, size)`.
#[cfg(test)]
const EA_MEM_SET: u32 = 0x003e_6448;
/// `EA_MemCopy(dst, src, size)`.
#[cfg(test)]
const EA_MEM_COPY: u32 = 0x003e_6574;

/// The tags of the two save buffers (`D_00481800`, `D_00481810`) and the allocation flags.
const SAVE_TAG_BLOCK: u32 = 0x0048_1800;
const SAVE_TAG_HEADER: u32 = 0x0048_1810;
const SAVE_ALLOC_FLAGS: u32 = 0x2000_0000;
/// Sizes: the 16 KB output block and the 0xc800 byte header buffer.
const SAVE_BLOCK_SIZE: u32 = 0x4000;
const SAVE_HEADER_SIZE: u32 = 0xc800;
/// The vtable word `ReplayStream` and `WorldStateStream` put back (`D_00481898`).
const STREAM_VTABLE: u32 = 0x0048_1898;
/// Magic of the save header.
const SAVE_MAGIC: u32 = 0xabcd_0002;
/// Marker the checksum starts as.
const SAVE_CHECKSUM_START: u32 = 0xdead_beef;
/// What is left of the 512 KB save after the header and the library's data.
const SAVE_TOTAL_BYTES: u32 = 0x7_fff8;
/// The size of the save header record.
const SAVE_HEADER_RECORD: u32 = 0x28;

// The highlight slots of a `Replay` (`0xb4` bytes each from `+0x494`; the slot's snapshot node
// is at `+0xb0` of it).
#[cfg(test)]
const SLOT_SIZE: u32 = 0xb4;
#[cfg(test)]
const R_SLOT_NODE: u32 = 0x544;
/// A snapshot node: the per-slot highlight bits and the values per slot (`+0x20 + 4 * slot`).
const N_VALUES: u32 = 0x20;
#[cfg(test)]
const R_LIVE_SKIP: u32 = 0x3d0;
/// The size sum and checksum words of the save writer (`write_check_sum`).
const WRITE_CHECK_SUM_AT: u32 = 0x680;
#[cfg(test)]
const SV_HEADER: u32 = 0x640;
#[cfg(test)]
const SV_SRC: u32 = 0x644;
#[cfg(test)]
const SV_LEFT: u32 = 0x648;
#[cfg(test)]
const SV_USED: u32 = 0x64c;
#[cfg(test)]
const SV_DST: u32 = 0x650;
#[cfg(test)]
const SV_WRITTEN: u32 = 0x678;
#[cfg(test)]
const SV_PADDING: u32 = 0x67c;

/// `int Replay_CountHighlights(replay, slot, positive)` (0x270bd8): how many live snapshots
/// carry `slot`'s bit in the byte at `+0x1e` and have a positive (`positive != 0`) or negative
/// value in `slot`'s word (`+0x20 + 4 * slot`).
pub fn replay_count_highlights(c: &mut Cpu, replay: u32, slot: u32, positive: u32) -> u32 {
    let mut count: u32 = 0;
    let mut node = read_frame_list(c, replay.wrapping_add(FRAME_LIST_AT), |l| l.tail);
    while node != 0 {
        let (bits, next, ranked) = read_frame(c, node, |f| {
            (
                f.highlights as u32 as i32,
                f.next,
                f.ranking.get(slot as usize).copied(),
            )
        });
        if (bits >> (slot & 31)) & 1 != 0 {
            // A slot past the two riders (never reached) reads where the old raw access did.
            let value = match ranked {
                Some(v) => v,
                None => rd32(c, node.wrapping_add(slot << 2).wrapping_add(N_VALUES)) as i32,
            };
            if positive != 0 {
                if value > 0 {
                    count = count.wrapping_add(1);
                }
            } else if value < 0 {
                count = count.wrapping_add(1);
            }
        }
        node = next;
    }
    count
}

/// `int Replay_GetMaxHighlights(replay, positive)` (0x270c40): 1 for `positive == 0`, else the
/// word at `+0xc`.
pub fn replay_get_max_highlights(c: &mut Cpu, replay: u32, positive: u32) -> u32 {
    if positive == 0 {
        1
    } else {
        read_replay(c, replay, |r| r.max_player_highlights as u32)
    }
}

/// `void Replay_EndHighlight(replay, slot, data, mode)` (0x270ce8): close the highlight being
/// recorded in `slot`, if the slot has a snapshot node. A worthless one (`Score` zero) is cleared;
/// a kept one that brings the slot's count to the maximum evicts the weakest highlight (that node
/// loses the slot's bit). Finally the slot is detached.
pub fn replay_end_highlight(c: &mut Cpu, replay: u32, slot: u32, data: u32, mode: u32) -> R<()> {
    let slot_ptr = replay.wrapping_add(
        slot.wrapping_mul(HIGHLIGHT_STRIDE)
            .wrapping_add(HIGHLIGHTS_AT),
    );
    if read_highlight(c, slot_ptr, |h| h.frame) == 0 {
        return Ok(());
    }
    let score = crate::replay::call_highlight_slot_score(c, slot_ptr, data, mode)?;
    if score == 0 {
        crate::replay::call_highlight_slot_clear(c, slot_ptr)?;
    } else {
        let count = call_count_highlights(c, replay, slot, mode)? as i32;
        let max = call_get_max_highlights(c, replay, mode)? as i32;
        if count >= max {
            let node = read_highlight(c, slot_ptr, |h| h.frame);
            let weakest =
                crate::replaycache_8::call_find_weakest_highlight(c, replay, slot, node, mode)?;
            with_frame(c, weakest, |f| {
                f.highlights = (f.highlights as u32 & !(1u32 << (slot & 31))) as u8;
            });
        }
    }
    crate::replay::call_highlight_slot_detach(c, slot_ptr)?;
    Ok(())
}

/// `void Replay_CancelHighlight(replay, slot)` (0x270de0): clear `slot`'s highlight unless a
/// replay is running (state word zero).
pub fn replay_cancel_highlight(c: &mut Cpu, replay: u32, slot: u32) -> R<()> {
    if read_replay(c, replay, |r| r.state) == 0 {
        let slot_ptr = replay.wrapping_add(
            slot.wrapping_mul(HIGHLIGHT_STRIDE)
                .wrapping_add(HIGHLIGHTS_AT),
        );
        crate::replay::call_highlight_slot_clear(c, slot_ptr)?;
    }
    Ok(())
}

/// `void Replay_ClearAllHighlights(replay)` (0x270e18): unless a replay is running, clear the two
/// highlight slots.
pub fn replay_clear_all_highlights(c: &mut Cpu, replay: u32) -> R<()> {
    if read_replay(c, replay, |r| r.state) == 0 {
        for i in 0..2 {
            let slot_ptr = replay.wrapping_add(HIGHLIGHTS_AT + HIGHLIGHT_STRIDE * i);
            crate::replay::call_highlight_slot_clear(c, slot_ptr)?;
        }
    }
    Ok(())
}

/// `void Replay_BeginSave(replay)` (0x270e68): allocate the save buffers and reset the writer
/// (every field to zero, the checksum to `0xdeadbeef`).
pub fn replay_begin_save(c: &mut Cpu, this: u32) -> R<()> {
    call_alloc_save_buffers(c, this)?;
    with_replay(c, this, |r| {
        r.write_state = 0;
        r.write_src = 0;
        r.write_src_size = 0;
        r.write_size = 0;
        r.write_data = 0;
        r.write_index = 0;
        r.write_index_max = 0;
        r.write_frame = 0;
        r.write_block_data = 0;
        r.write_block_data_size = 0;
        r.write_cmd_frame = 0;
        r.write_cache_save = 0;
        r.write_save_size = 0;
        r.write_remaining = 0;
        r.write_check_sum = [0, SAVE_CHECKSUM_START];
    });
    Ok(())
}

/// `void Replay_AllocSaveBuffers(replay)` (0x270f20): the 16 KB output block (`+0x63c`) and the
/// 0xc800 byte header buffer (`+0x640`).
pub fn replay_alloc_save_buffers(c: &mut Cpu, this: u32) -> R<()> {
    let block = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        SAVE_BLOCK_SIZE,
        SAVE_TAG_BLOCK,
        SAVE_ALLOC_FLAGS,
        0,
    )?;
    with_replay(c, this, |r| r.write_block = block);
    let header = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        SAVE_HEADER_SIZE,
        SAVE_TAG_HEADER,
        SAVE_ALLOC_FLAGS,
        0,
    )?;
    with_replay(c, this, |r| r.write_tmp = header);
    Ok(())
}

/// `void Replay_FreeSaveBuffers(replay)` (0x270f78): delete the output block, free the header
/// buffer when there is one, and clear both pointers.
pub fn replay_free_save_buffers(c: &mut Cpu, this: u32) -> R<()> {
    let block = read_replay(c, this, |r| r.write_block);
    ssx3_game_mem::delete::call_builtin_delete_a(c, block)?;
    let header = read_replay(c, this, |r| r.write_tmp);
    if header != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, header)?;
    }
    with_replay(c, this, |r| {
        r.write_tmp = 0;
        r.write_block = 0;
    });
    Ok(())
}

/// `void Replay_FlushSaveOutput(replay)` (0x270fc0): copy as much of the pending source as fits
/// into the 16 KB output block (`min(0x4000 - used, left)` bytes) and advance the cursors.
pub fn replay_flush_save_output(c: &mut Cpu, this: u32) -> R<()> {
    let (src, left, used, dst) = read_replay(c, this, |r| {
        (r.write_src, r.write_src_size, r.write_size, r.write_data)
    });
    if src == 0 || left <= 0 {
        return Ok(());
    }
    let space = SAVE_BLOCK_SIZE.wrapping_sub(used as u32) as i32;
    let n = if space < left { space } else { left };
    if n <= 0 {
        return Ok(());
    }
    let n = n as u32;
    ssx3_game_libc::mem::call_ea_mem_copy(c, dst, src, n)?;
    with_replay(c, this, |r| {
        r.write_data = r.write_data.wrapping_add(n);
        r.write_src = r.write_src.wrapping_add(n);
        r.write_size = r.write_size.wrapping_add(n as i32);
        r.write_src_size = r.write_src_size.wrapping_sub(n as i32);
    });
    Ok(())
}

/// `void Replay_SaveEmit(replay, data, size)` (0x271058): account `size` bytes at `data` as the
/// next piece to write: the size sum (`+0x680`) grows by `size`, the checksum (`+0x684`) by the
/// signed bytes, the source and its length become `data` and `size`, the total written grows.
/// (The checksum is summed locally and stored once.) The bytes at `data` stay guest bytes.
pub fn replay_save_emit(c: &mut Cpu, this: u32, data: u32, size: u32) {
    let mut sum = read_replay(c, this, |r| r.write_check_sum[1]);
    if (size as i32) > 0 {
        for i in 0..size {
            sum = sum.wrapping_add(c.lb(data.wrapping_add(i)) as u32);
        }
    }
    with_replay(c, this, |r| {
        r.write_check_sum[0] = r.write_check_sum[0].wrapping_add(size);
        r.write_check_sum[1] = sum;
        r.write_src = data;
        r.write_src_size = size as i32;
        r.write_save_size = r.write_save_size.wrapping_add(size as i32);
    });
}

/// `void Replay_SaveBuildHeader(replay)` (0x271228): fill the header record in the header
/// buffer (snapshot count, the replay's counters, the rider count, magic), let the AI library
/// write its sync words after it, reset the source and go to the next state.
pub fn replay_save_build_header(c: &mut Cpu, this: u32) -> R<()> {
    let header = read_replay(c, this, |r| r.write_tmp);
    let count = call_count_save_snapshots(c, this)?;
    wr32(c, header.wrapping_add(4), count);
    let world = world_ptr(c);
    let (ticks, error, record, end_record) = read_replay(c, this, |r| {
        (
            r.save_frame_ticks as u32,
            r.replay_error,
            r.record_tick as u32,
            r.end_record_tick as u32,
        )
    });
    wr32(c, header.wrapping_add(8), ticks);
    wr32(c, header.wrapping_add(0xc), error);
    wr32(c, header.wrapping_add(0x10), record);
    wr32(c, header.wrapping_add(0x14), end_record);
    let riders = c.read_object::<Ai, _>(world, |a| a.players_allocated) as u32;
    wr32(c, header, SAVE_MAGIC);
    wr32(c, header.wrapping_add(0x18), riders);
    c.release_object(world);
    gcall(c, AI_GET_SYNC_WORDS, [world, header.wrapping_add(0x20)])?;
    with_replay(c, this, |r| {
        r.write_src = 0;
        r.write_src_size = 0;
        r.write_state = r.write_state.wrapping_add(1);
    });
    Ok(())
}

/// `void Replay_SaveWriteHeader(replay)` (0x2712c0): emit the 0x28 byte header record and go to
/// the next state.
pub fn replay_save_write_header(c: &mut Cpu, this: u32) -> R<()> {
    let header = read_replay(c, this, |r| r.write_tmp);
    call_save_emit(c, this, header, SAVE_HEADER_RECORD)?;
    with_replay(c, this, |r| r.write_state = r.write_state.wrapping_add(1));
    Ok(())
}

/// `int Replay_CountSaveSnapshots(replay)` (0x2712f8): walk the live snapshots from `+0x3b0`
/// and count them. The snapshot at `+0x3d0` is not counted, and after it the walk also steps over
/// the next one (as the compiled loop does). The cursor word (`+0x65c`) ends at zero.
pub fn replay_count_save_snapshots(c: &mut Cpu, this: u32) -> u32 {
    let mut count: u32 = 0;
    let mut node = read_frame_list(c, this.wrapping_add(FRAME_LIST_AT), |l| l.tail);
    if node != 0 {
        let skip = read_replay(c, this, |r| r.save_frame);
        loop {
            if node != skip {
                count = count.wrapping_add(1);
            } else {
                node = read_frame(c, node, |f| f.next);
            }
            if node == 0 {
                break;
            }
            node = read_frame(c, node, |f| f.next);
            if node == 0 {
                break;
            }
        }
    }
    with_replay(c, this, |r| r.write_frame = 0);
    count
}

/// `void Replay_SaveBeginSnapshots(replay)` (0x271348): the cursor (`+0x65c`) starts at the first
/// live snapshot (the next one when the first is the one at `+0x3d0`), the snapshot phase starts.
pub fn replay_save_begin_snapshots(c: &mut Cpu, this: u32) {
    let first = read_frame_list(c, this.wrapping_add(FRAME_LIST_AT), |l| l.tail);
    let skip = read_replay(c, this, |r| r.save_frame);
    let mut cursor = first;
    if first == skip {
        cursor = read_frame(c, first, |f| f.next);
    }
    with_replay(c, this, |r| {
        r.write_frame = cursor;
        r.write_frame_count = 0;
        r.write_block_data = 0;
        r.write_state = r.write_state.wrapping_add(1);
        r.write_src = 0;
        r.write_src_size = 0;
    });
}

/// `void Replay_SaveBeginCaches(replay)` (0x2714e0): the cache phase (two caches), the state
/// advances and the cache cursors clear.
pub fn replay_save_begin_caches(c: &mut Cpu, this: u32) {
    with_replay(c, this, |r| {
        r.write_index_max = 2;
        r.write_index = 0;
        r.write_state = r.write_state.wrapping_add(1);
        r.write_cache_save = 0;
        r.write_cmd_frame = 0;
        r.write_cmd_frame_size = 0;
        r.write_src = 0;
        r.write_src_size = 0;
    });
}

/// `void Replay_SaveComputePadding(replay)` (0x271620): zero the header buffer and set the
/// padding to what is left of the 0x7fff8 byte save after what was written and the library's save
/// data; go to the next state.
pub fn replay_save_compute_padding(c: &mut Cpu, this: u32) -> R<()> {
    let header = read_replay(c, this, |r| r.write_tmp);
    ssx3_game_libc::mem::call_ea_mem_set(c, header, 0, SAVE_HEADER_SIZE)?;
    let library = gcall(c, BELIBRARY_GET_INSTANCE, [0u32; 0])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let library_size = gcall(c, BELIBRARY_GET_SAVE_DATA_SIZE, [library])?;
    with_replay(c, this, |r| {
        let used = library_size.wrapping_add(r.write_save_size as u32);
        r.write_state = r.write_state.wrapping_add(1);
        r.write_remaining = SAVE_TOTAL_BYTES.wrapping_sub(used) as i32;
    });
    Ok(())
}

/// `void Replay_SaveWritePadding(replay)` (0x271688): emit up to 0x4000 bytes of the zeroed
/// header buffer as padding, or go to the next state when none is left.
pub fn replay_save_write_padding(c: &mut Cpu, this: u32) -> R<()> {
    let (left, header) = read_replay(c, this, |r| (r.write_remaining, r.write_tmp));
    if left <= 0 {
        with_replay(c, this, |r| r.write_state = r.write_state.wrapping_add(1));
    } else {
        let n = (if left < 0x4001 { left } else { 0x4000 }) as u32;
        call_save_emit(c, this, header, n)?;
        with_replay(c, this, |r| {
            r.write_remaining = r.write_remaining.wrapping_sub(n as i32)
        });
    }
    Ok(())
}

/// `void Replay_SaveWriteFooter(replay)` (0x271708): copy the size sum and the checksum
/// (`+0x680`, 8 bytes) into the header buffer, emit them and go to the next state.
pub fn replay_save_write_footer(c: &mut Cpu, this: u32) -> R<()> {
    let header = read_replay(c, this, |r| r.write_tmp);
    // The copy reads the two typed words by address.
    c.peek_span(this.wrapping_add(WRITE_CHECK_SUM_AT), 8, |c| {
        ssx3_game_libc::mem::call_ea_mem_copy(c, header, this.wrapping_add(WRITE_CHECK_SUM_AT), 8)
    })?;
    let header = read_replay(c, this, |r| r.write_tmp);
    call_save_emit(c, this, header, 8)?;
    with_replay(c, this, |r| r.write_state = r.write_state.wrapping_add(1));
    Ok(())
}

/// The deleting destructor `ReplayStream` and `WorldStateStream` share: put the class vtable back
/// at `this + 0`, delete the object when bit 0 of `flags` is set. The compiled body leaves the
/// vtable address in `v0` (the delete's result after a delete); returned as is.
fn stream_deleting_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    wr32(c, this, STREAM_VTABLE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)
    } else {
        Ok(STREAM_VTABLE)
    }
}

/// `ReplayStream_dtor(this, flags)` (0x2721d0).
pub fn replay_stream_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    stream_deleting_dtor(c, this, flags)
}

/// `WorldStateStream_dtor(this, flags)` (0x272258).
pub fn world_state_stream_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    stream_deleting_dtor(c, this, flags)
}

// --- List `list-n6-replay-replaycache-3`: the instrument-sequence player and its tracks. -------
//
// Sources: the peak3project fork's C++ (`src/replay/replaycache.cpp`, byte-matching) and the
// generated bodies. The objects are the typed ones of `ssx3_game_base::inseq_state`: the `InSeq`
// (free list of pool nodes `script_unused`, live list `script_used`, the pool `script_heap`), the
// pool nodes (`ScriptMainNode`: the id, the player ("instance") at `+8`, the links) and the
// channels ("tracks"; curve = `ScriptChannelSpline`, span = `ScriptChannelBlock`, event =
// `ScriptChannelEvent`, ramp = `ScriptChannelObject`: their vptr at `+4` stays raw).
//
// Floats: the cubic and the curve track go through `FpuF32` (the values reach RAM). The stale
// argument registers past a callee's declared arguments (zero in every fixture) are not passed
// on; the declared ones are, as the old bodies leave them.

use crate::ps2f::FpuF32;

/// `InSeq_HeapFree(heap, block)`.
#[cfg(test)]
const IN_SEQ_HEAP_FREE: u32 = 0x0027_23a8;
/// `InSeq_HeapDelete(block)`.
#[cfg(test)]
const IN_SEQ_HEAP_DELETE: u32 = 0x0027_24e8;
/// `InSeq_GetInstance(inseq, slot)`.
const IN_SEQ_GET_INSTANCE: u32 = 0x0027_2cc0;
/// `InSeq_InstanceStart(instance, owner)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_START: u32 = 0x0027_4830;
/// `InSeq_InstanceStop(instance)`.
const IN_SEQ_INSTANCE_STOP: u32 = 0x0027_4918;
/// `InSeq_InstanceUpdate(instance)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_UPDATE: u32 = 0x0027_4a30;
/// `InSeq_InstanceSetup(instance, src, inseq, id)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_SETUP: u32 = 0x0027_45c0;
/// `InSeq_InstanceRelease(instance)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_RELEASE: u32 = 0x0027_46f8;
/// `Math_EvalCubic(coeffs, t)` (`t` in f12, the result in f0).
const MATH_EVAL_CUBIC: u32 = 0x0027_2570;
/// `InSeq_Stop(inseq, slot)`.
#[cfg(test)]
const IN_SEQ_STOP: u32 = 0x0027_2b58;
/// `InSeq_SpanTrackStop(track)`.
const IN_SEQ_SPAN_TRACK_STOP: u32 = 0x0027_2ec0;
/// `InSeq_SpanTrackActivateKey(track, key)`.
#[cfg(test)]
const IN_SEQ_SPAN_TRACK_ACTIVATE_KEY: u32 = 0x0027_30c0;
/// `InSeq_SpanTrackNextKey(track)`.
#[cfg(test)]
const IN_SEQ_SPAN_TRACK_NEXT_KEY: u32 = 0x0027_3140;

// The old field names the fixtures still write raw (the objects' guest layout).
// An `InSeq` player.
#[cfg(test)]
const SEQ_INSTANCES: u32 = 0x14;
#[cfg(test)]
const SEQ_FREE: u32 = 0x18;
#[cfg(test)]
const SEQ_LIVE: u32 = 0x1c;
// An instance slot (0x58 bytes).
#[cfg(test)]
const SLOT_NEXT: u32 = 0x50;
#[cfg(test)]
const SLOT_PREV: u32 = 0x54;
#[cfg(test)]
const SLOT_STRIDE: u32 = 0x58;
// A track (the fields all kinds share).
#[cfg(test)]
const TRK_DATA: u32 = 0x8;
#[cfg(test)]
const TRK_OWNER: u32 = 0xc;
#[cfg(test)]
const TRK_KEYS: u32 = 0x10;
#[cfg(test)]
const TRK_CURSOR: u32 = 0x14;
#[cfg(test)]
const TRK_INDEX: u32 = 0x18;
// A curve track.
#[cfg(test)]
const CURVE_NEXT: u32 = 0x24;
// A span track.
#[cfg(test)]
const SPAN_RECORDS: u32 = 0x20;
#[cfg(test)]
const SPAN_ACTIVE: u32 = 0x24;
// A heap's free list head.
#[cfg(test)]
const HEAP_FREE_LIST: u32 = 0x8;

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

/// The FPU value of a float field.
fn fpu(x: f32) -> FpuF32 {
    FpuF32(x.to_bits())
}

/// The float field holding an FPU value.
fn field(x: FpuF32) -> f32 {
    f32::from_bits(x.0)
}

/// Call a register-level function that takes a float in f12 and answers in f0.
fn gcall_f(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>, f12: FpuF32) -> R<FpuF32> {
    c.f[12] = f12.0;
    gcall(c, f, a)?;
    Ok(FpuF32(c.f[0]))
}

/// The heap of the `InSeq` an entity's channel allocates from: entity -> player -> manager,
/// whose heap is its `+0x8`.
fn owner_heap(c: &mut Cpu, entity: u32) -> u32 {
    let player = read_script_player_entity(c, entity, |e| e.owner);
    read_script_player(c, player, |p| p.manager).wrapping_add(IN_SEQ_HEAP)
}

/// A track's stop: free its entry array (when it has one) to the owner's heap.
fn free_entries(c: &mut Cpu, owner: u32, array: u32) -> R<()> {
    if array != 0 {
        let heap = owner_heap(c, owner);
        call_in_seq_heap_free(c, heap, array)?;
    }
    Ok(())
}

/// The `count` entry records (`size` bytes each) of an array the heap just handed a track: one
/// typed object each, adopted here.
fn adopt_entries<T: ssx3_ee_rt::GuestObject>(c: &mut Cpu, array: u32, count: u32, size: u32) {
    // A failed allocation answers the bare header size: nothing to adopt.
    if array == FREE_BLOCK_HEADER {
        return;
    }
    for i in 0..count {
        c.object::<T>(array.wrapping_add(i.wrapping_mul(size)));
    }
}

/// The key walk the block, event and object channels share (`mpHeader`, `mpNextKey`,
/// `mNextKeyIndex` at the same offsets).
trait KeyWalk: ssx3_ee_rt::GuestObject {
    /// The header, the next key and its index.
    fn walk(&self) -> (u32, u32, u32);
    /// The next key and its index.
    fn step(&mut self, next_key: u32, index: u32);
    /// No key left.
    fn end(&mut self);
}

macro_rules! key_walk {
    ($($ty:ty),*) => {$(
        impl KeyWalk for $ty {
            fn walk(&self) -> (u32, u32, u32) {
                (self.header, self.next_key, self.next_key_index as u32)
            }
            fn step(&mut self, next_key: u32, index: u32) {
                self.next_key = next_key;
                self.next_key_index = index as i32;
            }
            fn end(&mut self) {
                self.next_key = 0;
            }
        }
    )*};
}

key_walk!(ScriptChannelBlock, ScriptChannelEvent, ScriptChannelObject);

/// `NextKey` of a block, event or object channel: step the next key on by its size (the first
/// halfword), or clear it after the last one (the header's key count).
fn next_key<T: KeyWalk>(c: &mut Cpu, this: u32) {
    let (keys, cursor, index) = c.read_object::<T, _>(this, |t| t.walk());
    let last = rd16(c, keys).wrapping_sub(1);
    if index != last {
        let size = rd16(c, cursor);
        c.with_view::<T, _>(this, |t| {
            t.step(cursor.wrapping_add(size), index.wrapping_add(1))
        });
    } else {
        c.with_view::<T, _>(this, |t| t.end());
    }
}

/// `void Replay_HighlightSlotInit(slot)` (0x272288): the slot marked empty (`-1`), its tail
/// word cleared and its 0xac-byte payload zeroed.
pub fn replay_highlight_slot_init(c: &mut Cpu, slot: u32) -> R<()> {
    with_highlight(c, slot, |h| {
        h.player_id = -1;
        h.frame = 0;
        // The old body's `EA_MemSet(slot + 4, 0, 0xac)`: a typed clear.
        h.stats = RiderStats::from_le(&[0; 0xac]);
    });
    Ok(())
}

/// `void InSeq_HeapFree(heap, p)` (0x2723a8): write back and drop the typed objects of the block
/// `p - 8`, then put it back on the address-ordered free list (`top_free_block`), merging it
/// with the free block just before and the one just after it. A block is `{ u32 size; Block*
/// next; }` (raw allocator metadata) and spans `size + 8` bytes.
pub fn in_seq_heap_free(c: &mut Cpu, heap: u32, p: u32) {
    if p == 0 {
        return;
    }
    let mut b = p.wrapping_sub(FREE_BLOCK_HEADER);
    let size = rd32(c, b);
    c.release_range(p, size);
    let set_head = |c: &mut Cpu, v: u32| with_script_heap(c, heap, |h| h.top_free_block = v);
    let head = read_script_heap(c, heap, |h| h.top_free_block);
    if head == 0 {
        set_head(c, b);
        return;
    }
    let mut prev = 0u32;
    let mut cur = head;
    // Put `b` after `prev` (or at the head) without merging.
    let insert = |c: &mut Cpu, prev: u32, b: u32| {
        if prev == 0 {
            let head = read_script_heap(c, heap, |h| h.top_free_block);
            wr32(c, b.wrapping_add(4), head);
            set_head(c, b);
        } else {
            let next = rd32(c, prev.wrapping_add(4));
            wr32(c, b.wrapping_add(4), next);
            wr32(c, prev.wrapping_add(4), b);
        }
    };
    loop {
        if b < cur {
            let size = rd32(c, b).wrapping_add(8);
            if b.wrapping_add(size) == cur {
                // `b` runs into `cur`: `b` takes its place.
                let next = rd32(c, cur.wrapping_add(4));
                wr32(c, b.wrapping_add(4), next);
                let cur_size = rd32(c, cur);
                wr32(c, b, size.wrapping_add(cur_size));
                if prev == 0 {
                    set_head(c, b);
                } else {
                    wr32(c, prev.wrapping_add(4), b);
                }
                return;
            }
            insert(c, prev, b);
            return;
        }
        let size = rd32(c, cur).wrapping_add(8);
        if cur.wrapping_add(size) == b {
            // `cur` runs into `b`: `cur` grows over it, comes off the list and goes on.
            let b_size = rd32(c, b);
            wr32(c, cur, size.wrapping_add(b_size));
            b = cur;
            cur = rd32(c, b.wrapping_add(4));
            wr32(c, b.wrapping_add(4), 0);
            if prev == 0 {
                set_head(c, cur);
            } else {
                wr32(c, prev.wrapping_add(4), cur);
            }
        } else {
            prev = cur;
            cur = rd32(c, cur.wrapping_add(4));
        }
        if cur == 0 {
            break;
        }
    }
    insert(c, prev, b);
}

/// `float Math_EvalCubic(coeffs, t)` (0x272570): `((c0 t + c1) t + c2) t + c3`, or `c3` when
/// `t == 0`. PS2 FPU arithmetic, in the compiled order.
pub fn math_eval_cubic(c: &mut Cpu, coeffs: u32, t: FpuF32) -> FpuF32 {
    let word = |c: &mut Cpu, off: u32| FpuF32(rd32(c, coeffs.wrapping_add(off)));
    if t.eq_s(FpuF32::ZERO) {
        return word(c, 0xc);
    }
    let c0 = word(c, 0);
    let c1 = word(c, 4);
    let c2 = word(c, 8);
    let c3 = word(c, 0xc);
    let f = c0 * t + c1;
    let f = f * t + c2;
    f * t + c3
}

/// `cScriptPlayerChannelSpline* InSeq_CurveTrack_ctor(this)` (0x2725b8): the vptr, every field
/// cleared; the channel is adopted here. Returns `this`.
pub fn in_seq_curve_track_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(CHANNEL_VPTR), SPLINE_VTABLE);
    let t = adopt_channel_spline(c, this);
    t.data = 0;
    t.owner = 0;
    t.header = 0;
    t.curr_key = 0;
    t.curr_key_index = 0;
    t.curr_key_value = 0.0;
    t.curr_key_custom = 0;
    t.next_key = 0;
    this
}

/// `cScriptPlayerChannelBlock* InSeq_SpanTrack_ctor(this)` (0x272d68): the vptr, every field but
/// `data_array` cleared; the channel is adopted here. Returns `this`.
pub fn in_seq_span_track_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(CHANNEL_VPTR), BLOCK_VTABLE);
    let t = adopt_channel_block(c, this);
    t.data = 0;
    t.owner = 0;
    t.header = 0;
    t.next_key = 0;
    t.next_key_index = 0;
    t.block_array = 0;
    t.active_block_list = 0;
    t.num_active_blocks = 0;
    this
}

/// `cScriptPlayerChannelEvent* InSeq_EventTrack_ctor(this)` (0x273180): the vptr, every field
/// cleared; the channel is adopted here. Returns `this`.
pub fn in_seq_event_track_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(CHANNEL_VPTR), EVENT_VTABLE);
    let t = adopt_channel_event(c, this);
    t.data = 0;
    t.owner = 0;
    t.header = 0;
    t.next_key = 0;
    t.next_key_index = 0;
    t.event_array = 0;
    t.num_active_events = 0;
    t.event_frame = 0.0;
    this
}

/// `bool InSeq_CurveTrackStart(this, data, key)` (0x2725f0): attach the curve data (a count
/// word, then segments of `{ u16 len; u16 time; float coeffs[4]; ... }` at `data + 4`), evaluate
/// the first segment at 0 and keep the value. True when there is a second segment.
pub fn in_seq_curve_track_start(c: &mut Cpu, this: u32, data: u32, key: u32) -> R<u32> {
    let body = data.wrapping_add(4);
    let next = if rd32(c, data) < 2 {
        0
    } else {
        body.wrapping_add(rd16(c, body))
    };
    with_channel_spline(c, this, |t| {
        t.owner = key;
        t.data = data;
        t.header = data;
        t.curr_key = body;
        t.curr_key_index = 0;
        t.next_key = next;
    });
    let value = gcall_f(
        c,
        MATH_EVAL_CUBIC,
        [body.wrapping_add(4), data, key],
        FpuF32::ZERO,
    )?;
    let custom = if rd16(c, body) < 0x15 {
        0
    } else {
        body.wrapping_add(0x14)
    };
    with_channel_spline(c, this, |t| {
        t.curr_key_value = field(value);
        t.curr_key_custom = custom;
    });
    Ok((next != 0) as u32)
}

/// `bool InSeq_CurveTrackUpdate(this, t)` (0x2726a8): move the playhead to `t` (in the
/// current segment's time base): step to the next segment when its start time has been reached,
/// evaluate the cubic at the local time and keep the value. False once the last segment has been
/// reached (its value at 0 is kept) or when the track is not running.
pub fn in_seq_curve_track_update(c: &mut Cpu, this: u32, t: FpuF32) -> R<u32> {
    let (next, index, keys, mut seg) = read_channel_spline(c, this, |t| {
        (t.next_key, t.curr_key_index, t.header, t.curr_key)
    });
    if next == 0 {
        return Ok(0);
    }
    let start = FpuF32::from_i32(rd16(c, next.wrapping_add(2)) as i32);
    if start.le(t) {
        let index = index.wrapping_add(1);
        let custom = if rd16(c, next) >= 0x15 {
            next.wrapping_add(0x14)
        } else {
            0
        };
        seg = next;
        if index == rd32(c, keys).wrapping_sub(1) {
            with_channel_spline(c, this, |t| {
                t.curr_key = next;
                t.curr_key_custom = custom;
                t.curr_key_index = index;
                t.next_key = 0;
            });
            let value = gcall_f(c, MATH_EVAL_CUBIC, [seg.wrapping_add(4)], FpuF32::ZERO)?;
            with_channel_spline(c, this, |t| t.curr_key_value = field(value));
            return Ok(0);
        }
        let len = rd16(c, seg);
        with_channel_spline(c, this, |t| {
            t.curr_key = next;
            t.curr_key_custom = custom;
            t.curr_key_index = index;
            t.next_key = seg.wrapping_add(len);
        });
    }
    let seg_start = FpuF32::from_i32(rd16(c, seg.wrapping_add(2)) as i32);
    let local = t - seg_start;
    let value = gcall_f(c, MATH_EVAL_CUBIC, [seg.wrapping_add(4)], local)?;
    with_channel_spline(c, this, |t| t.curr_key_value = field(value));
    Ok(1)
}

/// `void InSeq_dtor(this, flags)` (0x2728d0): delete the object when bit 0 of `flags` is set
/// (the compiled body hands the masked flag on as the delete's second register).
pub fn in_seq_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let flags = flags & 1;
    if flags != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void InSeq_UpdateAll(this)` (0x2728f8): update every playing node's player (the
/// `script_used` list).
pub fn in_seq_update_all(c: &mut Cpu, this: u32) -> R<()> {
    let mut slot = read_in_seq(c, this, |s| s.script_used);
    while slot != 0 {
        call_a5_instance_update(c, slot.wrapping_add(NODE_PLAYER))?;
        slot = read_script_main_node(c, slot, |n| n.next);
    }
    Ok(())
}

/// `int InSeq_StartSequence(this, src)` (0x272938): take the first node off the free list, set
/// its player up from `src` and put it at the head of the playing list. Returns the node's id.
pub fn in_seq_start_sequence(c: &mut Cpu, this: u32, src: u32) -> R<u32> {
    let slot = read_in_seq(c, this, |s| s.script_unused);
    let (next, id) = with_script_main_node(c, slot, |n| {
        let next = n.next;
        n.next = 0;
        (next, n.index)
    });
    with_in_seq(c, this, |s| s.script_unused = next);
    if next != 0 {
        with_script_main_node(c, next, |n| n.prev = 0);
    }
    crate::replaycache_6::call_instance_setup(
        c,
        slot.wrapping_add(NODE_PLAYER),
        src,
        this,
        id as u32,
    )?;
    let live = read_in_seq(c, this, |s| s.script_used);
    with_script_main_node(c, slot, |n| n.next = live);
    if live != 0 {
        with_script_main_node(c, live, |n| n.prev = slot);
    }
    with_in_seq(c, this, |s| s.script_used = slot);
    Ok(read_script_main_node(c, slot, |n| n.index) as u32)
}

/// `void InSeq_FreeSequence(this, index)` (0x2729a8): stop the player, release it, take its node
/// off the playing list and put it at the head of the free list.
pub fn in_seq_free_sequence(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    call_in_seq_stop(c, this, index)?;
    let base = read_in_seq(c, this, |s| s.script_heap);
    let slot = base.wrapping_add(index.wrapping_mul(ScriptMainNode::SIZE));
    crate::replaycache_6::call_instance_release(c, slot.wrapping_add(NODE_PLAYER))?;
    let (prev, next) = read_script_main_node(c, slot, |n| (n.prev, n.next));
    if prev == 0 {
        with_in_seq(c, this, |s| s.script_used = next);
        with_script_main_node(c, slot, |n| n.next = 0);
        if next != 0 {
            with_script_main_node(c, next, |n| n.prev = 0);
        }
    } else {
        with_script_main_node(c, prev, |n| n.next = next);
        if next != 0 {
            with_script_main_node(c, next, |n| n.prev = prev);
        }
        with_script_main_node(c, slot, |n| {
            n.next = 0;
            n.prev = 0;
        });
    }
    let free = read_in_seq(c, this, |s| s.script_unused);
    with_script_main_node(c, slot, |n| n.next = free);
    if free != 0 {
        with_script_main_node(c, free, |n| n.prev = slot);
    }
    with_in_seq(c, this, |s| s.script_unused = slot);
    Ok(())
}

/// `void InSeq_Play(this, index, owner)` (0x272ad0): start the instance of slot `index` for
/// `owner` (the compiled body leaves `a2` set for the callee).
pub fn in_seq_play(c: &mut Cpu, this: u32, index: u32, owner: u32) -> R<()> {
    let instance = gcall(c, IN_SEQ_GET_INSTANCE, [this, index, owner])?;
    call_a5_instance_start(c, instance, owner)?;
    Ok(())
}

/// `void InSeq_Stop(this, index)` (0x272b58): stop the instance of slot `index`.
pub fn in_seq_stop(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let instance = gcall(c, IN_SEQ_GET_INSTANCE, [this, index])?;
    crate::replaycache_6::call_instance_stop(c, instance)?;
    Ok(())
}

/// `void InSeq_SpanTrack_dtor(this, flags)` (0x272da0): the class vtable back, the track
/// stopped, the object freed when bit 0 of `flags` is set (`a1` still holds `flags` for both
/// callees).
pub fn in_seq_span_track_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    track_dtor(c, this, BLOCK_VTABLE, IN_SEQ_SPAN_TRACK_STOP, flags)
}

/// `bool InSeq_SpanTrackStart(this, data, owner, flags)` (0x272df0): attach the span data
/// (`{ u16 count; u16 slots; records... }`, records `{ u16 size; u16 id; u16 time; ... }` from
/// `data + 4`), allocate its entry array from the owner's heap (the entries are adopted there)
/// and activate every record that starts at time 0 (bit 2 of `*flags` set for each). True when
/// there is data.
pub fn in_seq_span_track_start(
    c: &mut Cpu,
    this: u32,
    data: u32,
    owner: u32,
    flags: u32,
) -> R<u32> {
    with_channel_block(c, this, |t| {
        t.data = data;
        t.owner = owner;
        t.header = data;
    });
    if rd16(c, data) != 0 {
        let slots = rd16(c, data.wrapping_add(2));
        let heap = owner_heap(c, owner);
        let memory = call_a5_heap_alloc(c, heap, slots.wrapping_mul(BlockEntry::SIZE))?;
        adopt_entries::<BlockEntry>(c, memory, slots, BlockEntry::SIZE);
        let base = with_channel_block(c, this, |t| {
            t.block_array = memory;
            t.next_key_index = 0;
            t.next_key = t.header.wrapping_add(4);
            t.header
        });
        let cursor = base.wrapping_add(4);
        if cursor != 0 && rd16(c, base.wrapping_add(8)) == 0 {
            loop {
                let f = rd32(c, flags);
                wr32(c, flags, f | 4);
                let key = read_channel_block(c, this, |t| t.next_key);
                call_span_track_activate_key(c, this, key)?;
                call_span_track_next_key(c, this)?;
                let key = read_channel_block(c, this, |t| t.next_key);
                if key == 0 || rd16(c, key.wrapping_add(4)) != 0 {
                    break;
                }
            }
        }
    }
    let keys = read_channel_block(c, this, |t| t.header);
    Ok((rd16(c, keys) != 0) as u32)
}

/// `void InSeq_SpanTrackStop(this)` (0x272ec0): when the track has an owner, free the entry
/// array to the owner's heap and clear the track (all but `data_array`).
pub fn in_seq_span_track_stop(c: &mut Cpu, this: u32) -> R<()> {
    let (owner, records) = read_channel_block(c, this, |t| (t.owner, t.block_array));
    if owner == 0 {
        return Ok(());
    }
    free_entries(c, owner, records)?;
    with_channel_block(c, this, |t| {
        t.num_active_blocks = 0;
        t.data = 0;
        t.owner = 0;
        t.header = 0;
        t.next_key = 0;
        t.next_key_index = 0;
        t.block_array = 0;
        t.active_block_list = 0;
    });
    Ok(())
}

/// `int InSeq_SpanTrackGetNextEventTime(this)` (0x273040): the smallest end frame among the
/// active entries and the time of the next record to start (its halfword at `+4`); -1 when the
/// track has no data. Signed compares.
pub fn in_seq_span_track_get_next_event_time(c: &mut Cpu, this: u32) -> u32 {
    let (data, keys, mut active, cursor) = read_channel_block(c, this, |t| {
        (t.data, t.header, t.active_block_list, t.next_key)
    });
    if data == 0 || rd16(c, keys) == 0 {
        return u32::MAX;
    }
    let mut best: i32 = -1;
    while active != 0 {
        let (time, next) = read_block_entry(c, active, |e| (e.script_end_frame, e.next));
        if best < 0 || time < best {
            best = time;
        }
        active = next;
    }
    if cursor != 0 {
        let time = rd16(c, cursor.wrapping_add(4)) as i32;
        if best < 0 || time < best {
            best = time;
        }
    }
    best as u32
}

/// `tBlockEntry* InSeq_SpanTrackActivateKey(this, key)` (0x2730c0): copy the key into entry `id`
/// of the track's array and link it at the head of the active list (one more active block).
/// Returns the entry.
pub fn in_seq_span_track_activate_key(c: &mut Cpu, this: u32, key: u32) -> u32 {
    let id = rd16(c, key.wrapping_add(2));
    let (base, head) = read_channel_block(c, this, |t| (t.block_array, t.active_block_list));
    let rec = base.wrapping_add(id.wrapping_mul(BlockEntry::SIZE));
    let value = rd32(c, key.wrapping_add(8));
    let overlap = rd32(c, key.wrapping_add(0xc));
    let start = rd16(c, key.wrapping_add(4));
    let end = rd16(c, key.wrapping_add(6));
    let custom = if rd16(c, key) >= 0x11 {
        key.wrapping_add(0x10)
    } else {
        0
    };
    with_block_entry(c, rec, |e| {
        e.value = value as i32;
        e.track = id as i32;
        e.overlap_in_frames = overlap;
        e.script_start_frame = start as i32;
        e.script_end_frame = end as i32;
        e.custom = custom;
        e.next = head;
    });
    with_channel_block(c, this, |t| {
        t.active_block_list = rec;
        t.num_active_blocks = t.num_active_blocks.wrapping_add(1);
    });
    rec
}

/// `void InSeq_SpanTrackNextKey(this)` (0x273140): step the next key on by its size (the first
/// halfword), or clear it after the last one.
pub fn in_seq_span_track_next_key(c: &mut Cpu, this: u32) {
    next_key::<ScriptChannelBlock>(c, this)
}

// --- List `list-n6-replay-replaycache-4`: event and ramp tracks, channels, the instance ctor. --

/// `InSeq_EventTrackStop` / `InSeq_RampTrackStop` / `InSeq_ChannelRelease`: the callees of the
/// destructors and of the channel release, called by address.
const IN_SEQ_EVENT_TRACK_STOP: u32 = 0x0027_32c8;
const IN_SEQ_RAMP_TRACK_STOP: u32 = 0x0027_3630;
#[cfg(test)]
const IN_SEQ_CHANNEL_RELEASE: u32 = 0x0027_3a00;
/// `InSeq_ChannelStop` (0x273dc0).
#[cfg(test)]
const IN_SEQ_CHANNEL_STOP: u32 = 0x0027_3dc0;
/// `InSeq_EventTrackFireKey` / `InSeq_EventTrackNextKey`, as `InSeq_EventTrackStart` calls them.
#[cfg(test)]
const IN_SEQ_EVENT_TRACK_FIRE_KEY: u32 = 0x0027_3418;
#[cfg(test)]
const IN_SEQ_EVENT_TRACK_NEXT_KEY: u32 = 0x0027_3468;

/// Event track: the element array, its count and the remembered event frame (guest offsets, for
/// the fixtures).
#[cfg(test)]
const EVENT_ELEMS: u32 = 0x1c;
#[cfg(test)]
const EVENT_COUNT: u32 = 0x20;
#[cfg(test)]
const EVENT_PENDING: u32 = 0x24;
/// Ramp track: the entry array and the active list head.
#[cfg(test)]
const RAMP_RECORDS: u32 = 0x1c;
#[cfg(test)]
const RAMP_ACTIVE: u32 = 0x20;

/// Entity ("channel"): the data block, the event argument and the entity comm object (guest
/// offsets, for the fixtures).
#[cfg(test)]
const CH_DATA: u32 = 0x4;
#[cfg(test)]
const CH_LISTENER: u32 = 0x8;
#[cfg(test)]
const CH_TABLE: u32 = 0x14;
#[cfg(test)]
const CH_LISTENER_A: u32 = 0x2c;
#[cfg(test)]
const CH_EVENT_ARG: u32 = 0x34;

/// `cScriptPlayerChannelObject* InSeq_RampTrack_ctor(this)` (0x2734a8): the vptr, every field
/// cleared; the channel is adopted here. Returns `this`.
pub fn in_seq_ramp_track_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(CHANNEL_VPTR), OBJECT_VTABLE);
    let t = adopt_channel_object(c, this);
    t.data = 0;
    t.owner = 0;
    t.header = 0;
    t.next_key = 0;
    t.next_key_index = 0;
    t.object_array = 0;
    t.active_object_list = 0;
    t.num_active_objects = 0;
    this
}

/// A track destructor: the class vtable back (the raw vptr), the track stopped, the object freed
/// when bit 0 of `flags` is set (`a1` still holds `flags` for both callees).
fn track_dtor(c: &mut Cpu, this: u32, vtable: u32, stop: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(CHANNEL_VPTR), vtable);
    gcall(c, stop, [this, flags])?;
    if flags & 1 != 0 {
        crate::replaycache_6::call_heap_delete(c, this)?;
    }
    Ok(())
}

/// `void InSeq_EventTrack_dtor(this, flags)` (0x2731b8).
pub fn inseq_event_track_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    track_dtor(c, this, EVENT_VTABLE, IN_SEQ_EVENT_TRACK_STOP, flags)
}

/// `void InSeq_RampTrack_dtor(this, flags)` (0x2734e0).
pub fn inseq_ramp_track_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    track_dtor(c, this, OBJECT_VTABLE, IN_SEQ_RAMP_TRACK_STOP, flags)
}

/// `void InSeq_EventTrackStop(this)` (0x2732c8): when the track has an owner, free the element
/// array to the owner's heap and clear the track.
pub fn in_seq_event_track_stop(c: &mut Cpu, this: u32) -> R<()> {
    let (owner, array) = read_channel_event(c, this, |t| (t.owner, t.event_array));
    if owner == 0 {
        return Ok(());
    }
    free_entries(c, owner, array)?;
    with_channel_event(c, this, |t| {
        t.event_frame = 0.0;
        t.data = 0;
        t.owner = 0;
        t.header = 0;
        t.next_key = 0;
        t.next_key_index = 0;
        t.event_array = 0;
        t.num_active_events = 0;
    });
    Ok(())
}

/// `void InSeq_RampTrackStop(this)` (0x273630): when the track has an owner, free the entry
/// array to the owner's heap and clear the track.
pub fn in_seq_ramp_track_stop(c: &mut Cpu, this: u32) -> R<()> {
    let (owner, array) = read_channel_object(c, this, |t| (t.owner, t.object_array));
    if owner == 0 {
        return Ok(());
    }
    free_entries(c, owner, array)?;
    with_channel_object(c, this, |t| {
        t.num_active_objects = 0;
        t.data = 0;
        t.owner = 0;
        t.header = 0;
        t.next_key = 0;
        t.next_key_index = 0;
        t.object_array = 0;
        t.active_object_list = 0;
    });
    Ok(())
}

/// `bool InSeq_EventTrackStart(this, data, owner, flags)` (0x273208): attach the event data
/// (`{ u16 count; u16 slots; records... }`, records `{ u16 size; u16 time; ... }` from
/// `data + 4`), allocate the element array (8 bytes per slot) from the owner's heap (the entries
/// are adopted there) and fire every record that starts at time 0 (bit 4 of `*flags` set for
/// each). True when the track has a next record afterwards. The register leftovers the compiled
/// body passes on are kept: `FireKey` leaves `a1 = key`, `a2 = this` for the `NextKey` call and
/// the next `FireKey`.
pub fn in_seq_event_track_start(
    c: &mut Cpu,
    this: u32,
    data: u32,
    owner: u32,
    flags: u32,
) -> R<u32> {
    with_channel_event(c, this, |t| {
        t.data = data;
        t.owner = owner;
        t.header = data;
    });
    if rd16(c, data) != 0 {
        let slots = rd16(c, data.wrapping_add(2));
        let heap = owner_heap(c, owner);
        let memory = call_a5_heap_alloc(c, heap, slots.wrapping_mul(EventEntry::SIZE))?;
        adopt_entries::<EventEntry>(c, memory, slots, EventEntry::SIZE);
        let base = with_channel_event(c, this, |t| {
            t.event_array = memory;
            t.next_key_index = 0;
            t.next_key = t.header.wrapping_add(4);
            t.header
        });
        let cursor = base.wrapping_add(4);
        if cursor != 0 && rd16(c, base.wrapping_add(6)) == 0 {
            loop {
                let f = rd32(c, flags);
                wr32(c, flags, f | 0x10);
                let key = read_channel_event(c, this, |t| t.next_key);
                call_event_track_fire_key(c, this, key)?;
                call_event_track_next_key(c, this)?;
                let key = with_channel_event(c, this, |t| {
                    t.event_frame = 0.0;
                    t.next_key
                });
                if key == 0 || rd16(c, key.wrapping_add(2)) != 0 {
                    break;
                }
            }
        }
    }
    Ok((read_channel_event(c, this, |t| t.next_key) != 0) as u32)
}

/// `int InSeq_EventTrackGetNextEventTime(this)` (0x2733e0): the next record's time (its
/// halfword at `+2`), -1 with no data, no records or no next record.
pub fn in_seq_event_track_get_next_event_time(c: &mut Cpu, this: u32) -> u32 {
    let (data, keys, cursor) = read_channel_event(c, this, |t| (t.data, t.header, t.next_key));
    if data == 0 || rd16(c, keys) == 0 || cursor == 0 {
        return u32::MAX;
    }
    rd16(c, cursor.wrapping_add(2))
}

/// `tEventEntry* InSeq_EventTrackFireKey(this, key)` (0x273418): store the key's value (word at
/// `+4`) as element `num_active_events` of the array (its payload pointer `key + 8` when the
/// key's first halfword is 9 or more, else 0) and count it. Returns the element.
pub fn in_seq_event_track_fire_key(c: &mut Cpu, this: u32, key: u32) -> u32 {
    let value = rd32(c, key.wrapping_add(4));
    let (index, elems) = read_channel_event(c, this, |t| (t.num_active_events, t.event_array));
    let slot = elems.wrapping_add((index as u32) << 3);
    let custom = if rd16(c, key) >= 9 {
        key.wrapping_add(8)
    } else {
        0
    };
    with_event_entry(c, slot, |e| {
        e.event_id = value as i32;
        e.custom = custom;
    });
    with_channel_event(c, this, |t| {
        t.num_active_events = t.num_active_events.wrapping_add(1)
    });
    slot
}

/// `void InSeq_EventTrackNextKey(this)` (0x273468): the key walk of the span track, over the
/// event records.
pub fn in_seq_event_track_next_key(c: &mut Cpu, this: u32) {
    next_key::<ScriptChannelEvent>(c, this)
}

/// `int InSeq_RampTrackGetNextEventTime(this)` (0x2737e0): the smallest end frame among the
/// active entries and the time of the next record to start (its halfword at `+4`); -1 when the
/// track has no data. Signed compares.
pub fn in_seq_ramp_track_get_next_event_time(c: &mut Cpu, this: u32) -> u32 {
    let (data, keys, mut active, cursor) = read_channel_object(c, this, |t| {
        (t.data, t.header, t.active_object_list, t.next_key)
    });
    if data == 0 || rd16(c, keys) == 0 {
        return u32::MAX;
    }
    let mut best: i32 = -1;
    while active != 0 {
        let (time, next) = read_object_entry(c, active, |e| (e.script_end_frame, e.next));
        if best < 0 || time < best {
            best = time;
        }
        active = next;
    }
    if cursor != 0 {
        let time = rd16(c, cursor.wrapping_add(4)) as i32;
        if best < 0 || time < best {
            best = time;
        }
    }
    best as u32
}

/// `tObjectEntry* InSeq_RampTrackActivateKey(this, key)` (0x273860): copy the key into entry
/// `id` of the track's array (the integer at key `+0xc` converted to the current object frame,
/// the rate at key `+0x10`, the payload pointer `key + 0x18` when the key's first halfword is
/// `0x19` or more) and link it at the head of the active list (one more active object). Returns
/// the entry.
pub fn in_seq_ramp_track_activate_key(c: &mut Cpu, this: u32, key: u32) -> u32 {
    let id = rd16(c, key.wrapping_add(2));
    let (base, head) = read_channel_object(c, this, |t| (t.object_array, t.active_object_list));
    let rec = base.wrapping_add(id.wrapping_mul(ObjectEntry::SIZE));
    let object = rd32(c, key.wrapping_add(8));
    let blend = rd32(c, key.wrapping_add(0x14));
    let frame = FpuF32::from_i32(rd32(c, key.wrapping_add(0xc)) as i32);
    let rate = rd32(c, key.wrapping_add(0x10));
    let start = rd16(c, key.wrapping_add(4));
    let end = rd16(c, key.wrapping_add(6));
    let custom = if rd16(c, key) >= 0x19 {
        key.wrapping_add(0x18)
    } else {
        0
    };
    with_object_entry(c, rec, |e| {
        e.object_id = object as i32;
        e.blend_in_frames = blend;
        e.curr_object_frame = field(frame);
        e.play_rate = f32::from_bits(rate);
        e.track_index = id as i32;
        e.script_start_frame = start as i32;
        e.script_end_frame = end as i32;
        e.custom = custom;
        e.next = head;
    });
    with_channel_object(c, this, |t| {
        t.active_object_list = rec;
        t.num_active_objects = t.num_active_objects.wrapping_add(1);
    });
    rec
}

/// `void InSeq_RampTrackNextKey(this)` (0x2738f8): the key walk of the span track, over the ramp
/// records.
pub fn in_seq_ramp_track_next_key(c: &mut Cpu, this: u32) {
    next_key::<ScriptChannelObject>(c, this)
}

/// `cScriptPlayerEntity* InSeq_Channel_ctor(this)` (0x273938): the fields `+4..=+0x2c` cleared
/// (an element of the entity array: adopted after the array's `new[]`). Returns `this`.
pub fn in_seq_channel_ctor(c: &mut Cpu, this: u32) -> u32 {
    with_script_player_entity(c, this, |e| {
        e.data = 0;
        e.owner = 0;
        e.user_data = 0;
        e.block_header = 0;
        e.variation_table = 0;
        e.curr_variation = 0;
        e.system_header = 0;
        e.header = 0;
        e.channel_players = 0;
        e.is_playing = 0;
        e.entity_comm = 0;
    });
    this
}

/// `void InSeq_Channel_dtor(this, flags)` (0x273970): release the channel, then delete it from
/// the heap when bit 0 of `flags` is set (`a1` still holds `flags` for both callees).
pub fn in_seq_channel_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    call_channel_release(c, this)?;
    if flags & 1 != 0 {
        crate::replaycache_6::call_heap_delete(c, this)?;
    }
    Ok(())
}

/// `int InSeq_ChannelSetup(this, data, owner)` (0x2739b8): bind the data block (also the block
/// header, its variation table at `data + 8`) and the owner, start at variation 0: its header
/// `data + *(data + 8)` and the custom header (0 for a first halfword below 9, else `header +
/// 8`). Returns the first word of the data.
pub fn in_seq_channel_setup(c: &mut Cpu, this: u32, data: u32, owner: u32) -> u32 {
    let delta = rd32(c, data.wrapping_add(8));
    let header = data.wrapping_add(delta);
    let custom = if rd16(c, header) < 9 {
        0
    } else {
        header.wrapping_add(8)
    };
    with_script_player_entity(c, this, |e| {
        e.data = data;
        e.block_header = data;
        e.owner = owner;
        e.variation_table = data.wrapping_add(8);
        e.curr_variation = 0;
        e.system_header = header;
        e.header = custom;
    });
    rd32(c, data)
}

/// `void InSeq_ChannelRelease(this)` (0x273a00): when data is bound, stop the channel and clear
/// its fields (`+4`..`+0x20`, `+0x30`, `+0x34`, `+0x38`).
pub fn in_seq_channel_release(c: &mut Cpu, this: u32) -> R<()> {
    if read_script_player_entity(c, this, |e| e.data) != 0 {
        call_a5_channel_stop(c, this)?;
        with_script_player_entity(c, this, |e| {
            e.waiting_play_exec = 0;
            e.data = 0;
            e.owner = 0;
            e.user_data = 0;
            e.block_header = 0;
            e.variation_table = 0;
            e.curr_variation = 0;
            e.system_header = 0;
            e.header = 0;
            e.setup_script_has_keys_left = 0;
            e.setup_script_initial_event_bits = 0;
        });
    }
    Ok(())
}

/// `void InSeq_ChannelSelectBlock(this, index)` (0x273a60): variation `index` of the table
/// (offsets from the data) becomes the current one: its header, and the custom header (0 for a
/// first halfword below 9, else `header + 8`).
pub fn in_seq_channel_select_block(c: &mut Cpu, this: u32, index: u32) {
    let (table, data) = read_script_player_entity(c, this, |e| (e.variation_table, e.data));
    let offset = rd32(c, table.wrapping_add(index << 2));
    let header = data.wrapping_add(offset);
    let custom = if rd16(c, header) < 9 {
        0
    } else {
        header.wrapping_add(8)
    };
    with_script_player_entity(c, this, |e| {
        e.curr_variation = index as i32;
        e.system_header = header;
        e.header = custom;
    });
}

/// Call a listener's virtual method: the vtable at `*listener` holds `{ i16 delta @ off; fn @
/// off + 4 }`; `this = listener + delta`, `a1 = entity`, `a2 = the id byte of the entity's
/// variation header`, `a3` as given.
fn call_listener(c: &mut Cpu, listener: u32, off: u32, channel: u32, a3: Option<u32>) -> R<u32> {
    let vtable = rd32(c, listener);
    let header = read_script_player_entity(c, channel, |e| e.system_header);
    let delta = c.lh(vtable.wrapping_add(off)) as u32;
    let target = rd32(c, vtable.wrapping_add(off + 4));
    let id = c.lbu(header.wrapping_add(3)) as u32;
    gcall(
        c,
        target,
        [
            listener.wrapping_add(delta),
            channel,
            id,
            a3.unwrap_or(target),
        ],
    )
}

/// `int InSeq_ChannelFlushEvents(this)` (0x273d20): tell the entity comm object to drop its
/// events (twice: its slot at vtable `+0x18` when the initial event bits are set, always its
/// slot at `+0x20`, both with `f12 = 0`), then clear the waiting flag, the keys-left flag and the
/// event bits. Returns the old keys-left flag.
pub fn in_seq_channel_flush_events(c: &mut Cpu, this: u32) -> R<u32> {
    let (listener, old, arg) = read_script_player_entity(c, this, |e| {
        (
            e.entity_comm,
            e.setup_script_has_keys_left,
            e.setup_script_initial_event_bits,
        )
    });
    if listener != 0 {
        if arg != 0 {
            c.f[12] = 0;
            call_listener(c, listener, 0x18, this, Some(arg as u32))?;
        }
        let (listener, arg) = read_script_player_entity(c, this, |e| {
            (e.entity_comm, e.setup_script_initial_event_bits)
        });
        c.f[12] = 0;
        c.f[13] = 0;
        call_listener(c, listener, 0x20, this, Some(arg as u32))?;
    }
    with_script_player_entity(c, this, |e| {
        e.waiting_play_exec = 0;
        e.setup_script_has_keys_left = 0;
        e.setup_script_initial_event_bits = 0;
    });
    Ok(old as u32)
}

/// `cInSeqCommEntity* InSeq_ChannelSetListener(this, listener)` (0x274240): the previous entity
/// comm object is told to let go (its vtable slot at `+0x10`, `a3` = the function), the new one
/// is stored and told to attach (slot at `+8`, `a3` = the function). Returns the previous one.
pub fn in_seq_channel_set_listener(c: &mut Cpu, this: u32, listener: u32) -> R<u32> {
    let old = read_script_player_entity(c, this, |e| e.entity_comm);
    if old != 0 {
        call_listener(c, old, 0x10, this, None)?;
    }
    with_script_player_entity(c, this, |e| e.entity_comm = listener);
    if listener != 0 {
        call_listener(c, listener, 0x8, this, None)?;
    }
    Ok(old)
}

/// `cScriptPlayerMain* InSeq_Instance_ctor(this)` (0x274518): id, script length and jump frame
/// `-1`, the play speed `1.0`, every other field zero (a node's player: the node is adopted after
/// the pool's `new[]`). Returns `this`.
pub fn in_seq_instance_ctor(c: &mut Cpu, this: u32) -> u32 {
    with_script_player(c, this, |p| {
        p.id = -1;
        p.data = 0;
        p.manager = 0;
        p.user_data = 0;
        p.system_header = 0;
        p.data_header = 0;
        p.entity_players = 0;
        p.loop_script = 0;
        p.play_state = 0;
        p.play_speed = 1.0;
        p.curr_frame = 0.0;
        p.num_paused = 0;
        p.script_length = -1;
        p.jump_frame = -1;
        p.num_steps = 0;
        p.entity_update_in_progress = 0;
        p.do_stop_in_entity_update = 0;
        p.preview_comm_interface = 0;
    });
    this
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

fn a_world_state_stream_reset(c: &mut Cpu) {
    adapt(c, e_world_state_stream_reset)
}

fn e_world_state_stream_reset(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        world_state_stream_reset(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_in_seq_heap_init(c: &mut Cpu) {
    adapt(c, e_in_seq_heap_init)
}

fn e_in_seq_heap_init(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b, d) = (a.w(0), a.w(1), a.w(2));
        in_seq_heap_init(c, a, b, d)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_in_seq_channel_get_track(c: &mut Cpu) {
    adapt(c, e_in_seq_channel_get_track)
}

fn e_in_seq_channel_get_track(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        in_seq_channel_get_track(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_in_seq_channel_get_length(c: &mut Cpu) {
    adapt(c, e_in_seq_channel_get_length)
}

fn e_in_seq_channel_get_length(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_channel_get_length(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_in_seq_channel_get_id(c: &mut Cpu) {
    adapt(c, e_in_seq_channel_get_id)
}

fn e_in_seq_channel_get_id(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_channel_get_id(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_is_paused(c: &mut Cpu) {
    adapt(c, e_is_paused)
}

fn e_is_paused(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        replay_is_paused(c, a) as u32
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_request_instant_replay(c: &mut Cpu) {
    adapt(c, e_request_instant_replay)
}

fn e_request_instant_replay(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        replay_request_instant_replay(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_empty_rider_hook(c: &mut Cpu) {
    replay_empty_rider_hook();
    ret(c);
}

adapter!(a_player_alloc_replay_cache, |c| {
    let a = arg(c, 0);
    player_alloc_replay_cache(c, a)
});
adapter!(a_player_free_replay_cache, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    player_free_replay_cache(c, a, b).map(|_| 0)
});
adapter!(a_alloc_snapshot, |c| {
    let a = arg(c, 0);
    replay_alloc_snapshot(c, a)
});
adapter!(a_seek_to_end, |c| {
    let a = arg(c, 0);
    replay_seek_to_end(c, a).map(|_| 0)
});
adapter!(a_prune_snapshots, |c| {
    let a = arg(c, 0);
    replay_prune_snapshots(c, a).map(|_| 0)
});
adapter!(a_check_instant_replay, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_check_instant_replay(c, a, b, d).map(|_| 0)
});
adapter!(a_end_instant_replay, |c| {
    let a = arg(c, 0);
    replay_end_instant_replay(c, a).map(|_| 0)
});
adapter!(a_open_menu, |c| {
    let a = arg(c, 0);
    replay_open_menu(c, a).map(|_| 0)
});
adapter!(a_find_rider_index, |c| {
    let a = arg(c, 0);
    replay_find_rider_index(c, a)
});
adapter!(a_on_rider_launch, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_on_rider_launch(c, a, b, d).map(|_| 0)
});
adapter!(a_on_rider_land, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_on_rider_land(c, a, b, d).map(|_| 0)
});
adapter!(a_on_rider_checkpoint, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_on_rider_checkpoint(c, a, b, d).map(|_| 0)
});

// Adapters of list `list-n6-replay-replaycache-2`.

/// An adapter for a function that makes no calls and returns nothing.
macro_rules! leaf_void {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            $call;
            ret($c);
        }
    };
}

fn a_count_highlights(c: &mut Cpu) {
    adapt(c, e_count_highlights)
}

fn e_count_highlights(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b, d) = (a.w(0), a.w(1), a.w(2));
        replay_count_highlights(c, a, b, d)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_get_max_highlights(c: &mut Cpu) {
    adapt(c, e_get_max_highlights)
}

fn e_get_max_highlights(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        replay_get_max_highlights(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_count_save_snapshots(c: &mut Cpu) {
    adapt(c, e_count_save_snapshots)
}

fn e_count_save_snapshots(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        replay_count_save_snapshots(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

leaf_void!(a_save_emit, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_save_emit(c, a, b, d)
});
leaf_void!(a_save_begin_snapshots, |c| {
    let a = arg(c, 0);
    replay_save_begin_snapshots(c, a)
});
leaf_void!(a_save_begin_caches, |c| {
    let a = arg(c, 0);
    replay_save_begin_caches(c, a)
});

adapter!(a_end_highlight, |c| {
    let (a, b, d, e) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    replay_end_highlight(c, a, b, d, e).map(|_| 0)
});
adapter!(a_cancel_highlight, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_cancel_highlight(c, a, b).map(|_| 0)
});
adapter!(a_clear_all_highlights, |c| {
    let a = arg(c, 0);
    replay_clear_all_highlights(c, a).map(|_| 0)
});
adapter!(a_begin_save, |c| {
    let a = arg(c, 0);
    replay_begin_save(c, a).map(|_| 0)
});
adapter!(a_alloc_save_buffers, |c| {
    let a = arg(c, 0);
    replay_alloc_save_buffers(c, a).map(|_| 0)
});
adapter!(a_free_save_buffers, |c| {
    let a = arg(c, 0);
    replay_free_save_buffers(c, a).map(|_| 0)
});
adapter!(a_flush_save_output, |c| {
    let a = arg(c, 0);
    replay_flush_save_output(c, a).map(|_| 0)
});
adapter!(a_save_build_header, |c| {
    let a = arg(c, 0);
    replay_save_build_header(c, a).map(|_| 0)
});
adapter!(a_save_write_header, |c| {
    let a = arg(c, 0);
    replay_save_write_header(c, a).map(|_| 0)
});
adapter!(a_save_compute_padding, |c| {
    let a = arg(c, 0);
    replay_save_compute_padding(c, a).map(|_| 0)
});
adapter!(a_save_write_padding, |c| {
    let a = arg(c, 0);
    replay_save_write_padding(c, a).map(|_| 0)
});
adapter!(a_save_write_footer, |c| {
    let a = arg(c, 0);
    replay_save_write_footer(c, a).map(|_| 0)
});
adapter!(a_replay_stream_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_stream_dtor(c, a, b)
});
adapter!(a_world_state_stream_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    world_state_stream_dtor(c, a, b)
});

// Adapters of list `list-n6-replay-replaycache-3`.

leaf_void!(a_in_seq_heap_free, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_heap_free(c, a, b)
});
leaf_void!(a_span_track_next_key, |c| {
    let a = arg(c, 0);
    in_seq_span_track_next_key(c, a)
});
fn a_curve_track_ctor(c: &mut Cpu) {
    adapt(c, e_curve_track_ctor)
}

fn e_curve_track_ctor(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_curve_track_ctor(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_span_track_ctor(c: &mut Cpu) {
    adapt(c, e_span_track_ctor)
}

fn e_span_track_ctor(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_span_track_ctor(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_event_track_ctor(c: &mut Cpu) {
    adapt(c, e_event_track_ctor)
}

fn e_event_track_ctor(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_event_track_ctor(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_span_track_get_next_event_time(c: &mut Cpu) {
    adapt(c, e_span_track_get_next_event_time)
}

fn e_span_track_get_next_event_time(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_span_track_get_next_event_time(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_span_track_activate_key(c: &mut Cpu) {
    adapt(c, e_span_track_activate_key)
}

fn e_span_track_activate_key(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        in_seq_span_track_activate_key(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

/// `float Math_EvalCubic(coeffs, f12 = t)`: the result in f0.
fn a_math_eval_cubic(c: &mut Cpu) {
    adapt(c, e_math_eval_cubic)
}

fn e_math_eval_cubic(c: &mut Cpu, a: &Args) -> Done {
    let coeffs = a.w(0);
    let t = a.f(0);
    Ok(Out::fpu(math_eval_cubic(c, coeffs, t)))
}

adapter!(a_highlight_slot_init, |c| {
    let a = arg(c, 0);
    replay_highlight_slot_init(c, a).map(|_| 0)
});
adapter!(a_curve_track_start, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    in_seq_curve_track_start(c, a, b, d)
});
adapter!(a_curve_track_update, |c| {
    let a = arg(c, 0);
    let t = crate::abi::farg(c, 0);
    in_seq_curve_track_update(c, a, t)
});
adapter!(a_in_seq_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_dtor(c, a, b).map(|_| 0)
});
adapter!(a_update_all, |c| {
    let a = arg(c, 0);
    in_seq_update_all(c, a).map(|_| 0)
});
adapter!(a_start_sequence, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_start_sequence(c, a, b)
});
adapter!(a_free_sequence, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_free_sequence(c, a, b).map(|_| 0)
});
adapter!(a_in_seq_play, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    in_seq_play(c, a, b, d).map(|_| 0)
});
adapter!(a_in_seq_stop, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_stop(c, a, b).map(|_| 0)
});
adapter!(a_span_track_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_span_track_dtor(c, a, b).map(|_| 0)
});
adapter!(a_span_track_start, |c| {
    let (a, b, d, e) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    in_seq_span_track_start(c, a, b, d, e)
});
adapter!(a_span_track_stop, |c| {
    let a = arg(c, 0);
    in_seq_span_track_stop(c, a).map(|_| 0)
});

// Adapters of list `list-n6-replay-replaycache-4`.

fn a_ramp_track_ctor(c: &mut Cpu) {
    adapt(c, e_ramp_track_ctor)
}

fn e_ramp_track_ctor(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_ramp_track_ctor(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_event_track_get_next_event_time(c: &mut Cpu) {
    adapt(c, e_event_track_get_next_event_time)
}

fn e_event_track_get_next_event_time(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_event_track_get_next_event_time(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_event_track_fire_key(c: &mut Cpu) {
    adapt(c, e_event_track_fire_key)
}

fn e_event_track_fire_key(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        in_seq_event_track_fire_key(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

leaf_void!(a_event_track_next_key, |c| {
    let a = arg(c, 0);
    in_seq_event_track_next_key(c, a)
});
fn a_ramp_track_get_next_event_time(c: &mut Cpu) {
    adapt(c, e_ramp_track_get_next_event_time)
}

fn e_ramp_track_get_next_event_time(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_ramp_track_get_next_event_time(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_ramp_track_activate_key(c: &mut Cpu) {
    adapt(c, e_ramp_track_activate_key)
}

fn e_ramp_track_activate_key(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        in_seq_ramp_track_activate_key(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

leaf_void!(a_ramp_track_next_key, |c| {
    let a = arg(c, 0);
    in_seq_ramp_track_next_key(c, a)
});
fn a_channel_ctor(c: &mut Cpu) {
    adapt(c, e_channel_ctor)
}

fn e_channel_ctor(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_channel_ctor(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_channel_setup(c: &mut Cpu) {
    adapt(c, e_channel_setup)
}

fn e_channel_setup(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b, d) = (a.w(0), a.w(1), a.w(2));
        in_seq_channel_setup(c, a, b, d)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

leaf_void!(a_channel_select_block, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_channel_select_block(c, a, b)
});
fn a_instance_ctor(c: &mut Cpu) {
    adapt(c, e_instance_ctor)
}

fn e_instance_ctor(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_instance_ctor(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

adapter!(a_event_track_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    inseq_event_track_dtor(c, a, b).map(|_| 0)
});
adapter!(a_ramp_track_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    inseq_ramp_track_dtor(c, a, b).map(|_| 0)
});
adapter!(a_event_track_start, |c| {
    let (a, b, d, e) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    in_seq_event_track_start(c, a, b, d, e)
});
adapter!(a_event_track_stop, |c| {
    let a = arg(c, 0);
    in_seq_event_track_stop(c, a).map(|_| 0)
});
adapter!(a_ramp_track_stop, |c| {
    let a = arg(c, 0);
    in_seq_ramp_track_stop(c, a).map(|_| 0)
});
adapter!(a_channel_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_channel_dtor(c, a, b).map(|_| 0)
});
adapter!(a_channel_release, |c| {
    let a = arg(c, 0);
    in_seq_channel_release(c, a).map(|_| 0)
});
adapter!(a_channel_flush_events, |c| {
    let a = arg(c, 0);
    in_seq_channel_flush_events(c, a)
});
adapter!(a_channel_set_listener, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_channel_set_listener(c, a, b)
});

// --- List `list-n6-replay-replaycache-5`: instances, channel updates, track updates. ----------
//
// An instance is a node's `ScriptPlayerMain` (typed, at the node's `+8`): the system header
// (entity count in its byte `+1`), the entity array (0x3c bytes each), the loop flag, the play
// state (`PLAY_*`: 0 stopped, 1 pending, 2 executing, 3 playing, 4 ending), speed, current
// frame, pause count, cached script length, jump frame, pending steps, the entity-update guard,
// the stop request and the preview comm object.
//
// Same rules as the earlier lists: every callee is a `gcall` by address. The float argument
// registers f12 and f13 are compared by the boundary oracle at every call, so the functions that
// have floats keep the values the old bodies leave in f12/f13 (and f14 for the callees that read
// it). The stale integer argument registers past a callee's declared arguments are not passed on.
// The event delivery inside the loops and the cycle charges are not reproduced. The typed
// objects are read again only after a callee that can change them.

use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::tick;

const IN_SEQ_INSTANCE_GET_LENGTH: u32 = 0x0027_4c70;
#[cfg(test)]
const IN_SEQ_INSTANCE_TICK: u32 = 0x0027_4de0;
#[cfg(test)]
const IN_SEQ_INSTANCE_RESTART: u32 = 0x0027_4810;
#[cfg(test)]
const IN_SEQ_INSTANCE_PAUSE: u32 = 0x0027_49e8;
const IN_SEQ_INSTANCE_GET_LISTENER: u32 = 0x0027_4d70;
const IN_SEQ_INSTANCE_ADVANCE: u32 = 0x0027_51a0;
const IN_SEQ_CHANNEL_START: u32 = 0x0027_3aa8;
const IN_SEQ_CHANNEL_FLUSH_EVENTS: u32 = 0x0027_3d20;
const IN_SEQ_CHANNEL_RESTART: u32 = 0x0027_3f68;
const IN_SEQ_CHANNEL_ADVANCE: u32 = 0x0027_4100;
const IN_SEQ_CHANNEL_UPDATE_TRACKS: u32 = 0x0027_43e8;
const IN_SEQ_RAMP_TRACK_ACTIVATE_KEY: u32 = 0x0027_3860;
const IN_SEQ_RAMP_TRACK_NEXT_KEY: u32 = 0x0027_38f8;
#[cfg(test)]
const REPLAY_HIGHLIGHT_SLOT_BEGIN: u32 = 0x0026_e6e0;

// The instance's guest offsets, for the fixtures.
#[cfg(test)]
const IS_LINK: u32 = 0x8;
#[cfg(test)]
const IS_HEADER: u32 = 0x10;
#[cfg(test)]
const IS_CHANNELS: u32 = 0x18;
#[cfg(test)]
const IS_LOOP: u32 = 0x1c;
#[cfg(test)]
const IS_STATE: u32 = 0x20;
#[cfg(test)]
const IS_SPEED: u32 = 0x24;
#[cfg(test)]
const IS_POS: u32 = 0x28;
#[cfg(test)]
const IS_PAUSES: u32 = 0x2c;
#[cfg(test)]
const IS_LENGTH: u32 = 0x30;
#[cfg(test)]
const IS_SEEK: u32 = 0x34;
#[cfg(test)]
const IS_STEPS: u32 = 0x38;
#[cfg(test)]
const IS_UPDATING: u32 = 0x3c;
#[cfg(test)]
const IS_STOP_REQUEST: u32 = 0x40;
#[cfg(test)]
const IS_LISTENER: u32 = 0x44;
/// An entity's playing flag.
#[cfg(test)]
const CH_PLAYING: u32 = 0x28;
/// An active ramp entry: end frame (an integer), current frame, rate, next.
#[cfg(test)]
const RN_END: u32 = 0x8;
#[cfg(test)]
const RN_VALUE: u32 = 0x10;
#[cfg(test)]
const RN_SPEED: u32 = 0x14;
#[cfg(test)]
const RN_NEXT: u32 = 0x20;
/// An active span entry: end frame (an integer) and next.
#[cfg(test)]
const SN_END: u32 = 0xc;
#[cfg(test)]
const SN_NEXT: u32 = 0x18;

/// `gcall` with f12 and f13 set (what the old body leaves there at the call).
fn gcall_ff(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>, f12: u32, f13: u32) -> R<u32> {
    c.f[12] = f12;
    c.f[13] = f13;
    gcall(c, f, a)
}

/// Call the listener's vtable slot at `off` (`{ i16 delta; i16; fn }`, `this = listener +
/// delta`) with the instance as the second argument.
fn listener_call(c: &mut Cpu, listener: u32, off: u32, inst: u32, f12: u32, f13: u32) -> R<u32> {
    let vtable = rd32(c, listener);
    let delta = c.lh(vtable.wrapping_add(off)) as u32;
    let target = rd32(c, vtable.wrapping_add(off + 4));
    gcall_ff(c, target, [listener.wrapping_add(delta), inst], f12, f13)
}

/// The instance's system header and entity array (read again after each callee: a channel call
/// can reach the script engine).
fn header_and_entities(c: &mut Cpu, this: u32) -> (u32, u32) {
    read_script_player(c, this, |p| (p.system_header, p.entity_players))
}

/// Call `f(entity)` for every entity of the instance, the count read again after each call.
fn each_channel(c: &mut Cpu, this: u32, f: u32, f12: u32, f13: u32) -> R<()> {
    let (mut header, mut base) = header_and_entities(c, this);
    if c.lbu(header.wrapping_add(1)) == 0 {
        return Ok(());
    }
    let (mut i, mut off) = (0u32, 0u32);
    loop {
        gcall_ff(c, f, [base.wrapping_add(off)], f12, f13)?;
        i += 1;
        off = off.wrapping_add(ScriptPlayerEntity::SIZE);
        (header, base) = header_and_entities(c, this);
        if i >= c.lbu(header.wrapping_add(1)) as u32 {
            return Ok(());
        }
    }
}

/// The entity-update guard (`mEntityUpdateInProgress`) around the channel calls.
fn set_updating(c: &mut Cpu, this: u32, on: i32) {
    with_script_player(c, this, |p| p.entity_update_in_progress = on);
}

/// `void InSeq_InstanceStart(inst, loop)` (0x274830): a stopped instance takes the loop flag and
/// becomes pending; a running one inside an entity update drops its stop request.
pub fn in_seq_instance_start(c: &mut Cpu, inst: u32, data: u32) {
    with_script_player(c, inst, |p| {
        if p.play_state == 0 {
            p.loop_script = data as i32;
            p.play_state = PLAY_PENDING;
        } else if p.entity_update_in_progress != 0 {
            p.do_stop_in_entity_update = 0;
        }
    });
}

/// `void InSeq_InstancePause(inst)` (0x2749e8): while running, one more pause.
pub fn in_seq_instance_pause(c: &mut Cpu, inst: u32) {
    with_script_player(c, inst, |p| {
        if p.play_state != 0 {
            p.num_paused = p.num_paused.wrapping_add(1);
        }
    });
}

/// `void InSeq_InstanceResume(inst)` (0x274a08): while running, one pause less, never below zero.
pub fn in_seq_instance_resume(c: &mut Cpu, inst: u32) {
    with_script_player(c, inst, |p| {
        if p.play_state != 0 {
            p.num_paused = p.num_paused.wrapping_sub(1).max(0);
        }
    });
}

/// `cScriptPlayerEntity* InSeq_InstanceGetChannel(this, index)` (0x274c20): entity `index` of the
/// instance's array.
pub fn in_seq_instance_get_channel(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let base = read_script_player(c, this, |p| p.entity_players);
    base.wrapping_add(index.wrapping_mul(ScriptPlayerEntity::SIZE))
}

/// `void* InSeq_GetHeaderExtra(h)` (0x274c38): the extra header at `+0xc` for format versions
/// from 13 on (the halfword at `+2`), else null.
pub fn in_seq_get_header_extra(c: &mut Cpu, h: u32) -> u32 {
    if rd16(c, h.wrapping_add(2)) < 0xd {
        0
    } else {
        h.wrapping_add(0xc)
    }
}

/// `cInSeqComm* InSeq_InstanceGetListener(this)` (0x274d70): the preview comm object when set,
/// else the manager's (`InSeq::comm_interface`).
pub fn in_seq_instance_get_listener(c: &mut Cpu, this: u32) -> u32 {
    let (cached, manager) = read_script_player(c, this, |p| (p.preview_comm_interface, p.manager));
    if cached != 0 {
        return cached;
    }
    read_in_seq(c, manager, |s| s.comm_interface)
}

/// `int InSeq_InstanceGetLength(this)` (0x274c70): the longest entity length, cached in
/// `script_length` (while running); a non-negative cache is returned as it is.
pub fn in_seq_instance_get_length(c: &mut Cpu, this: u32) -> R<u32> {
    let (cached, header, base, state) = read_script_player(c, this, |p| {
        (
            p.script_length,
            p.system_header,
            p.entity_players,
            p.play_state,
        )
    });
    if cached >= 0 {
        return Ok(cached as u32);
    }
    let mut best = 0u32;
    // `InSeq_ChannelGetLength` only reads: the header and the array stay as read.
    let count = c.lbu(header.wrapping_add(1)) as u32;
    for i in 0..count {
        let entity = base.wrapping_add(i.wrapping_mul(ScriptPlayerEntity::SIZE));
        let len = call_in_seq_channel_get_length(c, entity)?;
        if (best as i32) < (len as i32) {
            best = len;
        }
    }
    if state != 0 {
        with_script_player(c, this, |p| p.script_length = best as i32);
    }
    Ok(best)
}

/// `int InSeq_InstanceGetRemainingSteps(this)` (0x274d08): `(length - frame) / speed`,
/// truncated and rounded up. PS2 FPU arithmetic.
pub fn in_seq_instance_get_remaining_steps(c: &mut Cpu, this: u32) -> R<u32> {
    let len = call_a5_instance_get_length(c, this)?;
    let (pos, speed) = read_script_player(c, this, |p| (fpu(p.curr_frame), fpu(p.play_speed)));
    let x = (FpuF32::from_i32(len as i32) - pos).div(speed);
    let mut whole = FpuF32::from_i32(x.to_i32());
    if whole.lt(x) {
        whole = whole + FpuF32::ONE;
    }
    Ok(whole.to_i32() as u32)
}

/// The speeds [`script_speed_for_rate`] wrote: instance -> (its own speed, the speed written
/// for the tick).
struct ScriptSpeed {
    speed: u32,
    tick_speed: u32,
}

thread_local! {
    static SCRIPT_SPEEDS: std::cell::RefCell<std::collections::HashMap<u32, ScriptSpeed>> =
        Default::default();
}

/// Script time follows the tick rate: the per-tick advance of a sequence is authored in 60 Hz
/// frames, so above 60 the tick runs with `speed * 60 / rate` as the play speed. Returns the
/// instance's own speed and the one written, for [`script_speed_restore`]; `None` at 60, where
/// nothing changes. The instance's own speed is also kept here: if the tick unwinds the next
/// tick finds the written speed still in place and takes the kept one.
fn script_speed_for_rate(c: &mut Cpu, this: u32) -> Option<(u32, u32)> {
    let r = tick::rate(c);
    if r == 60 {
        return None;
    }
    let now = read_script_player(c, this, |p| p.play_speed.to_bits());
    let speed = SCRIPT_SPEEDS.with(|m| match m.borrow().get(&this) {
        Some(k) if k.tick_speed == now => k.speed,
        _ => now,
    });
    let tick_speed = (f32::from_bits(speed) * 60.0 / r as f32).to_bits();
    with_script_player(c, this, |p| p.play_speed = f32::from_bits(tick_speed));
    SCRIPT_SPEEDS.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 1024 {
            m.clear();
        }
        m.insert(this, ScriptSpeed { speed, tick_speed });
    });
    Some((speed, tick_speed))
}

/// After the tick: the instance's own speed back, unless the tick set a new one (a script
/// command).
fn script_speed_restore(c: &mut Cpu, this: u32, speed: u32, tick_speed: u32) {
    with_script_player(c, this, |p| {
        if p.play_speed.to_bits() == tick_speed {
            p.play_speed = f32::from_bits(speed);
        }
    });
    SCRIPT_SPEEDS.with(|m| m.borrow_mut().remove(&this));
}

/// `void InSeq_InstanceUpdate(this)` (0x274a30): apply a pending jump frame or step count, else
/// advance exactly one script frame; the pause count is kept across them and the instance paused
/// when the steps leave it empty.
///
/// Tick rate: the final one-frame tick runs with the speed scaled to the rate (see
/// [`script_speed_for_rate`]); nothing changes at 60.
pub fn in_seq_instance_update(c: &mut Cpu, this: u32) -> R<()> {
    let mut need_tick = true;
    let seek = with_script_player(c, this, |p| {
        let seek = p.jump_frame;
        if seek >= 0 {
            p.jump_frame = -1;
        }
        seek
    });
    if seek >= 0 {
        let len = call_a5_instance_get_length(c, this)?;
        let (saved, looping, state) = with_script_player(c, this, |p| {
            let r = (p.num_paused, p.loop_script, p.play_state);
            p.num_paused = 0;
            r
        });
        let mut target = seek as u32;
        if looping != 0 {
            target = crate::abi::div(c, target, len).1;
        }
        let target = FpuF32::from_i32(target as i32);
        if state == PLAY_PENDING {
            call_a5_instance_tick(c, this, c.f[12], c.f[13])?;
        }
        let pos = read_script_player(c, this, |p| fpu(p.curr_frame));
        if !target.eq_s(pos) {
            if target.lt(pos) {
                crate::replaycache_6::call_instance_stop(c, this)?;
                crate::replaycache_8::call_instance_restart(c, this)?;
                call_a5_instance_tick(c, this, c.f[12], c.f[13])?;
            }
            let (pos, speed) =
                read_script_player(c, this, |p| (fpu(p.curr_frame), fpu(p.play_speed)));
            let to_next = FpuF32::from_i32(pos.to_i32().wrapping_add(1)) - pos;
            if to_next.lt(FpuF32::ONE) {
                with_script_player(c, this, |p| p.play_speed = field(to_next));
                call_a5_instance_tick(c, this, c.f[12], c.f[13])?;
            }
            with_script_player(c, this, |p| p.play_speed = field(FpuF32::ONE));
            loop {
                let (state, pos) =
                    read_script_player(c, this, |p| (p.play_state, fpu(p.curr_frame)));
                if state == 0 || !pos.lt(target) {
                    with_script_player(c, this, |p| p.play_speed = field(speed));
                    break;
                }
                call_a5_instance_tick(c, this, c.f[12], c.f[13])?;
            }
        }
        with_script_player(c, this, |p| {
            if p.play_state != 0 {
                p.num_paused = saved;
            }
        });
        need_tick = false;
    }
    let steps = read_script_player(c, this, |p| p.num_steps);
    if steps != 0 {
        let (saved, playing) = with_script_player(c, this, |p| {
            let r = (p.num_paused, p.play_state);
            p.num_steps = 0;
            p.num_paused = 0;
            r
        });
        let budget;
        if playing != 0 {
            let mut left = steps as u32;
            loop {
                left = left.wrapping_sub(1);
                call_a5_instance_tick(c, this, c.f[12], c.f[13])?;
                let done = with_script_player(c, this, |p| {
                    if p.play_state == 0 {
                        Some(p.num_paused)
                    } else if left == 0 {
                        p.num_paused = saved;
                        Some(saved)
                    } else {
                        None
                    }
                });
                if let Some(b) = done {
                    budget = b;
                    break;
                }
            }
        } else {
            budget = read_script_player(c, this, |p| p.num_paused);
        }
        need_tick = false;
        if budget <= 0 {
            call_a5_instance_pause(c, this)?;
        }
    }
    if need_tick {
        let scaled = script_speed_for_rate(c, this);
        call_a5_instance_tick(c, this, c.f[12], c.f[13])?;
        if let Some((speed, tick_speed)) = scaled {
            script_speed_restore(c, this, speed, tick_speed);
        }
    }
    Ok(())
}

/// `int InSeq_InstanceAdvance(this, f12 = time, f13 = prev, f14 = speed)` (0x2751a0): store the
/// new current frame, decide whether the play head jumped (speed above 1, or the integer part of
/// the time moved), advance every entity (`InSeq_ChannelAdvance(entity, jump)` with `f12 = prev`,
/// `f13 = the current frame`, `f14 = speed`) and tell the listener (vtable `+0x10`: the frame and
/// the speed in f12/f13). Returns 1 when any entity changed.
pub fn in_seq_instance_advance(
    c: &mut Cpu,
    this: u32,
    time: FpuF32,
    prev: FpuF32,
    speed: FpuF32,
) -> R<u32> {
    let (mut header, mut base) = with_script_player(c, this, |p| {
        p.curr_frame = field(time);
        (p.system_header, p.entity_players)
    });
    let mut pos = time.0;
    let jump = if FpuF32::ONE.lt(speed) {
        true
    } else {
        let (now, before) = (time.to_i32(), prev.to_i32());
        !FpuF32::from_i32(now).eq_s(time) && now != before
    };
    let (mut f12, mut f13) = (time.0, prev.0);
    let mut changed = false;
    if c.lbu(header.wrapping_add(1)) != 0 {
        let (mut i, mut off) = (0u32, 0u32);
        loop {
            f12 = prev.0;
            f13 = pos;
            c.f[14] = speed.0;
            let r = gcall_ff(
                c,
                IN_SEQ_CHANNEL_ADVANCE,
                [base.wrapping_add(off), jump as u32],
                f12,
                f13,
            )?;
            changed = changed || r != 0;
            i += 1;
            off = off.wrapping_add(ScriptPlayerEntity::SIZE);
            (header, base, pos) = read_script_player(c, this, |p| {
                (p.system_header, p.entity_players, p.curr_frame.to_bits())
            });
            if i >= c.lbu(header.wrapping_add(1)) as u32 {
                break;
            }
        }
    }
    let listener = gcall_ff(c, IN_SEQ_INSTANCE_GET_LISTENER, [this], f12, f13)?;
    if listener != 0 {
        let now = read_script_player(c, this, |p| p.curr_frame.to_bits());
        listener_call(c, listener, 0x10, this, now, speed.0)?;
    }
    Ok(changed as u32)
}

/// `void InSeq_InstanceTick(this)` (0x274de0): one step of a running instance. Tells the
/// listener about the start (pending becomes executing), advances over the time left (playing
/// and ending, clamped to the length), or starts and flushes the entities (the other states),
/// then ends the sequence, loops it (restarting the entities and playing the overshoot) or
/// reports the end to the listener. The entity-update guard is set while the entities are
/// updated. The float registers f12/f13 are carried from call to call as the old body leaves
/// them.
pub fn in_seq_instance_tick(c: &mut Cpu, this: u32, f12: u32, f13: u32) -> R<()> {
    enum Tail {
        Exit,
        Stop,
        End {
            pos: FpuF32,
            speed: FpuF32,
            looping: i32,
        },
    }
    let (mut f12, mut f13) = (f12, f13);
    let (state, pauses) = read_script_player(c, this, |p| (p.play_state, p.num_paused));
    if state == 0 || pauses > 0 {
        return Ok(());
    }
    let listener = gcall_ff(c, IN_SEQ_INSTANCE_GET_LISTENER, [this], f12, f13)?;
    let (mut state, mut pauses) = read_script_player(c, this, |p| (p.play_state, p.num_paused));
    if state == PLAY_PENDING {
        with_script_player(c, this, |p| p.play_state = PLAY_EXECUTING);
        state = PLAY_EXECUTING;
        if listener != 0 {
            listener_call(c, listener, 8, this, f12, f13)?;
            (state, pauses) = read_script_player(c, this, |p| (p.play_state, p.num_paused));
        }
    }
    if pauses > 0 || state == 0 {
        return Ok(());
    }
    let len = gcall_ff(c, IN_SEQ_INSTANCE_GET_LENGTH, [this], f12, f13)?;
    let script_len = FpuF32::from_i32(len as i32);
    let (state, pos, speed) = read_script_player(c, this, |p| {
        (p.play_state, fpu(p.curr_frame), fpu(p.play_speed))
    });
    let mut rem = FpuF32::ZERO;
    let mut hit = false;
    let tail = 'tail: {
        if state == PLAY_ENDING && script_len.le(pos) {
            break 'tail Tail::Stop;
        }
        if (state as u32).wrapping_sub(PLAY_PLAYING as u32) < 2 {
            let mut limit = if state == PLAY_ENDING {
                script_len
            } else {
                pos + speed
            };
            let mut step = speed;
            if script_len.le(limit) {
                step = limit - pos;
                hit = true;
                limit = script_len;
                rem = speed - step;
            }
            f12 = limit.0;
            f13 = pos.0;
            set_updating(c, this, 1);
            c.f[14] = step.0;
            gcall_ff(c, IN_SEQ_INSTANCE_ADVANCE, [this], f12, f13)?;
            set_updating(c, this, 0);
        } else {
            if script_len.eq_s(FpuF32::ZERO) {
                hit = true;
            }
            set_updating(c, this, 1);
            each_channel(c, this, IN_SEQ_CHANNEL_START, f12, f13)?;
            each_channel(c, this, IN_SEQ_CHANNEL_FLUSH_EVENTS, f12, f13)?;
            with_script_player(c, this, |p| {
                p.entity_update_in_progress = 0;
                p.play_state = PLAY_PLAYING;
            });
            if listener != 0 {
                f12 = 0;
                f13 = 0;
                listener_call(c, listener, 0x10, this, f12, f13)?;
            }
        }
        let (stop, state, looping, pos, speed) = read_script_player(c, this, |p| {
            (
                p.do_stop_in_entity_update,
                p.play_state,
                p.loop_script,
                fpu(p.curr_frame),
                fpu(p.play_speed),
            )
        });
        if stop != 0 || state == PLAY_ENDING {
            break 'tail Tail::Stop;
        }
        if !hit || looping == 0 {
            break 'tail Tail::End {
                pos,
                speed,
                looping,
            };
        }
        // The end of a looping sequence: restart the entities and play the overshoot.
        each_channel(c, this, IN_SEQ_CHANNEL_RESTART, f12, f13)?;
        if script_len.lt(rem) {
            rem = rem - script_len;
            while script_len.lt(rem) {
                rem = rem - script_len;
            }
        }
        with_script_player(c, this, |p| p.curr_frame = 0.0);
        if !rem.eq_s(FpuF32::ZERO) {
            let pos = FpuF32::ZERO;
            f13 = pos.0;
            f12 = (pos + rem).0;
            set_updating(c, this, 1);
            c.f[14] = rem.0;
            gcall_ff(c, IN_SEQ_INSTANCE_ADVANCE, [this], f12, f13)?;
            set_updating(c, this, 0);
        }
        if read_script_player(c, this, |p| p.do_stop_in_entity_update) == 0 {
            Tail::Exit
        } else {
            Tail::Stop
        }
    };
    match tail {
        Tail::Exit => {}
        Tail::Stop => {
            gcall_ff(c, IN_SEQ_INSTANCE_STOP, [this], f12, f13)?;
        }
        Tail::End {
            pos,
            speed,
            looping,
        } => {
            if script_len.le(pos + speed) {
                let mut ends = true;
                if looping != 0 {
                    let keep = if listener != 0 {
                        listener_call(c, listener, 0x28, this, f12, f13)?
                    } else {
                        looping as u32
                    };
                    if read_script_player(c, this, |p| p.play_state) == 0 || keep != 0 {
                        ends = false;
                    }
                }
                if ends {
                    with_script_player(c, this, |p| p.play_state = PLAY_ENDING);
                    if listener != 0 {
                        listener_call(c, listener, 0x18, this, f12, f13)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// `void Replay_OnRiderWipeout(replay, key, data)` (0x2708f0): when the replay is idle, find the
/// rider's index and, when found, close its highlight (`Replay_EndHighlight(replay, index, data,
/// 0)`) and run the instant-replay check (`Replay_CheckInstantReplay(replay, data, 0)`).
pub fn replay_on_rider_wipeout(c: &mut Cpu, replay: u32, key: u32, data: u32) -> R<()> {
    if !replay_idle(c, replay, false) {
        return Ok(());
    }
    let index = call_find_rider_index(c, key)?;
    if (index as i32) >= 0 {
        call_end_highlight(c, replay, index, data, 0)?;
        call_check_instant_replay(c, replay, data, 0)?;
    }
    Ok(())
}

/// `void Replay_BeginHighlight(replay, slot, data)` (0x270b88): start the highlight in `slot`
/// (`+0x494 + slot * 0xb4`, with the newest snapshot; `HighlightSlot_Begin` copies 0xac bytes of
/// `data` into it) unless the replay is recording (the state word) or the slot is busy (its
/// frame). The old body leaves `a3` = `replay` for the callee.
pub fn replay_begin_highlight(c: &mut Cpu, replay: u32, slot: u32, data: u32) -> R<()> {
    if read_replay(c, replay, |r| r.state) != 0 {
        return Ok(());
    }
    let slot_ptr = replay.wrapping_add(
        slot.wrapping_mul(HIGHLIGHT_STRIDE)
            .wrapping_add(HIGHLIGHTS_AT),
    );
    if read_highlight(c, slot_ptr, |h| h.frame) != 0 {
        return Ok(());
    }
    let snapshot = read_frame_list(c, replay.wrapping_add(FRAME_LIST_AT), |l| l.head);
    crate::replay::call_highlight_slot_begin(c, slot_ptr, snapshot, data)?;
    Ok(())
}

/// `bool InSeq_RampTrackUpdate(this, flags*, f12 = t, f13 = dt)` (0x273698): active entries
/// whose end frame (an integer) has been reached are unlinked (flag 2); the others move their
/// current frame by `rate * dt`. Then every key due by `t` (`t - time >= 0`, time the halfword at
/// `+4`) activates its entry (flag 1), advanced by the time since the key. True while entries or
/// keys remain.
pub fn in_seq_ramp_track_update(
    c: &mut Cpu,
    this: u32,
    flags: u32,
    t: FpuF32,
    dt: FpuF32,
) -> R<u32> {
    let mut prev = 0u32;
    let (mut node, mut key) = read_channel_object(c, this, |t| (t.active_object_list, t.next_key));
    while node != 0 {
        let (end, next) = read_object_entry(c, node, |e| (e.script_end_frame, e.next));
        if !FpuF32::from_i32(end).le(t) {
            with_object_entry(c, node, |e| {
                e.curr_object_frame = field(fpu(e.curr_object_frame) + fpu(e.play_rate) * dt)
            });
            prev = node;
        } else {
            let w = rd32(c, flags) | 2;
            wr32(c, flags, w);
            if prev != 0 {
                with_object_entry(c, prev, |e| e.next = next);
                with_channel_object(c, this, |t| {
                    t.num_active_objects = t.num_active_objects.wrapping_sub(1)
                });
            } else {
                with_channel_object(c, this, |t| {
                    t.active_object_list = next;
                    t.num_active_objects = t.num_active_objects.wrapping_sub(1);
                });
            }
        }
        node = next;
    }
    while key != 0 {
        let start = FpuF32::from_i32(rd16(c, key.wrapping_add(4)) as i32);
        let since = t - start;
        if !FpuF32::ZERO.le(since) {
            break;
        }
        let w = rd32(c, flags) | 1;
        wr32(c, flags, w);
        let ramp = gcall_ff(c, IN_SEQ_RAMP_TRACK_ACTIVATE_KEY, [this, key], t.0, dt.0)?;
        with_object_entry(c, ramp, |e| {
            e.curr_object_frame = field(fpu(e.curr_object_frame) + since * fpu(e.play_rate))
        });
        gcall_ff(c, IN_SEQ_RAMP_TRACK_NEXT_KEY, [this], t.0, dt.0)?;
        key = read_channel_object(c, this, |t| t.next_key);
    }
    let active = read_channel_object(c, this, |t| t.active_object_list);
    Ok((active != 0 || key != 0) as u32)
}

/// `void* InSeq_HeapAlloc(heap, size)` (0x272308): first fit from the address-ordered free list
/// (`top_free_block`; the size rounded up to 4; a block is split when it leaves more than 16
/// bytes over). The typed objects left in the block handed out are forgotten. Returns the block's
/// data, or 8 when nothing fits (the compiled code adds 8 to a null block).
pub fn in_seq_heap_alloc(c: &mut Cpu, heap: u32, size: u32) -> u32 {
    let size = size.wrapping_add(3) & !3;
    let mut prev = 0u32;
    let mut node = read_script_heap(c, heap, |h| h.top_free_block);
    while node != 0 {
        let have = rd32(c, node);
        if have < size {
            prev = node;
            node = rd32(c, node.wrapping_add(HEAP_BLOCK_NEXT));
            continue;
        }
        let mut len = have;
        if size.wrapping_add(0x10) < have {
            let rest = node.wrapping_add(size).wrapping_add(8);
            wr32(c, rest, have.wrapping_sub(size).wrapping_sub(8));
            let next = rd32(c, node.wrapping_add(HEAP_BLOCK_NEXT));
            wr32(c, rest.wrapping_add(HEAP_BLOCK_NEXT), next);
            wr32(c, node.wrapping_add(HEAP_BLOCK_NEXT), rest);
            wr32(c, node, size);
            len = size;
        }
        let next = rd32(c, node.wrapping_add(HEAP_BLOCK_NEXT));
        if prev != 0 {
            wr32(c, prev.wrapping_add(HEAP_BLOCK_NEXT), next);
        } else {
            with_script_heap(c, heap, |h| h.top_free_block = next);
        }
        wr32(c, node.wrapping_add(HEAP_BLOCK_NEXT), 0);
        let p = node.wrapping_add(FREE_BLOCK_HEADER);
        c.forget_objects(p, len);
        return p;
    }
    FREE_BLOCK_HEADER
}

/// `bool InSeq_SpanTrackUpdate(this, flags*, f12 = time)` (0x272f28): retire the active entries
/// whose end frame (an integer) has been reached (unlink, flag 8, one active block less), then
/// activate and advance every key record whose time (the halfword at `+4`) has come (flag 4).
/// True while entries or a next record remain.
pub fn in_seq_span_track_update(c: &mut Cpu, this: u32, flags: u32, time: FpuF32) -> R<u32> {
    let mut prev = 0u32;
    let (mut node, mut key) = read_channel_block(c, this, |t| (t.active_block_list, t.next_key));
    while node != 0 {
        let (end, next) = read_block_entry(c, node, |e| (e.script_end_frame, e.next));
        if !FpuF32::from_i32(end).le(time) {
            prev = node;
        } else {
            let w = rd32(c, flags) | 8;
            wr32(c, flags, w);
            if prev != 0 {
                with_block_entry(c, prev, |e| e.next = next);
                with_channel_block(c, this, |t| {
                    t.num_active_blocks = t.num_active_blocks.wrapping_sub(1)
                });
            } else {
                with_channel_block(c, this, |t| {
                    t.active_block_list = next;
                    t.num_active_blocks = t.num_active_blocks.wrapping_sub(1);
                });
            }
        }
        node = next;
    }
    while key != 0 {
        let start = FpuF32::from_i32(rd16(c, key.wrapping_add(4)) as i32);
        if !FpuF32::ZERO.le(time - start) {
            break;
        }
        let w = rd32(c, flags) | 4;
        wr32(c, flags, w);
        c.f[12] = time.0;
        call_span_track_activate_key(c, this, key)?;
        c.f[12] = time.0;
        call_span_track_next_key(c, this)?;
        key = read_channel_block(c, this, |t| t.next_key);
    }
    let active = read_channel_block(c, this, |t| t.active_block_list);
    Ok((active != 0 || key != 0) as u32)
}

/// `bool InSeq_EventTrackUpdate(this, f12 = time, flags*)` (0x273330): fire every key (the next
/// key, its time the halfword at `+2`) that `time` has reached: flag 0x10, fire it, remember its
/// time as the event frame and move to the next key. The active count is cleared first unless
/// the remembered frame is `time`. True while keys remain.
pub fn in_seq_event_track_update(c: &mut Cpu, this: u32, time: FpuF32, flags: u32) -> R<u32> {
    let (pending, mut key) = read_channel_event(c, this, |t| (fpu(t.event_frame), t.next_key));
    if !pending.eq_s(time) {
        with_channel_event(c, this, |t| t.num_active_events = 0);
    }
    loop {
        if key == 0 {
            return Ok(0);
        }
        let at = FpuF32::from_i32(rd16(c, key.wrapping_add(2)) as i32);
        if time.lt(at) {
            return Ok(1);
        }
        let w = rd32(c, flags) | 0x10;
        wr32(c, flags, w);
        c.f[12] = time.0;
        call_event_track_fire_key(c, this, key)?;
        with_channel_event(c, this, |t| t.event_frame = field(at));
        c.f[12] = time.0;
        call_event_track_next_key(c, this)?;
        key = read_channel_event(c, this, |t| t.next_key);
    }
}

/// `void InSeq_ChannelStop(this)` (0x273dc0): when playing, tell the entity comm object (vtable
/// `+0x10`, with the variation header's id byte) and clear it; then for each of the header's
/// channels (its byte `+2`) stop the channel (vtable `+0x10`) and dispose of it by its kind
/// (vtable `+0x38`: 0 `InSeq_HeapDelete`, 1 to 3 the release slot `+0x50` with 3), free the
/// channel-pointer table to the owner's heap and clear the playing flag. With no channels only
/// the playing flag is cleared.
pub fn in_seq_channel_stop(c: &mut Cpu, this: u32) -> R<()> {
    let (playing, comm, header) =
        read_script_player_entity(c, this, |e| (e.is_playing, e.entity_comm, e.system_header));
    if playing == 0 {
        return Ok(());
    }
    if comm != 0 {
        let vtable = rd32(c, comm);
        let delta = c.lh(vtable.wrapping_add(0x10)) as u32;
        let target = rd32(c, vtable.wrapping_add(0x14));
        let id = c.lbu(header.wrapping_add(3)) as u32;
        gcall(c, target, [comm.wrapping_add(delta), this, id, target])?;
    }
    let header = with_script_player_entity(c, this, |e| {
        e.entity_comm = 0;
        e.system_header
    });
    if c.lbu(header.wrapping_add(2)) == 0 {
        with_script_player_entity(c, this, |e| e.is_playing = 0);
        return Ok(());
    }
    let mut i = 0u32;
    loop {
        let player_at = |c: &mut Cpu| {
            let table = read_script_player_entity(c, this, |e| e.channel_players);
            rd32(c, table.wrapping_add(i << 2))
        };
        // Stop it.
        let player = player_at(c);
        let vtable = rd32(c, player.wrapping_add(CHANNEL_VPTR));
        let delta = c.lh(vtable.wrapping_add(0x10)) as u32;
        let target = rd32(c, vtable.wrapping_add(0x14));
        gcall(c, target, [player.wrapping_add(delta)])?;
        // Ask its kind.
        let player = player_at(c);
        let vtable = rd32(c, player.wrapping_add(CHANNEL_VPTR));
        let delta = c.lh(vtable.wrapping_add(0x38)) as u32;
        let target = rd32(c, vtable.wrapping_add(0x3c));
        let kind = gcall(c, target, [player.wrapping_add(delta)])?;
        match kind {
            0 => {
                let player = player_at(c);
                crate::replaycache_6::call_heap_delete(c, player)?;
            }
            1..=3 => {
                let player = player_at(c);
                if player != 0 {
                    let vtable = rd32(c, player.wrapping_add(CHANNEL_VPTR));
                    let delta = c.lh(vtable.wrapping_add(0x50)) as u32;
                    let target = rd32(c, vtable.wrapping_add(0x54));
                    gcall(c, target, [player.wrapping_add(delta), 3])?;
                }
            }
            _ => {}
        }
        i += 1;
        let header = read_script_player_entity(c, this, |e| e.system_header);
        if i >= c.lbu(header.wrapping_add(2)) as u32 {
            break;
        }
    }
    let (owner, players) = read_script_player_entity(c, this, |e| (e.owner, e.channel_players));
    let heap = read_script_player(c, owner, |p| p.manager).wrapping_add(IN_SEQ_HEAP);
    call_in_seq_heap_free(c, heap, players)?;
    with_script_player_entity(c, this, |e| {
        e.channel_players = 0;
        e.is_playing = 0;
    });
    Ok(())
}

/// `bool InSeq_ChannelUpdateTracks(this, f12 = frame, f13 = dt)` (0x2743e8): update every channel
/// of the entity (vtable `+0x18`: `(channel + delta, &flags, channel)` with f12/f13), OR the
/// results and the flags together, and tell the entity comm object about the flags (vtable
/// `+0x18` when there are any) and the update (vtable `+0x20`, always). Returns whether any
/// channel reported progress. The channel updates do not touch the entity: it is read once
/// before them, and again after the first comm call.
pub fn in_seq_channel_update_tracks(c: &mut Cpu, this: u32, frame: FpuF32, dt: FpuF32) -> R<u32> {
    let mut changed = false;
    let mut flags_or = 0u32;
    let (mut header, table, mut comm) = read_script_player_entity(c, this, |e| {
        (e.system_header, e.channel_players, e.entity_comm)
    });
    let count = c.lbu(header.wrapping_add(2)) as u32;
    for i in 0..count {
        let track = rd32(c, table.wrapping_add(i << 2));
        let vtable = rd32(c, track.wrapping_add(CHANNEL_VPTR));
        let delta = c.lh(vtable.wrapping_add(0x18)) as u32;
        let target = rd32(c, vtable.wrapping_add(0x1c));
        // The flags word the channel's update fills: guest memory, read once after the call.
        let (r, flags) = lend(c, 0x10, |c, buf| -> R<(u32, u32)> {
            wr32(c, buf, 0);
            let r = gcall_ff(
                c,
                target,
                [track.wrapping_add(delta), buf, track],
                frame.0,
                dt.0,
            )?;
            Ok((r, rd32(c, buf)))
        })?;
        changed |= r != 0;
        flags_or |= flags;
    }
    if comm != 0 {
        if flags_or != 0 {
            let vtable = rd32(c, comm);
            let delta = c.lh(vtable.wrapping_add(0x18)) as u32;
            let target = rd32(c, vtable.wrapping_add(0x1c));
            let id = c.lbu(header.wrapping_add(3)) as u32;
            gcall_ff(
                c,
                target,
                [comm.wrapping_add(delta), this, id, flags_or],
                frame.0,
                dt.0,
            )?;
            (comm, header) =
                read_script_player_entity(c, this, |e| (e.entity_comm, e.system_header));
        }
        let vtable = rd32(c, comm);
        let id = c.lbu(header.wrapping_add(3)) as u32;
        let delta = c.lh(vtable.wrapping_add(0x20)) as u32;
        let target = rd32(c, vtable.wrapping_add(0x24));
        gcall_ff(
            c,
            target,
            [comm.wrapping_add(delta), this, id, flags_or],
            frame.0,
            dt.0,
        )?;
    }
    Ok(changed as u32)
}

/// `int InSeq_ChannelAdvance(this, jump, f12 = prev, f13 = time, f14 = speed)` (0x274100):
/// advance the entity to `time`. Not playing: 1. Without `jump` a single
/// `InSeq_ChannelUpdateTracks(this, time, speed)`. With `jump` it walks from `prev` to `time` in
/// steps that stop at the nearest key time any channel (vtable `+0x30`, a frame count, `-1` for
/// none) says lies ahead, stopping early when an update reports no progress. Returns the last
/// update's result.
pub fn in_seq_channel_advance(
    c: &mut Cpu,
    this: u32,
    jump: u32,
    prev: FpuF32,
    time: FpuF32,
    speed: FpuF32,
) -> R<u32> {
    if read_script_player_entity(c, this, |e| e.is_playing) == 0 {
        return Ok(1);
    }
    if jump == 0 {
        return gcall_ff(c, IN_SEQ_CHANNEL_UPDATE_TRACKS, [this], time.0, speed.0);
    }
    let (mut prev, mut f12, mut f13) = (prev, prev.0, speed.0);
    loop {
        let mut next = time;
        // The next-key getters only read; an update can reach the script engine.
        let (header, table) =
            read_script_player_entity(c, this, |e| (e.system_header, e.channel_players));
        let count = c.lbu(header.wrapping_add(2)) as u32;
        for i in 0..count {
            let player = rd32(c, table.wrapping_add(i << 2));
            let vtable = rd32(c, player.wrapping_add(CHANNEL_VPTR));
            let delta = c.lh(vtable.wrapping_add(0x30)) as u32;
            let target = rd32(c, vtable.wrapping_add(0x34));
            let got = gcall_ff(c, target, [player.wrapping_add(delta)], f12, f13)?;
            let at = FpuF32::from_i32(got as i32);
            if FpuF32::ZERO.le(at) && at.lt(next) {
                next = at;
            }
        }
        if next.eq_s(time) {
            return gcall_ff(
                c,
                IN_SEQ_CHANNEL_UPDATE_TRACKS,
                [this],
                time.0,
                (time - prev).0,
            );
        }
        let delta = next - prev;
        prev = next;
        f12 = next.0;
        f13 = delta.0;
        if gcall_ff(c, IN_SEQ_CHANNEL_UPDATE_TRACKS, [this], f12, f13)? == 0 {
            return Ok(0);
        }
    }
}

// Adapters of list `list-n6-replay-replaycache-5`.

leaf_void!(a5_instance_start, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_instance_start(c, a, b)
});
leaf_void!(a5_instance_pause, |c| {
    let a = arg(c, 0);
    in_seq_instance_pause(c, a)
});
leaf_void!(a5_instance_resume, |c| {
    let a = arg(c, 0);
    in_seq_instance_resume(c, a)
});
fn a5_instance_get_channel(c: &mut Cpu) {
    adapt(c, a5_instance_get_channel_entry)
}

fn a5_instance_get_channel_entry(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        in_seq_instance_get_channel(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a5_get_header_extra(c: &mut Cpu) {
    adapt(c, a5_get_header_extra_entry)
}

fn a5_get_header_extra_entry(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_get_header_extra(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a5_instance_get_listener(c: &mut Cpu) {
    adapt(c, a5_instance_get_listener_entry)
}

fn a5_instance_get_listener_entry(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_instance_get_listener(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a5_heap_alloc(c: &mut Cpu) {
    adapt(c, a5_heap_alloc_entry)
}

fn a5_heap_alloc_entry(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        in_seq_heap_alloc(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

adapter!(a5_instance_get_length, |c| {
    let a = arg(c, 0);
    in_seq_instance_get_length(c, a)
});
adapter!(a5_instance_get_remaining_steps, |c| {
    let a = arg(c, 0);
    in_seq_instance_get_remaining_steps(c, a)
});
adapter!(a5_instance_update, |c| {
    let a = arg(c, 0);
    in_seq_instance_update(c, a).map(|_| 0)
});
adapter!(a5_instance_advance, |c| {
    let a = arg(c, 0);
    let (time, prev, speed) = (
        crate::abi::farg(c, 0),
        crate::abi::farg(c, 1),
        crate::abi::farg(c, 2),
    );
    in_seq_instance_advance(c, a, time, prev, speed)
});
adapter!(a5_instance_tick, |c| {
    let (a, f12, f13) = (
        arg(c, 0),
        crate::abi::farg(c, 0).0,
        crate::abi::farg(c, 1).0,
    );
    in_seq_instance_tick(c, a, f12, f13).map(|_| 0)
});
adapter!(a5_on_rider_wipeout, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_on_rider_wipeout(c, a, b, d).map(|_| 0)
});
adapter!(a5_begin_highlight, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_begin_highlight(c, a, b, d).map(|_| 0)
});
adapter!(a5_ramp_track_update, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    let (t, dt) = (crate::abi::farg(c, 0), crate::abi::farg(c, 1));
    in_seq_ramp_track_update(c, a, b, t, dt)
});
adapter!(a5_span_track_update, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    let t = crate::abi::farg(c, 0);
    in_seq_span_track_update(c, a, b, t)
});
adapter!(a5_event_track_update, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    let t = crate::abi::farg(c, 0);
    in_seq_event_track_update(c, a, t, b)
});
adapter!(a5_channel_stop, |c| {
    let a = arg(c, 0);
    in_seq_channel_stop(c, a).map(|_| 0)
});
adapter!(a5_channel_update_tracks, |c| {
    let a = arg(c, 0);
    let (frame, dt) = (crate::abi::farg(c, 0), crate::abi::farg(c, 1));
    in_seq_channel_update_tracks(c, a, frame, dt)
});
adapter!(a5_channel_advance, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    let (prev, time, speed) = (
        crate::abi::farg(c, 0),
        crate::abi::farg(c, 1),
        crate::abi::farg(c, 2),
    );
    in_seq_channel_advance(c, a, b, prev, time, speed)
});

/// The replacements of this unit: (address, adapter, name).
/// WorldStateStream_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_state_stream_reset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d628;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_state_stream_reset)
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
            world_state_stream_reset(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Player_AllocReplayCache called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_player_alloc_replay_cache(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270070;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_player_alloc_replay_cache)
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
            player_alloc_replay_cache(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Player_FreeReplayCache called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_player_free_replay_cache(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002700d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_player_free_replay_cache)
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
            player_free_replay_cache(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_AllocSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_alloc_snapshot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270130;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_alloc_snapshot)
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
            replay_alloc_snapshot(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_IsPaused called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_paused(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270280;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_paused)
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
            replay_is_paused(c, a) as u32
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SeekToEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_seek_to_end(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_seek_to_end)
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
            replay_seek_to_end(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_PruneSnapshots called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_prune_snapshots(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270538;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_prune_snapshots)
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
            replay_prune_snapshots(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_CheckInstantReplay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_check_instant_replay(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002705b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_check_instant_replay)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            replay_check_instant_replay(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_RequestInstantReplay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_request_instant_replay(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270658;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_request_instant_replay)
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
            replay_request_instant_replay(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_EndInstantReplay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_end_instant_replay(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270670;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_end_instant_replay)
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
            replay_end_instant_replay(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_FindRiderIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_rider_index(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270730;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_rider_index)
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
            replay_find_rider_index(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_OnRiderLaunch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_rider_launch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002707e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_rider_launch)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            replay_on_rider_launch(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_OnRiderLand called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_rider_land(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270870;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_rider_land)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            replay_on_rider_land(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_OnRiderCheckpoint called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_rider_checkpoint(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270ab0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_rider_checkpoint)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            replay_on_rider_checkpoint(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_BeginHighlight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_begin_highlight(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270b88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_begin_highlight)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            replay_begin_highlight(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_CountHighlights called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_count_highlights(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270bd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_count_highlights)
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
        let v: u32 = {
            let (a, b, d) = (x0, x1, x2);
            replay_count_highlights(c, a, b, d)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_GetMaxHighlights called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_max_highlights(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270c40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_max_highlights)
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
            replay_get_max_highlights(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_EndHighlight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_end_highlight(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270ce8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_end_highlight)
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
            replay_end_highlight(c, a, b, d, e).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_CancelHighlight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cancel_highlight(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270de0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cancel_highlight)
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
            replay_cancel_highlight(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_ClearAllHighlights called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clear_all_highlights(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270e18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clear_all_highlights)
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
            replay_clear_all_highlights(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_AllocSaveBuffers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_alloc_save_buffers(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270f20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_alloc_save_buffers)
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
            replay_alloc_save_buffers(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_FlushSaveOutput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_flush_save_output(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270fc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_flush_save_output)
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
            replay_flush_save_output(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SaveEmit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_save_emit(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00271058;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_save_emit)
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
        {
            let (a, b, d) = (x0, x1, x2);
            replay_save_emit(c, a, b, d)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_CountSaveSnapshots called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_count_save_snapshots(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002712f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_count_save_snapshots)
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
            replay_count_save_snapshots(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_HighlightSlotInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_highlight_slot_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272288;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_highlight_slot_init)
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
            replay_highlight_slot_init(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_HeapInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_heap_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002722e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_heap_init)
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
        let v: u32 = {
            let (a, b, d) = (x0, x1, x2);
            in_seq_heap_init(c, a, b, d)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_HeapAlloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_heap_alloc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272308;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_heap_alloc)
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
            in_seq_heap_alloc(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_HeapFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_heap_free(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002723a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_heap_free)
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
        {
            let (a, b) = (x0, x1);
            in_seq_heap_free(c, a, b)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002728d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_dtor)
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
            in_seq_dtor(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_UpdateAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_all(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002728f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_all)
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
            in_seq_update_all(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_FreeSequence called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_sequence(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002729a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_sequence)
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
            in_seq_free_sequence(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_Play called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_play(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272ad0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_play)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            in_seq_play(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_stop(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272b58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_stop)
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
            in_seq_stop(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_SpanTrackActivateKey called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_span_track_activate_key(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002730c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_span_track_activate_key)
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
            in_seq_span_track_activate_key(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_SpanTrackNextKey called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_span_track_next_key(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_span_track_next_key)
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
        {
            let a = x0;
            in_seq_span_track_next_key(c, a)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_EventTrackFireKey called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_event_track_fire_key(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273418;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_event_track_fire_key)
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
            in_seq_event_track_fire_key(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_EventTrackNextKey called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_event_track_next_key(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273468;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_event_track_next_key)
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
        {
            let a = x0;
            in_seq_event_track_next_key(c, a)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_RampTrackActivateKey called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ramp_track_activate_key(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273860;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ramp_track_activate_key)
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
            in_seq_ramp_track_activate_key(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_RampTrackNextKey called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ramp_track_next_key(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002738f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ramp_track_next_key)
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
        {
            let a = x0;
            in_seq_ramp_track_next_key(c, a)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_Channel_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_ctor)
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
            in_seq_channel_ctor(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_Channel_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273970;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_dtor)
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
            in_seq_channel_dtor(c, a, b).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelRelease called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_release(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273a00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_release)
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
            in_seq_channel_release(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelSelectBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_select_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273a60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_select_block)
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
        {
            let (a, b) = (x0, x1);
            in_seq_channel_select_block(c, a, b)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelStop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_channel_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00273dc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_channel_stop)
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
            in_seq_channel_stop(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelSetListener called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_set_listener(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274240;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_set_listener)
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
            in_seq_channel_set_listener(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelGetTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_channel_get_track(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002742c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_channel_get_track)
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
            in_seq_channel_get_track(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelGetLength called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_channel_get_length(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274348;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_channel_get_length)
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
            in_seq_channel_get_length(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelGetId called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_channel_get_id(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002743c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_channel_get_id)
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
            in_seq_channel_get_id(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_Instance_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274518;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_ctor)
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
            in_seq_instance_ctor(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_start(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274830;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_start)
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
        {
            let (a, b) = (x0, x1);
            in_seq_instance_start(c, a, b)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstancePause called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_pause(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002749e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_pause)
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
        {
            let a = x0;
            in_seq_instance_pause(c, a)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceResume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_resume(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274a08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_resume)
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
        {
            let a = x0;
            in_seq_instance_resume(c, a)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceUpdate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274a30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_update)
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
            in_seq_instance_update(c, a).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceGetChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_get_channel(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274c20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_get_channel)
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
            in_seq_instance_get_channel(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_GetHeaderExtra called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_get_header_extra(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274c38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_get_header_extra)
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
            in_seq_get_header_extra(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceGetLength called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_get_length(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274c70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_get_length)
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
            in_seq_instance_get_length(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceGetListener called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_get_listener(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274d70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_get_listener)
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
            in_seq_instance_get_listener(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_EmptyRiderHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_empty_rider_hook(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002705a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_empty_rider_hook)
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
        replay_empty_rider_hook();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_OnRiderWipeout called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_on_rider_wipeout(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002708f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_on_rider_wipeout)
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
        let r: R<u32> = {
            let (a, b, d) = (x0, x1, x2);
            replay_on_rider_wipeout(c, a, b, d).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_StartSequence called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_sequence(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_sequence)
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
            in_seq_start_sequence(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelSetup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_setup(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002739b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_setup)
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
        let v: u32 = {
            let (a, b, d) = (x0, x1, x2);
            in_seq_channel_setup(c, a, b, d)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceGetRemainingSteps called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_get_remaining_steps(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274d08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_get_remaining_steps)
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
            in_seq_instance_get_remaining_steps(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceTick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_a5_instance_tick(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274de0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a5_instance_tick)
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
        let ra = c.g[RA][0];
        let r: R<u32> = {
            let (a, f12, f13) = (
                x0,
                ssx3_game_base::ps2f::FpuF32(f0).0,
                ssx3_game_base::ps2f::FpuF32(f1).0,
            );
            in_seq_instance_tick(c, a, f12, f13).map(|_| 0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_d628,
        a_world_state_stream_reset,
        "WorldStateStream_Reset",
    ),
    (0x0027_05a8, a_empty_rider_hook, "Replay_EmptyRiderHook"),
    (0x0027_22e0, a_in_seq_heap_init, "InSeq_HeapInit"),
    (
        0x0027_42c8,
        a_in_seq_channel_get_track,
        "InSeq_ChannelGetTrack",
    ),
    (
        0x0027_4348,
        a_in_seq_channel_get_length,
        "InSeq_ChannelGetLength",
    ),
    (0x0027_43c8, a_in_seq_channel_get_id, "InSeq_ChannelGetId"),
    (
        0x0027_0070,
        a_player_alloc_replay_cache,
        "Player_AllocReplayCache",
    ),
    (
        0x0027_00d8,
        a_player_free_replay_cache,
        "Player_FreeReplayCache",
    ),
    (0x0027_0130, a_alloc_snapshot, "Replay_AllocSnapshot"),
    (0x0027_0280, a_is_paused, "Replay_IsPaused"),
    (0x0027_0378, a_seek_to_end, "Replay_SeekToEnd"),
    (0x0027_0538, a_prune_snapshots, "Replay_PruneSnapshots"),
    (
        0x0027_05b0,
        a_check_instant_replay,
        "Replay_CheckInstantReplay",
    ),
    (
        0x0027_0658,
        a_request_instant_replay,
        "Replay_RequestInstantReplay",
    ),
    (0x0027_0670, a_end_instant_replay, "Replay_EndInstantReplay"),
    (0x0027_06b8, a_open_menu, "Replay_OpenMenu"),
    (0x0027_0730, a_find_rider_index, "Replay_FindRiderIndex"),
    (0x0027_07e0, a_on_rider_launch, "Replay_OnRiderLaunch"),
    (0x0027_0870, a_on_rider_land, "Replay_OnRiderLand"),
    (
        0x0027_0ab0,
        a_on_rider_checkpoint,
        "Replay_OnRiderCheckpoint",
    ),
    (0x0027_0bd8, a_count_highlights, "Replay_CountHighlights"),
    (0x0027_0c40, a_get_max_highlights, "Replay_GetMaxHighlights"),
    (0x0027_0ce8, a_end_highlight, "Replay_EndHighlight"),
    (0x0027_0de0, a_cancel_highlight, "Replay_CancelHighlight"),
    (
        0x0027_0e18,
        a_clear_all_highlights,
        "Replay_ClearAllHighlights",
    ),
    (0x0027_0e68, a_begin_save, "Replay_BeginSave"),
    (0x0027_0f20, a_alloc_save_buffers, "Replay_AllocSaveBuffers"),
    (0x0027_0f78, a_free_save_buffers, "Replay_FreeSaveBuffers"),
    (0x0027_0fc0, a_flush_save_output, "Replay_FlushSaveOutput"),
    (0x0027_1058, a_save_emit, "Replay_SaveEmit"),
    (0x0027_1228, a_save_build_header, "Replay_SaveBuildHeader"),
    (0x0027_12c0, a_save_write_header, "Replay_SaveWriteHeader"),
    (
        0x0027_12f8,
        a_count_save_snapshots,
        "Replay_CountSaveSnapshots",
    ),
    (
        0x0027_1348,
        a_save_begin_snapshots,
        "Replay_SaveBeginSnapshots",
    ),
    (0x0027_14e0, a_save_begin_caches, "Replay_SaveBeginCaches"),
    (
        0x0027_1620,
        a_save_compute_padding,
        "Replay_SaveComputePadding",
    ),
    (0x0027_1688, a_save_write_padding, "Replay_SaveWritePadding"),
    (0x0027_1708, a_save_write_footer, "Replay_SaveWriteFooter"),
    (0x0027_21d0, a_replay_stream_dtor, "ReplayStream_dtor"),
    (
        0x0027_2258,
        a_world_state_stream_dtor,
        "WorldStateStream_dtor",
    ),
    (
        0x0027_2288,
        a_highlight_slot_init,
        "Replay_HighlightSlotInit",
    ),
    (0x0027_23a8, a_in_seq_heap_free, "InSeq_HeapFree"),
    (0x0027_2570, a_math_eval_cubic, "Math_EvalCubic"),
    (0x0027_25b8, a_curve_track_ctor, "InSeq_CurveTrack_ctor"),
    (0x0027_25f0, a_curve_track_start, "InSeq_CurveTrackStart"),
    (0x0027_26a8, a_curve_track_update, "InSeq_CurveTrackUpdate"),
    (0x0027_28d0, a_in_seq_dtor, "InSeq_dtor"),
    (0x0027_28f8, a_update_all, "InSeq_UpdateAll"),
    (0x0027_2938, a_start_sequence, "InSeq_StartSequence"),
    (0x0027_29a8, a_free_sequence, "InSeq_FreeSequence"),
    (0x0027_2ad0, a_in_seq_play, "InSeq_Play"),
    (0x0027_2b58, a_in_seq_stop, "InSeq_Stop"),
    (0x0027_2d68, a_span_track_ctor, "InSeq_SpanTrack_ctor"),
    (0x0027_2da0, a_span_track_dtor, "InSeq_SpanTrack_dtor"),
    (0x0027_2df0, a_span_track_start, "InSeq_SpanTrackStart"),
    (0x0027_2ec0, a_span_track_stop, "InSeq_SpanTrackStop"),
    (
        0x0027_3040,
        a_span_track_get_next_event_time,
        "InSeq_SpanTrackGetNextEventTime",
    ),
    (
        0x0027_30c0,
        a_span_track_activate_key,
        "InSeq_SpanTrackActivateKey",
    ),
    (0x0027_3140, a_span_track_next_key, "InSeq_SpanTrackNextKey"),
    (0x0027_3180, a_event_track_ctor, "InSeq_EventTrack_ctor"),
    (0x0027_31b8, a_event_track_dtor, "InSeq_EventTrack_dtor"),
    (0x0027_3208, a_event_track_start, "InSeq_EventTrackStart"),
    (0x0027_32c8, a_event_track_stop, "InSeq_EventTrackStop"),
    (
        0x0027_33e0,
        a_event_track_get_next_event_time,
        "InSeq_EventTrackGetNextEventTime",
    ),
    (
        0x0027_3418,
        a_event_track_fire_key,
        "InSeq_EventTrackFireKey",
    ),
    (
        0x0027_3468,
        a_event_track_next_key,
        "InSeq_EventTrackNextKey",
    ),
    (0x0027_34a8, a_ramp_track_ctor, "InSeq_RampTrack_ctor"),
    (0x0027_34e0, a_ramp_track_dtor, "InSeq_RampTrack_dtor"),
    (0x0027_3630, a_ramp_track_stop, "InSeq_RampTrackStop"),
    (
        0x0027_37e0,
        a_ramp_track_get_next_event_time,
        "InSeq_RampTrackGetNextEventTime",
    ),
    (
        0x0027_3860,
        a_ramp_track_activate_key,
        "InSeq_RampTrackActivateKey",
    ),
    (0x0027_38f8, a_ramp_track_next_key, "InSeq_RampTrackNextKey"),
    (0x0027_3938, a_channel_ctor, "InSeq_Channel_ctor"),
    (0x0027_3970, a_channel_dtor, "InSeq_Channel_dtor"),
    (0x0027_39b8, a_channel_setup, "InSeq_ChannelSetup"),
    (0x0027_3a00, a_channel_release, "InSeq_ChannelRelease"),
    (
        0x0027_3a60,
        a_channel_select_block,
        "InSeq_ChannelSelectBlock",
    ),
    (
        0x0027_3d20,
        a_channel_flush_events,
        "InSeq_ChannelFlushEvents",
    ),
    (
        0x0027_4240,
        a_channel_set_listener,
        "InSeq_ChannelSetListener",
    ),
    (0x0027_4518, a_instance_ctor, "InSeq_Instance_ctor"),
    (0x0027_4830, a5_instance_start, "InSeq_InstanceStart"),
    (0x0027_49e8, a5_instance_pause, "InSeq_InstancePause"),
    (0x0027_4a08, a5_instance_resume, "InSeq_InstanceResume"),
    (0x0027_4a30, a5_instance_update, "InSeq_InstanceUpdate"),
    (
        0x0027_4c20,
        a5_instance_get_channel,
        "InSeq_InstanceGetChannel",
    ),
    (0x0027_4c38, a5_get_header_extra, "InSeq_GetHeaderExtra"),
    (
        0x0027_4c70,
        a5_instance_get_length,
        "InSeq_InstanceGetLength",
    ),
    (
        0x0027_4d08,
        a5_instance_get_remaining_steps,
        "InSeq_InstanceGetRemainingSteps",
    ),
    (
        0x0027_4d70,
        a5_instance_get_listener,
        "InSeq_InstanceGetListener",
    ),
    (0x0027_08f0, a5_on_rider_wipeout, "Replay_OnRiderWipeout"),
    (0x0027_0b88, a5_begin_highlight, "Replay_BeginHighlight"),
    (0x0027_3698, a5_ramp_track_update, "InSeq_RampTrackUpdate"),
    (0x0027_2308, a5_heap_alloc, "InSeq_HeapAlloc"),
    (0x0027_2f28, a5_span_track_update, "InSeq_SpanTrackUpdate"),
    (0x0027_3330, a5_event_track_update, "InSeq_EventTrackUpdate"),
    (0x0027_3dc0, a5_channel_stop, "InSeq_ChannelStop"),
    (0x0027_4100, a5_channel_advance, "InSeq_ChannelAdvance"),
    (
        0x0027_43e8,
        a5_channel_update_tracks,
        "InSeq_ChannelUpdateTracks",
    ),
    (0x0027_4de0, a5_instance_tick, "InSeq_InstanceTick"),
    (0x0027_51a0, a5_instance_advance, "InSeq_InstanceAdvance"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, hold_live, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::{InSeq, ScriptChannelSpline};
    use ssx3_game_base::race::{Rider, with_rider};
    use ssx3_game_base::replay::{Replay, ReplayFrame, ReplayFrameList, ReplayHighlight};

    const SEEDS: u32 = 200;
    /// Gate, call counter, the rider-index resolver's answer and where the wrappers store `v0`
    /// (this file's own words: the other files of the crate use `DATA + 0x7000` and `0x7800`).
    const GATE: u32 = DATA + 0x7c40;
    const MAGIC: u32 = 0x5d00_c3a7;
    const COUNTER: u32 = DATA + 0x7c44;
    const ANSWER: u32 = DATA + 0x7c48;
    const RES: u32 = DATA + 0x7c4c;
    /// The metrix `App_Something` is given (the comparison of the calls drops trailing arguments).
    const METRIX_ARG: u32 = DATA + 0x7c50;
    /// The id getter: a callee with no generated code, answered from the word at `a0 + 0x10`.
    const GETTER: u32 = 0x0000_4840;

    const REPLAY: u32 = DATA + 0x1000;
    const APP: u32 = DATA + 0x2000;
    const GAME: u32 = DATA + 0x2100;
    const WORLD: u32 = DATA + 0x2200;
    const RIDERS: u32 = DATA + 0x2400;
    const OBJECTS: u32 = DATA + 0x3000;
    const NODES: u32 = DATA + 0x5000;
    const PLAYER: u32 = DATA + 0x5400;
    const VTABLES: u32 = DATA + 0x6000;
    /// The node `SnapshotList_PopFront` answers and the one `Replay_FindSnapshot` answers.
    const POP_NODE: u32 = DATA + 0x5a00;
    const FIND_NODE: u32 = DATA + 0x5b00;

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

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// Zero or a random non-zero word.
    fn zero_or_word(r: &mut Rng) -> u32 {
        let w = r.next_u32() | 1;
        pick(r, &[0, w])
    }

    /// The id getter answers the word at `a0 + 0x10` (logged as a fake call first).
    fn miss(c: &mut Cpu, target: u32) {
        if target == GETTER {
            let a0 = c.g[A0][0] as u32;
            let id = c.bus.read32(a0.wrapping_add(0x10));
            fakes::fake_call(c, target);
            c.g[V0][0] = sx(id);
            return;
        }
        fakes::fake_call(c, target);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let map: fakes::MapFn = if entry == 0x0027_3208 {
            |c, r| {
                // FireKey reads this and key. NextKey reads only this.
                match r[0] as u32 {
                    IN_SEQ_EVENT_TRACK_FIRE_KEY => fakes::Map::As([r[0], r[1], r[2], 0, 0, 0, 0]),
                    IN_SEQ_EVENT_TRACK_NEXT_KEY => fakes::Map::As([r[0], r[1], 0, 0, 0, 0, 0]),
                    _ => fakes::kernel_map(c, r),
                }
            }
        } else if entry == 0x0027_2288 {
            // The typed clear of the stats replaces the old body's `EA_MemSet` call.
            |c, r| {
                if r[0] as u32 == EA_MEM_SET {
                    fakes::Map::Drop(0)
                } else {
                    fakes::kernel_map(c, r)
                }
            }
        } else {
            fakes::kernel_map
        };
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
                c.hooks.miss = miss;
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). ---------------------------------------------------------

    /// Answer from the call index, the target and the first argument only (the callers leave
    /// different stale values in the other registers).
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ (c.g[A0][0] as u32 as u64));
        if addr == APP_SOMETHING {
            put32(c, METRIX_ARG, c.g[A0][0] as u32);
        }
        if addr == REPLAY_END_PLAYBACK {
            // The caller has to read the metrix after the playback.
            with_rider(c, OBJECTS, |r| r.metrix = r.metrix.wrapping_add(0x40));
        }
        let v0 = match addr {
            REPLAY_FIND_RIDER_INDEX => c.bus.read32(ANSWER),
            SNAPSHOT_LIST_POP_FRONT => POP_NODE,
            REPLAY_FIND_SNAPSHOT => FIND_NODE,
            _ => DATA + 0x10000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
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
        (fk_new, PV_NEW, OPERATOR_NEW_TAGGED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cache_ctor, PV_CACHE_CTOR, REPLAY_CACHE_CTOR, ssx3_ee::s07::OVERRIDE_0026D0A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cache_dtor, PV_CACHE_DTOR, REPLAY_CACHE_DTOR, ssx3_ee::s07::OVERRIDE_0026D0E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_recycle, PV_RECYCLE, REPLAY_RECYCLE_OLDEST_SNAPSHOT, ssx3_ee::s07::OVERRIDE_002701A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_pop_front, PV_POP_FRONT, SNAPSHOT_LIST_POP_FRONT, ssx3_ee::s07::OVERRIDE_0026E670, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_snapshot, PV_FIND_SNAPSHOT, REPLAY_FIND_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026E448, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_run_list_seek, PV_RUN_LIST_SEEK, RUN_LIST_SEEK, ssx3_ee::s07::OVERRIDE_0026D4D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_free_snapshot, PV_FREE_SNAPSHOT, REPLAY_FREE_SNAPSHOT, ssx3_ee::s07::OVERRIDE_00270238, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_request_instant, PV_REQUEST_INSTANT, REPLAY_REQUEST_INSTANT_REPLAY, ssx3_ee::s07::OVERRIDE_00270658, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_end_playback, PV_END_PLAYBACK, REPLAY_END_PLAYBACK, ssx3_ee::s07::OVERRIDE_0026F980, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_app_something, PV_APP_SOMETHING, APP_SOMETHING, ssx3_ee::s00::OVERRIDE_001173B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_state, PV_SET_STATE, REPLAY_SET_STATE, ssx3_ee::s07::OVERRIDE_0026F4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_rider, PV_FIND_RIDER, REPLAY_FIND_RIDER_INDEX, ssx3_ee::s07::OVERRIDE_00270730, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_begin_highlight, PV_BEGIN_HIGHLIGHT, REPLAY_BEGIN_HIGHLIGHT, ssx3_ee::s07::OVERRIDE_00270B88, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_empty_hook, PV_EMPTY_HOOK, REPLAY_EMPTY_RIDER_HOOK, ssx3_ee::s07::OVERRIDE_002705A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_end_highlight, PV_END_HIGHLIGHT, REPLAY_END_HIGHLIGHT, ssx3_ee::s07::OVERRIDE_00270CE8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_check_instant, PV_CHECK_INSTANT, REPLAY_CHECK_INSTANT_REPLAY, ssx3_ee::s07::OVERRIDE_002705B0, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            put32(c, at + 4 * w, r.next_u32());
        }
    }

    /// `SSXApp` -> game -> world with `count` riders (four are laid out); each rider's object
    /// holds an id part whose vtable's getter slot has a delta and `GETTER`, and the id the
    /// getter answers (the word at `id_part + delta + 0x10`) is `ids[i]`.
    fn world_with(c: &mut Cpu, r: &mut Rng, count: u32, ids: &[u32; 4]) {
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_WORLD, WORLD);
        put32(c, WORLD + WORLD_RIDER_COUNT, count);
        for i in 0..4u32 {
            let rider = RIDERS + 0x40 * i;
            let object = OBJECTS + 0x800 * i;
            let id_part = object + OBJECT_ID_PART;
            let vtable = VTABLES + 0x40 * i;
            let delta = pick(r, &[0, 8, 0xffff_fff8]);
            put32(c, WORLD + WORLD_RIDERS + 4 * i, rider);
            put32(c, rider + RIDER_OBJECT, object);
            put32(c, id_part, vtable);
            c.bus.write16(vtable + ID_GETTER_SLOT, delta as u16);
            put32(c, vtable + ID_GETTER_SLOT + 4, GETTER);
            put32(
                c,
                id_part.wrapping_add(delta).wrapping_add(0x10),
                ids[i as usize],
            );
            // The rider's metrix, for `Replay_EndInstantReplay`.
            let metrix = r.next_u32();
            with_rider(c, object, |r| r.metrix = metrix);
        }
    }

    /// On odd seeds, the riders' `_vb$6cRider` words (`+0x18`) typed, as in a race, with their
    /// blocks made wrong (after every raw write of the fixture).
    fn adopt_rider_links(c: &mut Cpu, seed: u32) {
        if seed % 2 == 1 {
            for i in 0..4u32 {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                    c,
                    RIDERS + 0x40 * i + RIDER_OBJECT,
                );
            }
        }
    }

    /// A small range so ids repeat (the first match wins) and a wanted id is found.
    fn ids(r: &mut Rng) -> [u32; 4] {
        [
            r.next_u32() % 5,
            r.next_u32() % 5,
            r.next_u32() % 5,
            r.next_u32() % 5,
        ]
    }

    // --- Tests. ----------------------------------------------------------------------------------

    /// Random stream contents; the reset writes every field it owns.
    #[test]
    fn world_state_stream_reset_boundary() {
        store_v0!(t, a_world_state_stream_reset);
        run(t, 0x0026_d628, 40, &|c, r, _| {
            fill(c, r, REPLAY, 16);
            maybe_stale::<ReplayFrame>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn replay_empty_rider_hook_boundary() {
        run(a_empty_rider_hook, 0x0027_05a8, 8, &|c, r, _| {
            fill(c, r, REPLAY, 8);
            let data = r.next_u32();
            args(c, &[REPLAY, data]);
        });
    }

    /// A heap and a block at distinct places and the block at the heap itself (the tail read
    /// back through the writes); sizes small, large and wrapping.
    #[test]
    fn in_seq_heap_init_boundary() {
        store_v0!(t, a_in_seq_heap_init);
        run(t, 0x0027_22e0, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x20);
            let heap = REPLAY;
            let data = pick(r, &[REPLAY + 0x40, REPLAY + 0x80, heap, REPLAY + 0x10]);
            let word = r.next_u32() & !3;
            let size = pick(r, &[0, 8, 0x100, 0xffff_fff0, word]);
            // The `InSeq` around the heap typed, unless the buffer lies over it.
            if data >= REPLAY + 0x40 {
                maybe_stale::<InSeq>(c, r, heap - IN_SEQ_HEAP);
            }
            args(c, &[heap, data, size]);
        });
    }

    #[test]
    fn in_seq_channel_get_track_boundary() {
        store_v0!(t, a_in_seq_channel_get_track);
        run(t, 0x0027_42c8, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x40);
            put32(c, REPLAY + CH_TRACK_TABLE, REPLAY + 0x80);
            let index = pick(r, &[0, 1, 2, 5, 15, 0x4000_0001, 0xffff_ffff]);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY, index]);
        });
    }

    #[test]
    fn in_seq_channel_get_length_boundary() {
        store_v0!(t, a_in_seq_channel_get_length);
        run(t, 0x0027_4348, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x40);
            put32(c, REPLAY + CH_TRACK, REPLAY + 0x80);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn in_seq_channel_get_id_boundary() {
        store_v0!(t, a_in_seq_channel_get_id);
        run(t, 0x0027_43c8, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x40);
            put32(c, REPLAY + CH_TRACK, REPLAY + 0x80);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Both slots empty, the first taken, the second taken, both taken.
    #[test]
    fn player_alloc_replay_cache_boundary() {
        store_v0!(t, a_player_alloc_replay_cache);
        run(t, 0x0027_0070, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, PLAYER + R_CACHES - 0x10, 0x10);
            let (s0, s1) = (zero_or_word(r), zero_or_word(r));
            put32(c, PLAYER + R_CACHES, s0);
            put32(c, PLAYER + R_CACHES + 4, s1);
            maybe_stale::<Replay>(c, r, PLAYER);
            args(c, &[PLAYER]);
        });
    }

    /// No cache; the cache in slot 0, in slot 1, in both, in neither (another pointer); slots
    /// empty. (A destructor that unwinds is not reachable with the fakes.)
    #[test]
    fn player_free_replay_cache_boundary() {
        run(
            a_player_free_replay_cache,
            0x0027_00d8,
            SEEDS,
            &|c, r, _| {
                arm(c);
                let a = r.next_u32() | 1;
                let b = r.next_u32() | 1;
                let s0 = pick(r, &[0, a, b]);
                let s1 = pick(r, &[0, a, b, s0]);
                put32(c, PLAYER + R_CACHES, s0);
                put32(c, PLAYER + R_CACHES + 4, s1);
                let cache = pick(r, &[0, a, b, a ^ 8]);
                maybe_stale::<Replay>(c, r, PLAYER);
                args(c, &[PLAYER, cache]);
            },
        );
    }

    /// A free list with a positive, zero and negative count (the recycle call or not), a node
    /// with random contents.
    #[test]
    fn replay_alloc_snapshot_boundary() {
        store_v0!(t, a_alloc_snapshot);
        run(t, 0x0027_0130, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, REPLAY + 0x3b0, 0x10);
            fill(c, r, POP_NODE, 0x20);
            let count = pick(r, &[0, 1, 7, 0xffff_fffb, 0x8000_0000]);
            put32(c, REPLAY + R_FREE_COUNT, count);
            maybe_stale::<ReplayFrameList>(c, r, REPLAY + FREE_FRAME_LIST_AT);
            maybe_stale::<ReplayFrame>(c, r, POP_NODE);
            args(c, &[REPLAY]);
        });
    }

    /// Every state (0..0x14 and big ones; the table comes from the image), the counters equal,
    /// ordered both ways and wrapping, `+0x604` zero and not.
    #[test]
    fn replay_is_paused_boundary() {
        store_v0!(t, a_is_paused);
        run(t, 0x0027_0280, 1000, &|c, r, _| {
            elf_image(c);
            fill(c, r, REPLAY, 0x20);
            let small = [0, 1, 0xffff_ffff, 5, 0x8000_0000];
            let (s0, s1, s2) = (
                r.next_u32() % 0x14,
                r.next_u32() % 0x14,
                r.next_u32() % 0x14,
            );
            let state = pick(r, &[s0, s1, s2, 0x10, 0xffff_ffff, 0x8000_0004]);
            put32(c, REPLAY + R_STATE, state);
            let (record, playback) = (pick(r, &small), pick(r, &small));
            put32(c, REPLAY + R_RECORD_TICK, record);
            put32(c, REPLAY + R_PLAYBACK_TICK, playback);
            let word = r.next_u32();
            let next_frame = pick(r, &[0, 0, 1, word]);
            put32(c, REPLAY + R_NEXT_FRAME, next_frame);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Cache slots empty / set; the found snapshot's position random.
    #[test]
    fn replay_seek_to_end_boundary() {
        run(a_seek_to_end, 0x0027_0378, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, REPLAY + 0x470, 0x20);
            fill(c, r, FIND_NODE, 0x20);
            let (s0, s1) = (zero_or_word(r), zero_or_word(r));
            put32(c, REPLAY + R_CACHES, s0);
            put32(c, REPLAY + R_CACHES + 4, s1);
            maybe_stale::<Replay>(c, r, REPLAY);
            maybe_stale::<ReplayFrame>(c, r, FIND_NODE);
            args(c, &[REPLAY]);
        });
    }

    /// No list; lists of one to five nodes with keep marks mostly zero (freed) and sometimes
    /// set in each of the three places (kept).
    #[test]
    fn replay_prune_snapshots_boundary() {
        run(a_prune_snapshots, 0x0027_0538, SEEDS, &|c, r, _| {
            arm(c);
            let n = r.next_u32() % 6;
            put32(c, REPLAY + R_LIVE_LIST, if n == 0 { 0 } else { NODES });
            for i in 0..n {
                let node = NODES + 0x40 * i;
                fill(c, r, node, 16);
                put32(c, node + N_KEEP_HALF, 0);
                if r.next_u32() % 4 == 0 {
                    c.bus.write16(node + N_KEEP_HALF, (r.next_u32() | 1) as u16);
                }
                if r.next_u32() % 4 == 0 {
                    c.bus.write8(node + N_KEEP_A, (r.next_u32() | 1) as u8);
                }
                if r.next_u32() % 4 == 0 {
                    c.bus.write8(node + N_KEEP_B, (r.next_u32() | 1) as u8);
                }
                let next = if i + 1 < n { NODES + 0x40 * (i + 1) } else { 0 };
                put32(c, node + N_NEXT, next);
            }
            maybe_stale::<ReplayFrameList>(c, r, REPLAY + FRAME_LIST_AT);
            for i in 0..n {
                maybe_stale::<ReplayFrame>(c, r, NODES + 0x40 * i);
            }
            args(c, &[REPLAY]);
        });
    }

    /// Nothing pending; one rider or not exactly one; the elapsed time around 1000 (both sides
    /// of it, exactly 1000, wrapping), `alt` set and not.
    #[test]
    fn replay_check_instant_replay_boundary() {
        run(a_check_instant_replay, 0x0027_05b0, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, REPLAY + 0x3d0, 0x8);
            fill(c, r, REPLAY + 0x470, 0x8);
            let i = ids(r);
            let count = pick(r, &[1, 1, 1, 0, 2, 0xffff_ffff]);
            world_with(c, r, count, &i);
            let pending = pick(r, &[0, 1, 1, 1, 7]);
            put32(c, REPLAY + R_INSTANT_PENDING, pending);
            let start = r.next_u32();
            let delta = pick(r, &[999, 1000, 1001, 0, 0xffff_fffb, 0x8000_0000, 5000]);
            let data = OBJECTS;
            put32(c, data + 0xa4, start.wrapping_add(delta));
            put32(c, data + 0x9c, start.wrapping_add(delta));
            put32(c, REPLAY + R_START, start);
            put32(c, REPLAY + R_START_ALT, start);
            let alt = pick(r, &[0, 1, 2]);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY, data, alt]);
        });
    }

    #[test]
    fn replay_request_instant_replay_boundary() {
        store_v0!(t, a_request_instant_replay);
        run(t, 0x0027_0658, 40, &|c, r, _| {
            fill(c, r, REPLAY + 0x600, 0x10);
            let running = pick(r, &[0, 0, 1, 9]);
            put32(c, REPLAY + R_INSTANT_REPLAY, running);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// An instant replay running or not; the rider is live.
    #[test]
    fn replay_end_instant_replay_boundary() {
        run(a_end_instant_replay, 0x0027_0670, SEEDS, &|c, r, seed| {
            arm(c);
            let i = ids(r);
            world_with(c, r, 2, &i);
            adopt_rider_links(c, seed);
            let running = pick(r, &[0, 1, 5]);
            put32(c, REPLAY + R_INSTANT_REPLAY, running);
            hold_live::<Rider>(c, OBJECTS);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Auto replay set; the state 9 or not (0..12); both free.
    #[test]
    fn replay_open_menu_boundary() {
        run(a_open_menu, 0x0027_06b8, SEEDS, &|c, r, _| {
            arm(c);
            let auto = pick(r, &[0, 0, 1, 3]);
            let state = pick(r, &[9, 9, 0, 1, 12, 0xffff_ffff]);
            put32(c, REPLAY + R_AUTO_REPLAY, auto);
            put32(c, REPLAY + R_STATE, state);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Zero to four riders (and a negative count), every id wanted: found early, found late
    /// (duplicates: the first wins), absent.
    #[test]
    fn replay_find_rider_index_boundary() {
        store_v0!(t, a_find_rider_index);
        run(t, 0x0027_0730, SEEDS, &|c, r, seed| {
            arm(c);
            let i = ids(r);
            let count = pick(r, &[0, 1, 2, 3, 4, 4, 0xffff_ffff]);
            world_with(c, r, count, &i);
            adopt_rider_links(c, seed);
            let want = r.next_u32() % 7;
            args(c, &[want]);
        });
    }

    /// The busy flags and the resolver's answer; `errors` keeps the two flags only the launch
    /// and the checkpoint test (`+0x610`, `+0x60c`) clear, and sets them to noise otherwise (the
    /// land must ignore them).
    fn busy_fixture(c: &mut Cpu, r: &mut Rng, errors: bool) {
        fill(c, r, REPLAY + 0x600, 0x10);
        for off in [R_AUTO_REPLAY, R_INSTANT_REPLAY, R_STATE] {
            put32(c, REPLAY + off, 0);
        }
        for off in [R_REPLAY_ERROR, R_END_REPLAY] {
            let noise = r.next_u32();
            put32(c, REPLAY + off, if errors { 0 } else { noise });
        }
        // Mostly idle; each flag set now and then.
        let which = r.next_u32() % 12;
        let flags = [
            R_AUTO_REPLAY,
            R_INSTANT_REPLAY,
            R_REPLAY_ERROR,
            R_END_REPLAY,
            R_STATE,
        ];
        if let Some(&off) = flags.get(which as usize) {
            let word = r.next_u32() | 1;
            put32(c, REPLAY + off, word);
        }
        let answer = pick(r, &[0xffff_ffff, 0, 1, 3, 0x8000_0000, 0x7fff_ffff]);
        put32(c, ANSWER, answer);
    }

    /// The busy flags (each of the five places set in turn, or none), the index answer -1, 0, a
    /// positive one.
    #[test]
    fn replay_on_rider_launch_boundary() {
        run(a_on_rider_launch, 0x0027_07e0, SEEDS, &|c, r, _| {
            arm(c);
            busy_fixture(c, r, true);
            let (id, data) = (r.next_u32(), r.next_u32());
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY, id, data]);
        });
    }

    #[test]
    fn replay_on_rider_land_boundary() {
        run(a_on_rider_land, 0x0027_0870, SEEDS, &|c, r, _| {
            arm(c);
            busy_fixture(c, r, false);
            let (id, data) = (r.next_u32(), r.next_u32());
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY, id, data]);
        });
    }

    /// The busy flags, the index (-1, in range, large), the bit (negative, in range, out of
    /// range, already set or not), the live tail snapshot.
    #[test]
    fn replay_on_rider_checkpoint_boundary() {
        run(a_on_rider_checkpoint, 0x0027_0ab0, SEEDS * 2, &|c, r, _| {
            arm(c);
            fill(c, r, REPLAY + R_CHECKPOINT_MASKS, 4);
            busy_fixture(c, r, true);
            let answer = pick(r, &[0xffff_ffff, 0, 1, 3, 7, 33]);
            put32(c, ANSWER, answer);
            let count = pick(r, &[0, 4, 8, 32, 0xffff_ffff]);
            put32(c, REPLAY + R_BIT_COUNT, count);
            put32(c, REPLAY + R_LIVE_TAIL, NODES);
            fill(c, r, NODES, 16);
            let bit = pick(r, &[0xffff_ffff, 0, 1, 3, 7, 8, 31, 0x8000_0000]);
            let id = r.next_u32();
            // The rider index stays inside the two riders on the typed seeds (a raw word past them is
            // the old raw access).
            if answer <= 1 || answer as i32 == -1 {
                maybe_stale::<Replay>(c, r, REPLAY);
            }
            maybe_stale::<ReplayFrameList>(c, r, REPLAY + FRAME_LIST_AT);
            maybe_stale::<ReplayFrame>(c, r, NODES);
            args(c, &[REPLAY, id, bit]);
        });
    }

    // --- List `list-n6-replay-replaycache-2`: fake callees (gated by `GATE2`). -------------------

    const GATE2: u32 = DATA + 0x7c80;
    const COUNTER2: u32 = DATA + 0x7c84;
    /// The answers a fixture forces: the slot score, the highlight count, the maximum and the
    /// weakest node.
    const ANSWERS2: u32 = DATA + 0x7c90;
    /// The save buffers and the bytes `Replay_SaveEmit` sums.
    const SAVE_HEADER_BUF: u32 = DATA + 0x8000;
    const SAVE_BYTES: u32 = DATA + 0x9000;
    const SAVE_DST: u32 = DATA + 0xa000;

    /// Answer from the call index, the target and the first argument only; the answers a fixture
    /// forces come from `ANSWERS2`.
    fn fake_answer2(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER2);
        c.bus.write32(COUNTER2, n + 1);
        // `BELibrary_GetInstance` takes no argument: `a0` is whatever the caller left there.
        let a0 = if addr == BELIBRARY_GET_INSTANCE {
            0
        } else {
            c.g[A0][0] as u32 as u64
        };
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ a0);
        let forced = match addr {
            HIGHLIGHT_SLOT_SCORE => Some(0),
            REPLAY_COUNT_HIGHLIGHTS => Some(1),
            REPLAY_GET_MAX_HIGHLIGHTS => Some(2),
            REPLAY_FIND_WEAKEST_HIGHLIGHT => Some(3),
            _ => None,
        };
        let v0 = match forced {
            Some(k) => c.bus.read32(ANSWERS2 + 4 * k),
            None => DATA + 0x10000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes2 {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE2) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer2(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm2(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE2, MAGIC);
            }
        };
    }

    gate_fakes2! {
        (g2_slot_detach, P2_SLOT_DETACH, HIGHLIGHT_SLOT_DETACH, ssx3_ee::s07::OVERRIDE_0026E7F8, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_slot_clear, P2_SLOT_CLEAR, HIGHLIGHT_SLOT_CLEAR, ssx3_ee::s07::OVERRIDE_0026E800, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_slot_score, P2_SLOT_SCORE, HIGHLIGHT_SLOT_SCORE, ssx3_ee::s07::OVERRIDE_0026E838, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_count_highlights, P2_COUNT_HIGHLIGHTS, REPLAY_COUNT_HIGHLIGHTS, ssx3_ee::s07::OVERRIDE_00270BD8, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_get_max, P2_GET_MAX, REPLAY_GET_MAX_HIGHLIGHTS, ssx3_ee::s07::OVERRIDE_00270C40, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_find_weakest, P2_FIND_WEAKEST, REPLAY_FIND_WEAKEST_HIGHLIGHT, ssx3_ee::s07::OVERRIDE_00270C58, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_alloc_save, P2_ALLOC_SAVE, REPLAY_ALLOC_SAVE_BUFFERS, ssx3_ee::s07::OVERRIDE_00270F20, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_save_emit, P2_SAVE_EMIT, REPLAY_SAVE_EMIT, ssx3_ee::s07::OVERRIDE_00271058, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_count_save, P2_COUNT_SAVE, REPLAY_COUNT_SAVE_SNAPSHOTS, ssx3_ee::s07::OVERRIDE_002712F8, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_sync_words, P2_SYNC_WORDS, AI_GET_SYNC_WORDS, ssx3_ee::s00::OVERRIDE_0012BAF0, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_belibrary, P2_BELIBRARY, BELIBRARY_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_save_size, P2_SAVE_SIZE, BELIBRARY_GET_SAVE_DATA_SIZE, ssx3_ee::s01::OVERRIDE_0014E048, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_new_tagged, P2_NEW_TAGGED, OPERATOR_NEW_TAGGED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_new_named, P2_NEW_NAMED, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_delete, P2_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_mem_free, P2_MEM_FREE, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_mem_set, P2_MEM_SET, EA_MEM_SET, ssx3_ee::s14::OVERRIDE_003E6448, ssx3_game_base::difftest::fakes::deleted_body),
        (g2_mem_copy, P2_MEM_COPY, EA_MEM_COPY, ssx3_ee::s14::OVERRIDE_003E6574, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// A chain of `len` snapshot nodes at `NODES` (spacing 0x100, random contents, next pointers
    /// at `+0x14`); the first node, or 0 for an empty chain.
    fn chain(c: &mut Cpu, r: &mut Rng, len: u32) -> u32 {
        for i in 0..len {
            let node = NODES + 0x100 * i;
            fill(c, r, node, 0x40);
            let next = if i + 1 < len { node + 0x100 } else { 0 };
            put32(c, node + N_NEXT, next);
        }
        if len == 0 { 0 } else { NODES }
    }

    // --- List `list-n6-replay-replaycache-2`: tests. -------------------------------------------

    /// Chains of 0..=5 nodes with random masks (bit set or clear for the slot) and values (both
    /// signs and zero); slot 0..=9 (and 31: the shift leaves nothing), `positive` zero or not.
    #[test]
    fn replay_count_highlights_boundary() {
        store_v0!(t, a_count_highlights);
        run(t, 0x0027_0bd8, SEEDS * 2, &|c, r, _| {
            fill(c, r, REPLAY + 0x3a0, 0x10);
            let len = r.next_u32() % 6;
            let head = chain(c, r, len);
            put32(c, REPLAY + R_LIVE_LIST, head);
            // Make the masks and values hit often: small values around zero.
            for i in 0..len {
                let node = NODES + 0x100 * i;
                let value = r.next_u32() % 3;
                for slot in 0..8u32 {
                    let v = pick(r, &[0, 5, 0xffff_fffb, value, 0x8000_0000]);
                    put32(c, node + N_VALUES + 4 * slot, v);
                }
            }
            let slot = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 31]);
            let positive = pick(r, &[0, 1, 5, 0xffff_ffff]);
            maybe_stale::<ReplayFrameList>(c, r, REPLAY + FRAME_LIST_AT);
            // A slot past the two riders reads the raw word.
            if slot < 2 {
                for i in 0..len {
                    maybe_stale::<ReplayFrame>(c, r, NODES + 0x100 * i);
                }
            }
            args(c, &[REPLAY, slot, positive]);
        });
    }

    #[test]
    fn replay_get_max_highlights_boundary() {
        store_v0!(t, a_get_max_highlights);
        run(t, 0x0027_0c40, 40, &|c, r, _| {
            fill(c, r, REPLAY, 8);
            let positive = pick(r, &[0, 1, 0x8000_0000, 0xffff_ffff]);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY, positive]);
        });
    }

    /// The slot's node (none, one), the score (zero: clear; non-zero), the count against the
    /// maximum (below: nothing; equal and above, also negative: evict the weakest node, its bit
    /// byte random), slots 0..=2.
    #[test]
    fn replay_end_highlight_boundary() {
        run(a_end_highlight, 0x0027_0ce8, SEEDS * 3, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY, 0x1c0);
            fill(c, r, NODES, 0x80);
            let w = r.next_u32() | 1;
            for s in 0..3u32 {
                let node = pick(r, &[0, w, w, w]);
                put32(c, REPLAY + R_SLOT_NODE + SLOT_SIZE * s, node);
            }
            let score = pick(r, &[0, 1, w]);
            put32(c, ANSWERS2, score);
            let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, ANSWERS2 + 4, count);
            let max = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            put32(c, ANSWERS2 + 8, max);
            let weakest = pick(r, &[NODES, NODES + 0x40, NODES + 0x80]);
            put32(c, ANSWERS2 + 12, weakest);
            let slot = r.next_u32() % 3;
            let data = r.next_u32();
            let mode = pick(r, &[0, 1, 2, 0xffff_ffff]);
            maybe_stale::<Replay>(c, r, REPLAY);
            if slot < 2 {
                maybe_stale::<ReplayHighlight>(c, r, REPLAY + HIGHLIGHTS_AT + SLOT_SIZE * slot);
            }
            for at in [NODES, NODES + 0x40, NODES + 0x80] {
                maybe_stale::<ReplayFrame>(c, r, at);
            }
            args(c, &[REPLAY, slot, data, mode]);
        });
    }

    /// State zero and not, slots 0..=2.
    #[test]
    fn replay_cancel_highlight_boundary() {
        run(a_cancel_highlight, 0x0027_0de0, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY, 0x1c0);
            let state = zero_or_word(r);
            put32(c, REPLAY + R_STATE, state);
            let slot = r.next_u32() % 3;
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY, slot]);
        });
    }

    /// State zero (both slots cleared) and not.
    #[test]
    fn replay_clear_all_highlights_boundary() {
        run(a_clear_all_highlights, 0x0027_0e18, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY, 0x1c0);
            let state = zero_or_word(r);
            put32(c, REPLAY + R_STATE, state);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Random writer fields: every one of them is reset.
    #[test]
    fn replay_begin_save_boundary() {
        run(a_begin_save, 0x0027_0e68, 40, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY + 0x630, 0x20);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// The two allocations (answered by the fakes) land in `+0x63c` and `+0x640`.
    #[test]
    fn replay_alloc_save_buffers_boundary() {
        run(a_alloc_save_buffers, 0x0027_0f20, 40, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY + 0x630, 0x20);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// The header buffer set and not (the free is skipped).
    #[test]
    fn replay_free_save_buffers_boundary() {
        run(a_free_save_buffers, 0x0027_0f78, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY + 0x630, 0x20);
            let header = zero_or_word(r);
            put32(c, REPLAY + SV_HEADER, header);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// No source, no bytes left (zero, negative), a full block, little space (the copy is cut by
    /// the space), more space than bytes (cut by the bytes), a block already over full.
    #[test]
    fn replay_flush_save_output_boundary() {
        run(a_flush_save_output, 0x0027_0fc0, SEEDS * 2, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY + 0x630, 0x20);
            let src = pick(r, &[0, SAVE_BYTES, SAVE_BYTES, SAVE_BYTES]);
            put32(c, REPLAY + SV_SRC, src);
            let left = pick(r, &[0xffff_fff0, 0, 1, 0x20, 0x3000, 0x5000]);
            put32(c, REPLAY + SV_LEFT, left);
            let used = pick(r, &[0, 0x10, 0x3ff0, 0x4000, 0x4010, 0x1000, 0x2fe0]);
            put32(c, REPLAY + SV_USED, used);
            put32(c, REPLAY + SV_DST, SAVE_DST);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Sizes zero, negative, one, small and a few hundred (bytes of both signs, summed signed),
    /// a data pointer inside the buffer.
    #[test]
    fn replay_save_emit_boundary() {
        run(a_save_emit, 0x0027_1058, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY + 0x630, 0x20);
            fill(c, r, SAVE_BYTES, 0x100);
            let data = pick(r, &[SAVE_BYTES, SAVE_BYTES + 3, SAVE_BYTES + 0x40]);
            let size = pick(r, &[0, 1, 7, 40, 0x100, 0x1f3, 0xffff_fff0, 0x8000_0000]);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY, data, size]);
        });
    }

    /// A world with 0..=4 riders; random counters.
    #[test]
    fn replay_save_build_header_boundary() {
        run(a_save_build_header, 0x0027_1228, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY, 0x1c0);
            fill(c, r, SAVE_HEADER_BUF, 0x20);
            let count = r.next_u32() % 5;
            let riders = ids(r);
            world_with(c, r, count, &riders);
            put32(c, REPLAY + SV_HEADER, SAVE_HEADER_BUF);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn replay_save_write_header_boundary() {
        run(a_save_write_header, 0x0027_12c0, 40, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY + 0x630, 0x20);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Chains of 0..=5 nodes; the skipped node one of the chain (first, middle, last), past
    /// its end, or none.
    #[test]
    fn replay_count_save_snapshots_boundary() {
        store_v0!(t, a_count_save_snapshots);
        run(t, 0x0027_12f8, SEEDS * 2, &|c, r, _| {
            fill(c, r, REPLAY + 0x3a0, 0x10);
            fill(c, r, REPLAY + 0x650, 0x10);
            let len = r.next_u32() % 6;
            let head = chain(c, r, len);
            put32(c, REPLAY + R_LIVE_LIST, head);
            let k = r.next_u32() % 7;
            let skip = pick(r, &[0, NODES + 0x100 * k, NODES + 0x100 * k, 0x1234]);
            put32(c, REPLAY + R_LIVE_SKIP, skip);
            maybe_stale::<Replay>(c, r, REPLAY);
            maybe_stale::<ReplayFrameList>(c, r, REPLAY + FRAME_LIST_AT);
            for i in 0..6 {
                maybe_stale::<ReplayFrame>(c, r, NODES + 0x100 * i);
            }
            args(c, &[REPLAY]);
        });
    }

    /// The first snapshot equal to the skipped one (the cursor takes its next) or not, empty
    /// list (the skip differs).
    #[test]
    fn replay_save_begin_snapshots_boundary() {
        run(a_save_begin_snapshots, 0x0027_1348, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY + 0x3a0, 0x10);
            fill(c, r, REPLAY + 0x630, 0x20);
            chain(c, r, 3);
            let first = pick(r, &[0, NODES, NODES + 0x100]);
            let mut skip = pick(r, &[0, first, NODES + 0x100, 0x1234]);
            if first == 0 && skip == 0 {
                skip = NODES;
            }
            put32(c, REPLAY + R_LIVE_LIST, first);
            put32(c, REPLAY + R_LIVE_SKIP, skip);
            maybe_stale::<Replay>(c, r, REPLAY);
            maybe_stale::<ReplayFrameList>(c, r, REPLAY + FRAME_LIST_AT);
            for i in 0..3 {
                maybe_stale::<ReplayFrame>(c, r, NODES + 0x100 * i);
            }
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn replay_save_begin_caches_boundary() {
        run(a_save_begin_caches, 0x0027_14e0, 40, &|c, r, _| {
            fill(c, r, REPLAY + 0x630, 0x20);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Random written count (the padding wraps below zero too).
    #[test]
    fn replay_save_compute_padding_boundary() {
        run(a_save_compute_padding, 0x0027_1620, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY + 0x630, 0x20);
            let word = r.next_u32();
            let written = pick(r, &[0, 0x1000, 0x7_0000, word, 0xffff_fff0]);
            put32(c, REPLAY + SV_WRITTEN, written);
            put32(c, REPLAY + SV_HEADER, SAVE_HEADER_BUF);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Padding left: negative, zero, small, just below and above 0x4000, large.
    #[test]
    fn replay_save_write_padding_boundary() {
        run(a_save_write_padding, 0x0027_1688, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY + 0x630, 0x20);
            let left = pick(
                r,
                &[0xffff_fff0, 0, 1, 0x100, 0x4000, 0x4001, 0x4002, 0x10000],
            );
            put32(c, REPLAY + SV_PADDING, left);
            put32(c, REPLAY + SV_HEADER, SAVE_HEADER_BUF);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn replay_save_write_footer_boundary() {
        run(a_save_write_footer, 0x0027_1708, 40, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY + 0x630, 0x20);
            put32(c, REPLAY + SV_HEADER, SAVE_HEADER_BUF);
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Flags with bit 0 clear (the vtable only) and set (and the delete).
    #[test]
    fn replay_stream_dtor_boundary() {
        store_v0!(t, a_replay_stream_dtor);
        run(t, 0x0027_21d0, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY, 0x10);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[REPLAY, flags]);
        });
    }

    #[test]
    fn world_state_stream_dtor_boundary() {
        store_v0!(t, a_world_state_stream_dtor);
        run(t, 0x0027_2258, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY, 0x10);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[REPLAY, flags]);
        });
    }

    // --- List `list-n6-replay-replaycache-3`: fake callees (gated by `GATE3`). -------------------

    const GATE3: u32 = DATA + 0x7d00;
    const COUNTER3: u32 = DATA + 0x7d04;
    /// An owner (`+8` -> part, part `+8` -> heap), the heap and a flags word.
    const OWNER: u32 = DATA + 0xb000;
    const OWNER_PART: u32 = DATA + 0xb040;
    const HEAP: u32 = DATA + 0xb080;
    const FLAGS: u32 = DATA + 0xb0c0;
    /// Key data, two segment records, the coefficients, the heap arena (8 slots of 0x20) and the
    /// span record array.
    const SPAN_DATA: u32 = DATA + 0xb400;
    const REC_A: u32 = DATA + 0xb600;
    const REC_B: u32 = DATA + 0xb700;
    const COEFFS: u32 = DATA + 0xbb00;
    const ARENA: u32 = DATA + 0xb900;
    const ENTRIES: u32 = DATA + 0xbc00;

    /// Answer from the call index, the target and the first argument only; the cubic also
    /// answers a float (from its argument) in f0.
    fn fake_answer3(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER3);
        c.bus.write32(COUNTER3, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ (c.g[A0][0] as u32 as u64));
        if addr == IN_SEQ_SPAN_TRACK_ACTIVATE_KEY || addr == IN_SEQ_SPAN_TRACK_NEXT_KEY {
            // Do what the real body does (the typed port, over the typed track and entries), but
            // leave the registers as a call to an opaque callee would (only `v0` changes), so
            // both sides' later calls match.
            let ra = c.g[RA][0] as u32;
            let (this, key) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let v0 = if addr == IN_SEQ_SPAN_TRACK_NEXT_KEY {
                in_seq_span_track_next_key(c, this);
                0
            } else {
                in_seq_span_track_activate_key(c, this, key)
            };
            c.g[V0][0] = sx(v0);
            c.pc = ra;
            return;
        }
        if addr == MATH_EVAL_CUBIC {
            let h2 = fakes::mix(h ^ (c.f[12] as u64).rotate_left(11));
            c.f[0] = 0x3f00_0000 | (h2 as u32 & 0x007f_ffff);
        }
        c.g[V0][0] = sx(DATA + 0x10000 + (h as u32 & 0x3fff0));
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes3 {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE3) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer3(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm3(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE3, MAGIC);
            }
        };
    }

    gate_fakes3! {
        (g3_heap_alloc, P3_HEAP_ALLOC, IN_SEQ_HEAP_ALLOC, ssx3_ee::s07::OVERRIDE_00272308, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_heap_free, P3_HEAP_FREE, IN_SEQ_HEAP_FREE, ssx3_ee::s07::OVERRIDE_002723A8, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_heap_delete, P3_HEAP_DELETE, IN_SEQ_HEAP_DELETE, ssx3_ee::s07::OVERRIDE_002724E8, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_get_instance, P3_GET_INSTANCE, IN_SEQ_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_00272CC0, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_inst_start, P3_INST_START, IN_SEQ_INSTANCE_START, ssx3_ee::s07::OVERRIDE_00274830, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_inst_stop, P3_INST_STOP, IN_SEQ_INSTANCE_STOP, ssx3_ee::s07::OVERRIDE_00274918, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_inst_update, P3_INST_UPDATE, IN_SEQ_INSTANCE_UPDATE, ssx3_ee::s07::OVERRIDE_00274A30, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_inst_setup, P3_INST_SETUP, IN_SEQ_INSTANCE_SETUP, ssx3_ee::s07::OVERRIDE_002745C0, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_inst_release, P3_INST_RELEASE, IN_SEQ_INSTANCE_RELEASE, ssx3_ee::s07::OVERRIDE_002746F8, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_cubic, P3_CUBIC, MATH_EVAL_CUBIC, ssx3_ee::s07::OVERRIDE_00272570, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_stop, P3_STOP, IN_SEQ_STOP, ssx3_ee::s07::OVERRIDE_00272B58, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_activate_key, P3_ACTIVATE_KEY, IN_SEQ_SPAN_TRACK_ACTIVATE_KEY, ssx3_ee::s07::OVERRIDE_002730C0, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_next_key, P3_NEXT_KEY, IN_SEQ_SPAN_TRACK_NEXT_KEY, ssx3_ee::s07::OVERRIDE_00273140, ssx3_game_base::difftest::fakes::deleted_body),
        (g3_span_stop, P3_SPAN_STOP, IN_SEQ_SPAN_TRACK_STOP, ssx3_ee::s07::OVERRIDE_00272EC0, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// Like `store_v0!`, for the float result in f0.
    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RES, v);
            }
        };
    }

    /// A random owner: `+8` -> part, part `+8` -> heap.
    fn owner_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, OWNER, 0x10);
        fill(c, r, OWNER_PART, 0x10);
        fill(c, r, HEAP, 0x10);
        put32(c, OWNER + 8, OWNER_PART);
        put32(c, OWNER_PART + 8, HEAP);
        let w = r.next_u32();
        put32(c, FLAGS, w);
    }

    // --- List `list-n6-replay-replaycache-3`: tests. -------------------------------------------

    /// Random slot contents (the compiled body clears the tail word and, through the memset
    /// callee, the payload).
    #[test]
    fn replay_highlight_slot_init_boundary() {
        run(a_highlight_slot_init, 0x0027_2288, 40, &|c, r, _| {
            // The old side runs the real `EA_MemSet`: no fakes armed.
            fill(c, r, REPLAY, 0x30);
            maybe_stale::<ReplayHighlight>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// A free list of 0..=4 blocks (one or two 0x20-byte arena slots each, address-ordered, often
    /// touching) and a freed block of one or two free slots (or none): empty list, `p == 0`,
    /// before the first block (touching or not), between blocks, after the last one, touching
    /// the one before it, touching both neighbours (the merge loop continues).
    #[test]
    fn in_seq_heap_free_boundary() {
        run(a_in_seq_heap_free, 0x0027_23a8, SEEDS * 4, &|c, r, _| {
            fill(c, r, ARENA, 0x40);
            fill(c, r, HEAP, 0x10);
            let mut used = [false; 8];
            let mut blocks: Vec<(u32, u32)> = Vec::new();
            let mut i = 0usize;
            while i < 8 {
                if r.next_u32() % 3 == 0 {
                    let m = 1 + (r.next_u32() % 2) as usize;
                    if i + m <= 8 {
                        for k in i..i + m {
                            used[k] = true;
                        }
                        blocks.push((i as u32, m as u32));
                        i += m;
                        continue;
                    }
                }
                i += 1;
            }
            if r.next_u32() % 6 == 0 {
                blocks.clear();
                used = [false; 8];
            }
            for (n, (slot, m)) in blocks.iter().enumerate() {
                let at = ARENA + 0x20 * slot;
                let next = blocks.get(n + 1).map_or(0, |(s, _)| ARENA + 0x20 * s);
                put32(c, at, 0x20 * m - 8);
                put32(c, at + 4, next);
            }
            let head = blocks.first().map_or(0, |(s, _)| ARENA + 0x20 * s);
            put32(c, HEAP + 8, head);
            let mut cand = Vec::new();
            for j in 0..8usize {
                for m in 1..=2usize {
                    if j + m <= 8 && (j..j + m).all(|k| !used[k]) {
                        cand.push((j as u32, m as u32));
                    }
                }
            }
            let p = if cand.is_empty() || r.next_u32() % 8 == 0 {
                0
            } else {
                let (j, m) = cand[r.next_u32() as usize % cand.len()];
                let b = ARENA + 0x20 * j;
                put32(c, b, 0x20 * m - 8);
                b + 8
            };
            maybe_stale::<InSeq>(c, r, HEAP - IN_SEQ_HEAP);
            args(c, &[HEAP, p]);
        });
    }

    /// `t` zero, negative zero, one, two and random bits; random coefficients.
    #[test]
    fn math_eval_cubic_boundary() {
        store_f0!(t, a_math_eval_cubic);
        run(t, 0x0027_2570, SEEDS * 2, &|c, r, _| {
            fill(c, r, COEFFS, 4);
            let w = r.next_u32();
            let bits = pick(
                r,
                &[0, 0x8000_0000, 0x3f80_0000, 0x4000_0000, w, w & 0x7fff_ffff],
            );
            c.f[12] = bits;
            args(c, &[COEFFS]);
        });
    }

    #[test]
    fn in_seq_curve_track_ctor_boundary() {
        store_v0!(t, a_curve_track_ctor);
        run(t, 0x0027_25b8, 40, &|c, r, _| {
            fill(c, r, REPLAY, 0x20);
            // A channel already typed there (the constructor adopts it either way).
            maybe_stale::<ScriptChannelSpline>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn in_seq_span_track_ctor_boundary() {
        store_v0!(t, a_span_track_ctor);
        run(t, 0x0027_2d68, 40, &|c, r, _| {
            fill(c, r, REPLAY, 0x20);
            // A channel already typed there (the constructor adopts it either way).
            maybe_stale::<ScriptChannelBlock>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn in_seq_event_track_ctor_boundary() {
        store_v0!(t, a_event_track_ctor);
        run(t, 0x0027_3180, 40, &|c, r, _| {
            fill(c, r, REPLAY, 0x20);
            // A channel already typed there (the constructor adopts it either way).
            maybe_stale::<ScriptChannelEvent>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Segment counts 0, 1 (no second segment) and 2.. (a second one), the first segment's
    /// halfword below and above 0x15 (the extra pointer).
    #[test]
    fn in_seq_curve_track_start_boundary() {
        store_v0!(t, a_curve_track_start);
        run(t, 0x0027_25f0, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x20);
            let count = pick(r, &[0, 1, 2, 3, 0x20]);
            put32(c, SPAN_DATA, count);
            let len = pick(r, &[0, 8, 0x14, 0x15, 0x30]);
            c.bus.write16(SPAN_DATA + 4, len as u16);
            let key = r.next_u32();
            maybe_stale::<ScriptChannelSpline>(c, r, REPLAY);
            args(c, &[REPLAY, SPAN_DATA, key]);
        });
    }

    /// Not running (no next segment); the next segment not reached (the time base below its
    /// start time); reached and the last one (the key count against the index), reached and not
    /// the last, with the segment's halfword below and above 0x15.
    #[test]
    fn in_seq_curve_track_update_boundary() {
        store_v0!(t, a_curve_track_update);
        run(t, 0x0027_26a8, SEEDS * 2, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x20);
            fill(c, r, REC_A, 0x10);
            fill(c, r, REC_B, 0x10);
            let next = pick(r, &[0, REC_A, REC_A]);
            put32(c, REPLAY + CURVE_NEXT, next);
            let times = [0, 1, 5, 100];
            let lens = [8, 0x14, 0x15, 0x30];
            let v = pick(r, &times);
            c.bus.write16(REC_A + 2, v as u16);
            let v = pick(r, &lens);
            c.bus.write16(REC_A, v as u16);
            put32(c, REPLAY + TRK_CURSOR, REC_B);
            let v = pick(r, &times);
            c.bus.write16(REC_B + 2, v as u16);
            let v = pick(r, &lens);
            c.bus.write16(REC_B, v as u16);
            put32(c, REPLAY + TRK_KEYS, SPAN_DATA);
            let count = pick(r, &[0, 1, 2, 3, 4, 5]);
            put32(c, SPAN_DATA, count);
            let index = pick(r, &[0, 1, 2, 3, 4, 5]);
            put32(c, REPLAY + TRK_INDEX, index);
            c.f[12] = pick(
                r,
                &[
                    0,
                    0x3f00_0000,
                    0x3f80_0000,
                    0x40a0_0000,
                    0x42c8_0000,
                    0x447a_0000,
                    0xc040_0000,
                ],
            );
            maybe_stale::<ScriptChannelSpline>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Flags with bit 0 clear (nothing) and set (the delete, with the masked flag as `a1`).
    #[test]
    fn in_seq_dtor_boundary() {
        run(a_in_seq_dtor, 0x0027_28d0, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, REPLAY, 0x10);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[REPLAY, flags]);
        });
    }

    /// Live lists of 0..=4 slots.
    #[test]
    fn in_seq_update_all_boundary() {
        run(a_update_all, 0x0027_28f8, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            let len = r.next_u32() % 5;
            for i in 0..len {
                let n = NODES + 0x100 * i;
                fill(c, r, n, 0x20);
                let next = if i + 1 < len { n + 0x100 } else { 0 };
                put32(c, n + SLOT_NEXT, next);
            }
            put32(c, REPLAY + SEQ_LIVE, if len == 0 { 0 } else { NODES });
            maybe_stale::<InSeq>(c, r, REPLAY);
            for i in 0..len {
                maybe_stale::<ScriptMainNode>(c, r, NODES + 0x100 * i);
            }
            args(c, &[REPLAY]);
        });
    }

    /// Free lists of 1..=3 slots (the next free slot's back link cleared or not: a single slot
    /// leaves none), a live list empty and not.
    #[test]
    fn in_seq_start_sequence_boundary() {
        store_v0!(t, a_start_sequence);
        run(t, 0x0027_2938, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            let len = 1 + r.next_u32() % 3;
            for i in 0..len {
                let n = NODES + 0x100 * i;
                fill(c, r, n, 0x20);
                let next = if i + 1 < len { n + 0x100 } else { 0 };
                put32(c, n + SLOT_NEXT, next);
            }
            put32(c, REPLAY + SEQ_FREE, NODES);
            let used = pick(r, &[0, NODES + 0x400]);
            fill(c, r, NODES + 0x400, 0x20);
            put32(c, REPLAY + SEQ_LIVE, used);
            let src = r.next_u32();
            maybe_stale::<InSeq>(c, r, REPLAY);
            for i in 0..len {
                maybe_stale::<ScriptMainNode>(c, r, NODES + 0x100 * i);
            }
            maybe_stale::<ScriptMainNode>(c, r, NODES + 0x400);
            args(c, &[REPLAY, src]);
        });
    }

    /// A slot with and without a previous slot (head of the live list or in the middle), with
    /// and without a next one, free list empty and not.
    #[test]
    fn in_seq_free_sequence_boundary() {
        run(a_free_sequence, 0x0027_29a8, SEEDS * 2, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            fill(c, r, NODES, 0x88);
            put32(c, REPLAY + SEQ_INSTANCES, NODES);
            let index = r.next_u32() % 6;
            let slot = NODES + SLOT_STRIDE * index;
            let other = |k: u32| NODES + SLOT_STRIDE * ((index + 1 + k) % 6);
            let prev = pick(r, &[0, other(0)]);
            let next = pick(r, &[0, other(1), other(0)]);
            put32(c, slot + SLOT_PREV, prev);
            put32(c, slot + SLOT_NEXT, next);
            let free = pick(r, &[0, other(2)]);
            put32(c, REPLAY + SEQ_FREE, free);
            let live = pick(r, &[0, other(3)]);
            put32(c, REPLAY + SEQ_LIVE, live);
            maybe_stale::<InSeq>(c, r, REPLAY);
            for i in 0..6 {
                maybe_stale::<ScriptMainNode>(c, r, NODES + SLOT_STRIDE * i);
            }
            args(c, &[REPLAY, index]);
        });
    }

    #[test]
    fn in_seq_play_boundary() {
        run(a_in_seq_play, 0x0027_2ad0, 60, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x10);
            let (index, owner) = (r.next_u32() % 8, r.next_u32() | 1);
            args(c, &[REPLAY, index, owner]);
        });
    }

    #[test]
    fn in_seq_stop_boundary() {
        run(a_in_seq_stop, 0x0027_2b58, 60, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x10);
            let index = r.next_u32() % 8;
            args(c, &[REPLAY, index]);
        });
    }

    /// Flags with bit 0 clear (the stop only) and set (and the free).
    #[test]
    fn in_seq_span_track_dtor_boundary() {
        run(a_span_track_dtor, 0x0027_2da0, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x10);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[REPLAY, flags]);
        });
    }

    /// No data (count 0), data with 0..=4 records whose start times are 0 (activated: the loop
    /// runs one to four times, to the end of the data or to a record starting later) or not
    /// (the first record already later); the activate and next-key fakes run the typed ports and
    /// keep the registers.
    #[test]
    fn in_seq_span_track_start_boundary() {
        store_v0!(t, a_span_track_start);
        run(t, 0x0027_2df0, SEEDS * 2, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            owner_fixture(c, r);
            fill(c, r, SPAN_DATA, 0x40);
            let count = pick(r, &[0, 1, 2, 3, 4]);
            let slots = pick(r, &[0, 1, 3]);
            c.bus.write16(SPAN_DATA, count as u16);
            c.bus.write16(SPAN_DATA + 2, slots as u16);
            let mut pos = SPAN_DATA + 4;
            for _ in 0..4 {
                let size = pick(r, &[0x10, 0x20]);
                let id = r.next_u32() % 8;
                let time = pick(r, &[0, 0, 0, 1]);
                let kind = r.next_u32() % 100;
                c.bus.write16(pos, size as u16);
                c.bus.write16(pos + 2, id as u16);
                c.bus.write16(pos + 4, time as u16);
                c.bus.write16(pos + 6, kind as u16);
                pos += size;
            }
            maybe_stale::<ScriptChannelBlock>(c, r, REPLAY);
            args(c, &[REPLAY, SPAN_DATA, OWNER, FLAGS]);
        });
    }

    /// No owner (nothing); an owner with and without a record array.
    #[test]
    fn in_seq_span_track_stop_boundary() {
        run(a_span_track_stop, 0x0027_2ec0, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            owner_fixture(c, r);
            let owner = pick(r, &[0, OWNER]);
            put32(c, REPLAY + TRK_OWNER, owner);
            let records = zero_or_word(r);
            put32(c, REPLAY + SPAN_RECORDS, records);
            maybe_stale::<ScriptChannelBlock>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// No data pointer; data whose count is 0; an active list of 0..=3 records (times of both
    /// signs and zero) with and without a next record to start (time 0, small, large).
    #[test]
    fn in_seq_span_track_get_next_event_time_boundary() {
        store_v0!(t, a_span_track_get_next_event_time);
        run(t, 0x0027_3040, SEEDS * 3, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x10);
            fill(c, r, REC_A, 0x10);
            let data = zero_or_word(r);
            put32(c, REPLAY + TRK_DATA, data);
            put32(c, REPLAY + TRK_KEYS, SPAN_DATA);
            let count = pick(r, &[0, 3, 3]);
            c.bus.write16(SPAN_DATA, count as u16);
            let len = r.next_u32() % 4;
            for i in 0..len {
                let n = NODES + 0x100 * i;
                fill(c, r, n, 0x20);
                let time = pick(r, &[0, 1, 5, 0xffff_fffe, 0x8000_0000, 100]);
                put32(c, n + 0xc, time);
                let next = if i + 1 < len { n + 0x100 } else { 0 };
                put32(c, n + 0x18, next);
            }
            put32(c, REPLAY + SPAN_ACTIVE, if len == 0 { 0 } else { NODES });
            let cursor = pick(r, &[0, REC_A]);
            put32(c, REPLAY + TRK_CURSOR, cursor);
            let time = pick(r, &[0, 7, 200, 40000]);
            c.bus.write16(REC_A + 4, time as u16);
            maybe_stale::<ScriptChannelBlock>(c, r, REPLAY);
            for i in 0..len {
                maybe_stale::<BlockEntry>(c, r, NODES + 0x100 * i);
            }
            args(c, &[REPLAY]);
        });
    }

    /// Ids 0..=3, record sizes below, at and above 0x11 (the payload pointer), random head and
    /// count; the record array and the key are separate.
    #[test]
    fn in_seq_span_track_activate_key_boundary() {
        store_v0!(t, a_span_track_activate_key);
        run(t, 0x0027_30c0, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, ENTRIES, 0x40);
            fill(c, r, SPAN_DATA, 0x10);
            put32(c, REPLAY + SPAN_RECORDS, ENTRIES);
            let size = pick(r, &[0x10, 0x11, 0x20, 8]);
            let id = r.next_u32() % 4;
            c.bus.write16(SPAN_DATA, size as u16);
            c.bus.write16(SPAN_DATA + 2, id as u16);
            maybe_stale::<ScriptChannelBlock>(c, r, REPLAY);
            for i in 0..4 {
                maybe_stale::<BlockEntry>(c, r, ENTRIES + BlockEntry::SIZE * i);
            }
            args(c, &[REPLAY, SPAN_DATA]);
        });
    }

    /// Count 0 (`-1` is the last index of nothing), 1.. with the index at the last record
    /// (the cursor cleared) and before it (the cursor moves by the record's size).
    #[test]
    fn in_seq_span_track_next_key_boundary() {
        run(a_span_track_next_key, 0x0027_3140, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x10);
            fill(c, r, REC_A, 0x10);
            put32(c, REPLAY + TRK_KEYS, SPAN_DATA);
            let count = pick(r, &[0, 1, 2, 3]);
            c.bus.write16(SPAN_DATA, count as u16);
            let index = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, REPLAY + TRK_INDEX, index);
            put32(c, REPLAY + TRK_CURSOR, REC_A);
            let size = pick(r, &[0x10, 0x20]);
            c.bus.write16(REC_A, size as u16);
            maybe_stale::<ScriptChannelBlock>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    // --- List `list-n6-replay-replaycache-4`: fake callees (gated by `GATE4`). -------------------

    const GATE4: u32 = DATA + 0x7d80;
    const COUNTER4: u32 = DATA + 0x7d84;
    /// Two listener objects, their vtables, and the dummy targets the vtables name (no code
    /// there: the `miss` hook answers them).
    const LISTEN_A: u32 = DATA + 0xd000;
    const LISTEN_B: u32 = DATA + 0xd040;
    const VT_A: u32 = DATA + 0xd100;
    const VT_B: u32 = DATA + 0xd200;
    const TABLE: u32 = DATA + 0xd300;

    /// Answer from the call index, the target and the first argument only.
    fn fake_answer4(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER4);
        c.bus.write32(COUNTER4, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ (c.g[A0][0] as u32 as u64));
        c.g[V0][0] = sx(DATA + 0x10000 + (h as u32 & 0x3fff0));
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes4 {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE4) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer4(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm4(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE4, MAGIC);
            }
        };
    }

    gate_fakes4! {
        (g4_event_stop, P4_EVENT_STOP, IN_SEQ_EVENT_TRACK_STOP, ssx3_ee::s07::OVERRIDE_002732C8, ssx3_game_base::difftest::fakes::deleted_body),
        (g4_ramp_stop, P4_RAMP_STOP, IN_SEQ_RAMP_TRACK_STOP, ssx3_ee::s07::OVERRIDE_00273630, ssx3_game_base::difftest::fakes::deleted_body),
        (g4_channel_release, P4_CHANNEL_RELEASE, IN_SEQ_CHANNEL_RELEASE, ssx3_ee::s07::OVERRIDE_00273A00, ssx3_game_base::difftest::fakes::deleted_body),
        (g4_channel_stop, P4_CHANNEL_STOP, IN_SEQ_CHANNEL_STOP, ssx3_ee::s07::OVERRIDE_00273DC0, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// Two listeners: object -> vtable, the vtable's slots (`+8`, `+0x10`, `+0x18`, `+0x20`) with
    /// a delta (zero, positive or negative) and a dummy target.
    fn listeners(c: &mut Cpu, r: &mut Rng) {
        for (k, (obj, vt)) in [(LISTEN_A, VT_A), (LISTEN_B, VT_B)].into_iter().enumerate() {
            fill(c, r, obj, 0x10);
            put32(c, obj, vt);
            for (i, slot) in [0x8u32, 0x10, 0x18, 0x20].into_iter().enumerate() {
                let delta = pick(r, &[0, 8, 0xffff_fff8]);
                c.bus.write16(vt + slot, delta as u16);
                put32(c, vt + slot + 4, 0x4880 + 0x40 * k as u32 + 8 * i as u32);
            }
        }
    }

    // --- List `list-n6-replay-replaycache-4`: tests. -------------------------------------------

    /// Flags with bit 0 clear (the stop only) and set (and the free).
    #[test]
    fn in_seq_event_track_dtor_boundary() {
        run(a_event_track_dtor, 0x0027_31b8, SEEDS, &|c, r, _| {
            arm3(c);
            arm4(c);
            fill(c, r, REPLAY, 0x10);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[REPLAY, flags]);
        });
    }

    /// No data (count 0), data with 0..=4 records of sizes 8 (no payload), 0x10 and 0x20 whose
    /// times are 0 (fired: the loop runs one to four times, to the end of the data or to a
    /// record starting later) or not (the first one already later); the real fire and next-key
    /// bodies run.
    #[test]
    fn in_seq_event_track_start_boundary() {
        store_v0!(t, a_event_track_start);
        run(t, 0x0027_3208, SEEDS * 2, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            owner_fixture(c, r);
            fill(c, r, SPAN_DATA, 0x40);
            put32(c, REPLAY + EVENT_COUNT, r.next_u32() % 4);
            let count = pick(r, &[0, 1, 2, 3, 4]);
            let slots = pick(r, &[0, 1, 3]);
            c.bus.write16(SPAN_DATA, count as u16);
            c.bus.write16(SPAN_DATA + 2, slots as u16);
            let mut pos = SPAN_DATA + 4;
            for _ in 0..4 {
                let size = pick(r, &[8, 0x10, 0x20]);
                let time = pick(r, &[0, 0, 0, 1]);
                c.bus.write16(pos, size as u16);
                c.bus.write16(pos + 2, time as u16);
                pos += size;
            }
            maybe_stale::<ScriptChannelEvent>(c, r, REPLAY);
            args(c, &[REPLAY, SPAN_DATA, OWNER, FLAGS]);
        });
    }

    /// No owner (nothing); an owner with and without an element array.
    #[test]
    fn in_seq_event_track_stop_boundary() {
        run(a_event_track_stop, 0x0027_32c8, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            owner_fixture(c, r);
            let owner = pick(r, &[0, OWNER]);
            put32(c, REPLAY + TRK_OWNER, owner);
            let elems = zero_or_word(r);
            put32(c, REPLAY + EVENT_ELEMS, elems);
            maybe_stale::<ScriptChannelEvent>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// No data pointer; data whose count is 0; no cursor; a cursor with times 0, small and
    /// large.
    #[test]
    fn in_seq_event_track_get_next_event_time_boundary() {
        store_v0!(t, a_event_track_get_next_event_time);
        run(t, 0x0027_33e0, SEEDS * 2, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x10);
            fill(c, r, REC_A, 0x10);
            let data = zero_or_word(r);
            put32(c, REPLAY + TRK_DATA, data);
            put32(c, REPLAY + TRK_KEYS, SPAN_DATA);
            let count = pick(r, &[0, 3, 3, 3]);
            c.bus.write16(SPAN_DATA, count as u16);
            let cursor = pick(r, &[0, REC_A, REC_A]);
            put32(c, REPLAY + TRK_CURSOR, cursor);
            let time = pick(r, &[0, 7, 200, 40000]);
            c.bus.write16(REC_A + 2, time as u16);
            maybe_stale::<ScriptChannelEvent>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Key sizes below, at and above 9 (the payload pointer), element counts 0..=3.
    #[test]
    fn in_seq_event_track_fire_key_boundary() {
        store_v0!(t, a_event_track_fire_key);
        run(t, 0x0027_3418, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, ENTRIES, 0x40);
            fill(c, r, SPAN_DATA, 0x10);
            put32(c, REPLAY + EVENT_ELEMS, ENTRIES);
            let count = r.next_u32() % 4;
            put32(c, REPLAY + EVENT_COUNT, count);
            let size = pick(r, &[4, 8, 9, 0x20]);
            c.bus.write16(SPAN_DATA, size as u16);
            maybe_stale::<ScriptChannelEvent>(c, r, REPLAY);
            for i in 0..4 {
                maybe_stale::<EventEntry>(c, r, ENTRIES + EventEntry::SIZE * i);
            }
            args(c, &[REPLAY, SPAN_DATA]);
        });
    }

    /// Count 0 (`-1` is the last index of nothing), 1.. with the index at the last record
    /// (the cursor cleared) and before it (the cursor moves by the record's size).
    #[test]
    fn in_seq_event_track_next_key_boundary() {
        run(a_event_track_next_key, 0x0027_3468, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x10);
            fill(c, r, REC_A, 0x10);
            put32(c, REPLAY + TRK_KEYS, SPAN_DATA);
            let count = pick(r, &[0, 1, 2, 3]);
            c.bus.write16(SPAN_DATA, count as u16);
            let index = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, REPLAY + TRK_INDEX, index);
            put32(c, REPLAY + TRK_CURSOR, REC_A);
            let size = pick(r, &[0x10, 0x20]);
            c.bus.write16(REC_A, size as u16);
            maybe_stale::<ScriptChannelEvent>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn in_seq_ramp_track_ctor_boundary() {
        store_v0!(t, a_ramp_track_ctor);
        run(t, 0x0027_34a8, 40, &|c, r, _| {
            fill(c, r, REPLAY, 0x20);
            // A channel already typed there (the constructor adopts it either way).
            maybe_stale::<ScriptChannelObject>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Flags with bit 0 clear (the stop only) and set (and the free).
    #[test]
    fn in_seq_ramp_track_dtor_boundary() {
        run(a_ramp_track_dtor, 0x0027_34e0, SEEDS, &|c, r, _| {
            arm3(c);
            arm4(c);
            fill(c, r, REPLAY, 0x10);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[REPLAY, flags]);
        });
    }

    /// No owner (nothing); an owner with and without a record array.
    #[test]
    fn in_seq_ramp_track_stop_boundary() {
        run(a_ramp_track_stop, 0x0027_3630, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, REPLAY, 0x30);
            owner_fixture(c, r);
            let owner = pick(r, &[0, OWNER]);
            put32(c, REPLAY + TRK_OWNER, owner);
            let records = zero_or_word(r);
            put32(c, REPLAY + RAMP_RECORDS, records);
            maybe_stale::<ScriptChannelObject>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// No data pointer; data whose count is 0; an active list of 0..=3 ramps (times of both
    /// signs and zero) with and without a next record to start (time 0, small, large).
    #[test]
    fn in_seq_ramp_track_get_next_event_time_boundary() {
        store_v0!(t, a_ramp_track_get_next_event_time);
        run(t, 0x0027_37e0, SEEDS * 3, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x10);
            fill(c, r, REC_A, 0x10);
            let data = zero_or_word(r);
            put32(c, REPLAY + TRK_DATA, data);
            put32(c, REPLAY + TRK_KEYS, SPAN_DATA);
            let count = pick(r, &[0, 3, 3]);
            c.bus.write16(SPAN_DATA, count as u16);
            let len = r.next_u32() % 4;
            for i in 0..len {
                let n = NODES + 0x100 * i;
                fill(c, r, n, 0x20);
                let time = pick(r, &[0, 1, 5, 0xffff_fffe, 0x8000_0000, 100]);
                put32(c, n + 8, time);
                let next = if i + 1 < len { n + 0x100 } else { 0 };
                put32(c, n + 0x20, next);
            }
            put32(c, REPLAY + RAMP_ACTIVE, if len == 0 { 0 } else { NODES });
            let cursor = pick(r, &[0, REC_A]);
            put32(c, REPLAY + TRK_CURSOR, cursor);
            let time = pick(r, &[0, 7, 200, 40000]);
            c.bus.write16(REC_A + 4, time as u16);
            maybe_stale::<ScriptChannelObject>(c, r, REPLAY);
            for i in 0..len {
                maybe_stale::<ObjectEntry>(c, r, NODES + 0x100 * i);
            }
            args(c, &[REPLAY]);
        });
    }

    /// Ids 0..=3, key sizes below, at and above 0x19 (the payload pointer), random integers
    /// (converted to floats), rates, head and count; the record array and the key are separate.
    #[test]
    fn in_seq_ramp_track_activate_key_boundary() {
        store_v0!(t, a_ramp_track_activate_key);
        run(t, 0x0027_3860, SEEDS * 2, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, ENTRIES, 0x40);
            fill(c, r, SPAN_DATA, 0x10);
            put32(c, REPLAY + RAMP_RECORDS, ENTRIES);
            let size = pick(r, &[0x10, 0x18, 0x19, 0x30]);
            let id = r.next_u32() % 4;
            c.bus.write16(SPAN_DATA, size as u16);
            c.bus.write16(SPAN_DATA + 2, id as u16);
            let int = pick(r, &[0, 1, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000, 123456789]);
            put32(c, SPAN_DATA + 0xc, int);
            maybe_stale::<ScriptChannelObject>(c, r, REPLAY);
            for i in 0..4 {
                maybe_stale::<ObjectEntry>(c, r, ENTRIES + ObjectEntry::SIZE * i);
            }
            args(c, &[REPLAY, SPAN_DATA]);
        });
    }

    /// Count 0 (`-1` is the last index of nothing), 1.. with the index at the last record
    /// (the cursor cleared) and before it (the cursor moves by the record's size).
    #[test]
    fn in_seq_ramp_track_next_key_boundary() {
        run(a_ramp_track_next_key, 0x0027_38f8, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x10);
            fill(c, r, REC_A, 0x10);
            put32(c, REPLAY + TRK_KEYS, SPAN_DATA);
            let count = pick(r, &[0, 1, 2, 3]);
            c.bus.write16(SPAN_DATA, count as u16);
            let index = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, REPLAY + TRK_INDEX, index);
            put32(c, REPLAY + TRK_CURSOR, REC_A);
            let size = pick(r, &[0x10, 0x20]);
            c.bus.write16(REC_A, size as u16);
            maybe_stale::<ScriptChannelObject>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn in_seq_channel_ctor_boundary() {
        store_v0!(t, a_channel_ctor);
        run(t, 0x0027_3938, 40, &|c, r, _| {
            fill(c, r, REPLAY, 0x20);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Flags with bit 0 clear (the release only) and set (and the free).
    #[test]
    fn in_seq_channel_dtor_boundary() {
        run(a_channel_dtor, 0x0027_3970, SEEDS, &|c, r, _| {
            arm3(c);
            arm4(c);
            fill(c, r, REPLAY, 0x10);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[REPLAY, flags]);
        });
    }

    /// The first track's first halfword below 9 (no payload), at 9 and above; the track offset
    /// word differs per seed.
    #[test]
    fn in_seq_channel_setup_boundary() {
        store_v0!(t, a_channel_setup);
        run(t, 0x0027_39b8, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x40);
            let delta = pick(r, &[0x10, 0x20, 0x30]);
            put32(c, SPAN_DATA + 8, delta);
            let kind = pick(r, &[0, 8, 9, 0x20]);
            c.bus.write16(SPAN_DATA + delta, kind as u16);
            let listener = r.next_u32();
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY, SPAN_DATA, listener]);
        });
    }

    /// No data bound (nothing); data bound (the stop, then the fields cleared).
    #[test]
    fn in_seq_channel_release_boundary() {
        run(a_channel_release, 0x0027_3a00, SEEDS, &|c, r, _| {
            arm4(c);
            fill(c, r, REPLAY, 0x30);
            let data = zero_or_word(r);
            put32(c, REPLAY + CH_DATA, data);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Blocks 0..=5 of a table, the block's first halfword below 9 (no payload), at 9 and above.
    #[test]
    fn in_seq_channel_select_block_boundary() {
        run(a_channel_select_block, 0x0027_3a60, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x80);
            for i in 0..6u32 {
                let off = pick(r, &[0x40, 0x80, 0xc0, 0x100]);
                put32(c, TABLE + 4 * i, off);
                let kind = pick(r, &[0, 8, 9, 0x20]);
                c.bus.write16(SPAN_DATA + off, kind as u16);
            }
            put32(c, REPLAY + CH_TABLE, TABLE);
            put32(c, REPLAY + CH_DATA, SPAN_DATA);
            let index = r.next_u32() % 6;
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY, index]);
        });
    }

    /// No listener (nothing but the clears); a listener with and without the event argument
    /// (one or two calls); vtable deltas zero, positive and negative; random `+0x30`.
    #[test]
    fn in_seq_channel_flush_events_boundary() {
        store_v0!(t, a_channel_flush_events);
        run(t, 0x0027_3d20, SEEDS * 2, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x10);
            listeners(c, r);
            let listener = pick(r, &[0, LISTEN_A, LISTEN_A]);
            put32(c, REPLAY + CH_LISTENER_A, listener);
            let arg = zero_or_word(r);
            put32(c, REPLAY + CH_EVENT_ARG, arg);
            put32(c, REPLAY + CH_TRACK, SPAN_DATA);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Old listener and new listener each none or set (both, either or none of the two calls);
    /// the new one is the other object.
    #[test]
    fn in_seq_channel_set_listener_boundary() {
        store_v0!(t, a_channel_set_listener);
        run(t, 0x0027_4240, SEEDS * 2, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, SPAN_DATA, 0x10);
            listeners(c, r);
            let old = pick(r, &[0, LISTEN_A, LISTEN_A]);
            put32(c, REPLAY + CH_LISTENER_A, old);
            put32(c, REPLAY + CH_TRACK, SPAN_DATA);
            let new = pick(r, &[0, LISTEN_B, LISTEN_B]);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY, new]);
        });
    }

    #[test]
    fn in_seq_instance_ctor_boundary() {
        store_v0!(t, a_instance_ctor);
        run(t, 0x0027_4518, 40, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }

    // --- List `list-n6-replay-replaycache-5`: fake callees (gated by `GATE5`). -------------------

    const GATE5: u32 = DATA + 0x7e00;
    const COUNTER5: u32 = DATA + 0x7e04;
    /// Bit `n % 32` set: the n-th answer of a progress callee is 0.
    const MASK5: u32 = DATA + 0x7e10;
    /// Forced answers: the instance length, the listener, the listener's loop answer.
    const ANS5: u32 = DATA + 0x7e20;
    /// Four channel records, the system header, the ramp record the activate answers, key
    /// records, list nodes (0x40 apart), the flags word, the player table and objects, and their
    /// vtables.
    const CHAN5: u32 = DATA + 0xe000;
    const HDR5: u32 = DATA + 0xe200;
    const RAMP5: u32 = DATA + 0xe300;
    const KEYS5: u32 = DATA + 0xe400;
    const NODES5: u32 = DATA + 0xe600;
    const FLAGS5: u32 = DATA + 0xe800;
    const TABLE5: u32 = DATA + 0xe900;
    const OBJS5: u32 = DATA + 0xea00;
    const PVT5: u32 = DATA + 0xec00;
    const HEAP5: u32 = DATA + 0xf200;
    const ARENA5: u32 = DATA + 0xf400;
    /// Dummy vtable targets (no code there), answered by `miss5`.
    const T_KIND: u32 = 0x4a00;
    const T_LOOP: u32 = 0x4a08;
    const T_TRACK: u32 = 0x4a10;
    const T_NEXT_KEY: u32 = 0x4a18;
    const T_PLAIN: u32 = 0x4a20;

    const F_HALF: u32 = 0x3f00_0000;
    const F_ONE: u32 = 0x3f80_0000;
    const F_1_5: u32 = 0x3fc0_0000;
    const F_TWO: u32 = 0x4000_0000;
    const F_2_5: u32 = 0x4020_0000;
    const F_THREE: u32 = 0x4040_0000;
    const F_FOUR: u32 = 0x4080_0000;
    const F_SIX: u32 = 0x40c0_0000;
    const F_NINE: u32 = 0x4110_0000;
    const F_TWENTY: u32 = 0x41a0_0000;
    const F_FIFTY: u32 = 0x4248_0000;
    const F_NEG_ONE: u32 = 0xbf80_0000;

    /// Answer from the call index, the target and the first argument only; a few callees have an
    /// effect the loops of their callers need (a tick moves the position on, a next-key moves the
    /// cursor on) or a forced answer from the fixture.
    fn fake_answer5(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER5);
        c.bus.write32(COUNTER5, n + 1);
        let a0 = c.g[A0][0] as u32;
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ a0 as u64);
        let mut v0 = DATA + 0x10000 + (h as u32 & 0x3fff0);
        match addr {
            IN_SEQ_INSTANCE_GET_LENGTH => v0 = c.bus.read32(ANS5),
            IN_SEQ_INSTANCE_GET_LISTENER => v0 = c.bus.read32(ANS5 + 4),
            IN_SEQ_CHANNEL_GET_LENGTH => v0 = (h as u32 & 0xff).wrapping_sub(0x40),
            IN_SEQ_INSTANCE_TICK => with_script_player(c, a0, |p| {
                p.curr_frame = field(fpu(p.curr_frame) + FpuF32::ONE);
                if n % 5 == 4 {
                    p.play_state = 0;
                }
            }),
            IN_SEQ_CHANNEL_ADVANCE | IN_SEQ_CHANNEL_UPDATE_TRACKS => {
                if (c.bus.read32(MASK5) >> (n & 31)) & 1 != 0 {
                    v0 = 0;
                }
            }
            IN_SEQ_RAMP_TRACK_ACTIVATE_KEY => v0 = RAMP5,
            // The cursor moves to the word at `cursor + 0x10` (the track typed or not).
            IN_SEQ_RAMP_TRACK_NEXT_KEY => {
                let cur = read_channel_object(c, a0, |t| t.next_key);
                let next = c.bus.read32(cur.wrapping_add(0x10));
                with_channel_object(c, a0, |t| t.next_key = next);
            }
            IN_SEQ_SPAN_TRACK_NEXT_KEY => {
                let cur = read_channel_block(c, a0, |t| t.next_key);
                let next = c.bus.read32(cur.wrapping_add(0x10));
                with_channel_block(c, a0, |t| t.next_key = next);
            }
            IN_SEQ_EVENT_TRACK_NEXT_KEY => {
                let cur = read_channel_event(c, a0, |t| t.next_key);
                let next = c.bus.read32(cur.wrapping_add(0x10));
                with_channel_event(c, a0, |t| t.next_key = next);
            }
            _ => {}
        }
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes5 {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE5) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer5(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm5(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE5, MAGIC);
            }
        };
    }

    gate_fakes5! {
        (g5_chan_len, P5_CHAN_LEN, IN_SEQ_CHANNEL_GET_LENGTH, ssx3_ee::s07::OVERRIDE_00274348, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_inst_len, P5_INST_LEN, IN_SEQ_INSTANCE_GET_LENGTH, ssx3_ee::s07::OVERRIDE_00274C70, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_tick, P5_TICK, IN_SEQ_INSTANCE_TICK, ssx3_ee::s07::OVERRIDE_00274DE0, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_restart, P5_RESTART, IN_SEQ_INSTANCE_RESTART, ssx3_ee::s07::OVERRIDE_00274810, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_pause, P5_PAUSE, IN_SEQ_INSTANCE_PAUSE, ssx3_ee::s07::OVERRIDE_002749E8, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_stop, P5_STOP, IN_SEQ_INSTANCE_STOP, ssx3_ee::s07::OVERRIDE_00274918, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_listener, P5_LISTENER, IN_SEQ_INSTANCE_GET_LISTENER, ssx3_ee::s07::OVERRIDE_00274D70, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_advance, P5_ADVANCE, IN_SEQ_INSTANCE_ADVANCE, ssx3_ee::s07::OVERRIDE_002751A0, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_ch_start, P5_CH_START, IN_SEQ_CHANNEL_START, ssx3_ee::s07::OVERRIDE_00273AA8, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_flush, P5_FLUSH, IN_SEQ_CHANNEL_FLUSH_EVENTS, ssx3_ee::s07::OVERRIDE_00273D20, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_ch_restart, P5_CH_RESTART, IN_SEQ_CHANNEL_RESTART, ssx3_ee::s07::OVERRIDE_00273F68, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_ch_advance, P5_CH_ADVANCE, IN_SEQ_CHANNEL_ADVANCE, ssx3_ee::s07::OVERRIDE_00274100, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_update_tracks, P5_UPDATE_TRACKS, IN_SEQ_CHANNEL_UPDATE_TRACKS, ssx3_ee::s07::OVERRIDE_002743E8, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_ramp_activate, P5_RAMP_ACTIVATE, IN_SEQ_RAMP_TRACK_ACTIVATE_KEY, ssx3_ee::s07::OVERRIDE_00273860, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_ramp_next, P5_RAMP_NEXT, IN_SEQ_RAMP_TRACK_NEXT_KEY, ssx3_ee::s07::OVERRIDE_002738F8, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_span_activate, P5_SPAN_ACTIVATE, IN_SEQ_SPAN_TRACK_ACTIVATE_KEY, ssx3_ee::s07::OVERRIDE_002730C0, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_span_next, P5_SPAN_NEXT, IN_SEQ_SPAN_TRACK_NEXT_KEY, ssx3_ee::s07::OVERRIDE_00273140, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_event_fire, P5_EVENT_FIRE, IN_SEQ_EVENT_TRACK_FIRE_KEY, ssx3_ee::s07::OVERRIDE_00273418, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_event_next, P5_EVENT_NEXT, IN_SEQ_EVENT_TRACK_NEXT_KEY, ssx3_ee::s07::OVERRIDE_00273468, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_slot_begin, P5_SLOT_BEGIN, REPLAY_HIGHLIGHT_SLOT_BEGIN, ssx3_ee::s07::OVERRIDE_0026E6E0, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_heap_delete, P5_HEAP_DELETE, IN_SEQ_HEAP_DELETE, ssx3_ee::s07::OVERRIDE_002724E8, ssx3_game_base::difftest::fakes::deleted_body),
        (g5_heap_free, P5_HEAP_FREE, IN_SEQ_HEAP_FREE, ssx3_ee::s07::OVERRIDE_002723A8, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// The dummy targets answer from the callee's real arguments: a kind from the word at
    /// `a0 + 0x10`, a frame count likewise, the loop answer and the track's flags and result from
    /// the fixture.
    fn miss5(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        match target {
            T_KIND => {
                let kind = c.bus.read32(a0.wrapping_add(0x10)) % 5;
                fakes::fake_call(c, target);
                c.g[V0][0] = sx(kind);
            }
            T_LOOP => {
                let keep = c.bus.read32(ANS5 + 8);
                fakes::fake_call(c, target);
                c.g[V0][0] = sx(keep);
            }
            T_NEXT_KEY => {
                let frames = c.bus.read32(a0.wrapping_add(0x10));
                fakes::fake_call(c, target);
                c.g[V0][0] = sx(frames);
            }
            T_TRACK => {
                let flags = c.bus.read32(a2.wrapping_add(0x10)) & 3;
                let result = c.bus.read32(a2.wrapping_add(0x14)) & 1;
                fakes::fake_call(c, target);
                c.bus.write32(a1, flags);
                c.g[V0][0] = sx(result);
            }
            _ => miss(c, target),
        }
    }

    /// The instance listeners: `listeners` plus the loop slot (`+0x28`, answered by `miss5`).
    fn listeners5(c: &mut Cpu, r: &mut Rng) {
        listeners(c, r);
        for vt in [VT_A, VT_B] {
            let delta = pick(r, &[0, 8, 0xffff_fff8]);
            c.bus.write16(vt + 0x28, delta as u16);
            put32(c, vt + 0x2c, T_LOOP);
        }
    }

    /// The system header: the instance's channel count at `+1`, the entity's channel count at
    /// `+2` and an id byte at `+3`.
    fn header5(c: &mut Cpu, r: &mut Rng, instance_count: u32, entity_count: u32) {
        fill(c, r, HDR5, 0x10);
        c.bus.write8(HDR5 + 1, instance_count as u8);
        c.bus.write8(HDR5 + 2, entity_count as u8);
    }

    /// The instance's header and channel array.
    fn instance5(c: &mut Cpu, r: &mut Rng, count: u32) {
        header5(c, r, count, 0);
        fill(c, r, CHAN5, 0x40);
        put32(c, REPLAY + IS_HEADER, HDR5);
        put32(c, REPLAY + IS_CHANNELS, CHAN5);
    }

    /// Four players (the table at `TABLE5`): vtable slots `+0x10` (stop), `+0x18` (track update),
    /// `+0x30` (next key), `+0x38` (kind) and `+0x50` (release), each with a delta (zero,
    /// positive or negative); `value` is the word a kind or a next-key getter finds at
    /// `player + delta + 0x10`.
    fn players5(c: &mut Cpu, r: &mut Rng, values: &[u32]) {
        for i in 0..4u32 {
            let obj = OBJS5 + 0x80 * i;
            let vt = PVT5 + 0x80 * i;
            fill(c, r, obj, 0x20);
            put32(c, obj + 4, vt);
            for (slot, target) in [
                (0x10u32, T_PLAIN),
                (0x18, T_TRACK),
                (0x30, T_NEXT_KEY),
                (0x38, T_KIND),
                (0x50, T_PLAIN + 8),
            ] {
                let delta = pick(r, &[0, 8, 0xffff_fff8]);
                c.bus.write16(vt + slot, delta as u16);
                put32(c, vt + slot + 4, target);
            }
            let v = pick(r, values);
            for off in [8, 0x10, 0x18] {
                put32(c, obj + off, v);
            }
            put32(c, TABLE5 + 4 * i, obj);
        }
    }

    /// A chain of `len` key records (`KEYS5`, 0x40 apart): the time halfword at `at`, the next
    /// record at `+0x10`. The first record, or 0.
    fn keys5(c: &mut Cpu, r: &mut Rng, len: u32, at: u32, times: &[u32]) -> u32 {
        for i in 0..len {
            let k = KEYS5 + 0x40 * i;
            fill(c, r, k, 0x10);
            let time = pick(r, times);
            c.bus.write16(k + at, time as u16);
            let next = if i + 1 < len { k + 0x40 } else { 0 };
            put32(c, k + 0x10, next);
        }
        if len == 0 { 0 } else { KEYS5 }
    }

    /// A chain of `len` list nodes (`NODES5`, 0x40 apart): the end time (an integer) at
    /// `end_at`, the next node at `next_at`, floats at `+0x10` and `+0x14`. The first node, or 0.
    fn nodes5(c: &mut Cpu, r: &mut Rng, len: u32, end_at: u32, next_at: u32, ends: &[u32]) -> u32 {
        let floats = [0, F_ONE, F_TWO, F_NEG_ONE, F_HALF];
        for i in 0..len {
            let n = NODES5 + 0x40 * i;
            fill(c, r, n, 0x10);
            let end = pick(r, ends);
            put32(c, n + end_at, end);
            let (value, speed) = (pick(r, &floats), pick(r, &floats));
            put32(c, n + RN_VALUE, value);
            put32(c, n + RN_SPEED, speed);
            let next = if i + 1 < len { n + 0x40 } else { 0 };
            put32(c, n + next_at, next);
        }
        if len == 0 { 0 } else { NODES5 }
    }

    /// A mask with at least one bit set (a progress callee answers 0 within 32 calls).
    fn mask5(c: &mut Cpu, r: &mut Rng) {
        let bit = r.next_u32() % 32;
        let m = r.next_u32() & r.next_u32() | 1 << bit;
        put32(c, MASK5, m);
    }

    // --- List `list-n6-replay-replaycache-5`: tests. -------------------------------------------

    /// Idle (takes the data, state 1), running with and without a pending update.
    #[test]
    fn in_seq_instance_start_boundary() {
        run(a5_instance_start, 0x0027_4830, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            let state = pick(r, &[0, 0, 1, 2, 4]);
            put32(c, REPLAY + IS_STATE, state);
            let updating = zero_or_word(r);
            put32(c, REPLAY + IS_UPDATING, updating);
            let data = r.next_u32();
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY, data]);
        });
    }

    /// Idle and running; counts around zero and the sign bit.
    #[test]
    fn in_seq_instance_pause_boundary() {
        run(a5_instance_pause, 0x0027_49e8, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            let state = pick(r, &[0, 1, 2]);
            put32(c, REPLAY + IS_STATE, state);
            let n = pick(r, &[0, 1, 5, 0xffff_ffff, 0x7fff_ffff]);
            put32(c, REPLAY + IS_PAUSES, n);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }

    /// Idle and running; counts 0 (clamped from -1), 1, large and negative.
    #[test]
    fn in_seq_instance_resume_boundary() {
        run(a5_instance_resume, 0x0027_4a08, SEEDS, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            let state = pick(r, &[0, 1, 2]);
            put32(c, REPLAY + IS_STATE, state);
            let n = pick(r, &[0, 1, 5, 0xffff_ffff, 0x8000_0000]);
            put32(c, REPLAY + IS_PAUSES, n);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }

    #[test]
    fn in_seq_instance_get_channel_boundary() {
        store_v0!(t, a5_instance_get_channel);
        run(t, 0x0027_4c20, 60, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            let index = pick(r, &[0, 1, 2, 7, 0xffff_ffff, 0x1000_0000]);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY, index]);
        });
    }

    /// Versions below, at and above 13.
    #[test]
    fn in_seq_get_header_extra_boundary() {
        store_v0!(t, a5_get_header_extra);
        run(t, 0x0027_4c38, 60, &|c, r, _| {
            fill(c, r, HDR5, 0x10);
            let version = pick(r, &[0, 1, 12, 13, 14, 0xffff]);
            c.bus.write16(HDR5 + 2, version as u16);
            args(c, &[HDR5]);
        });
    }

    /// A cached listener, and none (the first word of the object at `+8`).
    #[test]
    fn in_seq_instance_get_listener_boundary() {
        store_v0!(t, a5_instance_get_listener);
        run(t, 0x0027_4d70, 60, &|c, r, _| {
            fill(c, r, REPLAY, 0x30);
            fill(c, r, HDR5, 0x10);
            put32(c, REPLAY + IS_LINK, HDR5);
            let cached = zero_or_word(r);
            put32(c, REPLAY + IS_LISTENER, cached);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }

    /// A cached length (non-negative, negative), 0..=3 channels with lengths of both signs, idle
    /// and playing (the length is cached only while playing).
    #[test]
    fn in_seq_instance_get_length_boundary() {
        store_v0!(t, a5_instance_get_length);
        run(t, 0x0027_4c70, SEEDS * 2, &|c, r, _| {
            arm5(c);
            fill(c, r, REPLAY, 0x30);
            let count = r.next_u32() % 4;
            instance5(c, r, count);
            let cached = pick(r, &[0xffff_ffff, 0xffff_ffff, 0xffff_fffe, 5, 0]);
            put32(c, REPLAY + IS_LENGTH, cached);
            let state = pick(r, &[0, 1, 2]);
            put32(c, REPLAY + IS_STATE, state);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }

    /// Lengths (also negative), positions and speeds (also zero), whole and fractional results.
    #[test]
    fn in_seq_instance_get_remaining_steps_boundary() {
        store_v0!(t, a5_instance_get_remaining_steps);
        run(t, 0x0027_4d08, SEEDS * 2, &|c, r, _| {
            arm5(c);
            fill(c, r, REPLAY, 0x30);
            let len = pick(r, &[0, 1, 7, 100, 0xffff_fff0]);
            put32(c, ANS5, len);
            let pos = pick(r, &[0, F_ONE, F_2_5, F_THREE, F_NINE]);
            put32(c, REPLAY + IS_POS, pos);
            let speed = pick(
                r,
                &[F_ONE, F_HALF, F_TWO, 0, F_THREE, F_NEG_ONE, 0x8000_0000],
            );
            put32(c, REPLAY + IS_SPEED, speed);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }

    /// A pending seek (targets 0..=7, looped or not, to a position before, at and after the
    /// current one, in state 1 with a tick first), pending steps (0..=5, the state dropping to 0
    /// on some tick, an empty budget pausing), or neither (the one-frame tick). The fake tick
    /// moves the position on by one.
    #[test]
    fn in_seq_instance_update_boundary() {
        run(a5_instance_update, 0x0027_4a30, SEEDS * 3, &|c, r, _| {
            arm5(c);
            fill(c, r, REPLAY, 0x30);
            let state = pick(r, &[0, 1, 2, 2]);
            put32(c, REPLAY + IS_STATE, state);
            let seek = pick(r, &[0xffff_ffff, 0xffff_ffff, 0, 2, 5, 7]);
            put32(c, REPLAY + IS_SEEK, seek);
            let pauses = pick(r, &[0, 1, 3, 0xffff_ffff]);
            put32(c, REPLAY + IS_PAUSES, pauses);
            let steps = pick(r, &[0, 0, 1, 3, 5]);
            put32(c, REPLAY + IS_STEPS, steps);
            let looping = pick(r, &[0, 1]);
            put32(c, REPLAY + IS_LOOP, looping);
            let pos = pick(r, &[0, F_ONE, F_2_5, F_THREE, F_SIX]);
            put32(c, REPLAY + IS_POS, pos);
            let speed = pick(r, &[F_ONE, F_HALF, F_TWO, 0]);
            put32(c, REPLAY + IS_SPEED, speed);
            let len = pick(r, &[0, 1, 3, 5, 20]);
            put32(c, ANS5, len);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }

    /// The busy flags (each place set in turn, or none) and the index answer (-1, 0, positive).
    #[test]
    fn replay_on_rider_wipeout_boundary() {
        run(a5_on_rider_wipeout, 0x0027_08f0, SEEDS, &|c, r, _| {
            arm(c);
            busy_fixture(c, r, false);
            let (id, data) = (r.next_u32(), r.next_u32());
            maybe_stale::<Replay>(c, r, REPLAY);
            args(c, &[REPLAY, id, data]);
        });
    }

    /// Recording or not, slot 0..=3 busy or free.
    #[test]
    fn replay_begin_highlight_boundary() {
        run(a5_begin_highlight, 0x0027_0b88, SEEDS, &|c, r, _| {
            arm5(c);
            fill(c, r, REPLAY, 0x1e0);
            let recording = pick(r, &[0, 0, 0, 5]);
            put32(c, REPLAY + R_STATE, recording);
            let slot = r.next_u32() % 4;
            let busy = pick(r, &[0, 0, 7]);
            put32(c, REPLAY + slot * SLOT_SIZE + R_SLOT_NODE, busy);
            let id = r.next_u32();
            maybe_stale::<Replay>(c, r, REPLAY);
            maybe_stale::<ReplayFrameList>(c, r, REPLAY + FRAME_LIST_AT);
            if slot < 2 {
                maybe_stale::<ReplayHighlight>(c, r, REPLAY + HIGHLIGHTS_AT + SLOT_SIZE * slot);
            }
            args(c, &[REPLAY, slot, id]);
        });
    }

    /// 0..=3 active ramps (end times before and after `t`, so some are unlinked from the head,
    /// the middle and the tail), 0..=3 keys (due and not due), `t` and `dt` of both signs.
    #[test]
    fn in_seq_ramp_track_update_boundary() {
        store_v0!(t, a5_ramp_track_update);
        run(t, 0x0027_3698, SEEDS * 4, &|c, r, _| {
            arm5(c);
            fill(c, r, REPLAY, 0x30);
            fill(c, r, FLAGS5, 4);
            fill(c, r, RAMP5, 0x10);
            let (v, s) = (
                pick(r, &[0, F_ONE, F_TWO]),
                pick(r, &[F_HALF, F_ONE, F_NEG_ONE]),
            );
            put32(c, RAMP5 + RN_VALUE, v);
            put32(c, RAMP5 + RN_SPEED, s);
            let len = r.next_u32() % 4;
            let head = nodes5(c, r, len, RN_END, RN_NEXT, &[0, 1, 3, 50, 0xffff_ffff]);
            put32(c, REPLAY + RAMP_ACTIVE, head);
            for i in 0..len {
                maybe_stale::<ObjectEntry>(c, r, NODES5 + 0x40 * i);
            }
            maybe_stale::<ObjectEntry>(c, r, RAMP5);
            let len = r.next_u32() % 4;
            let key = keys5(c, r, len, 4, &[0, 1, 3, 50]);
            put32(c, REPLAY + TRK_CURSOR, key);
            c.f[12] = pick(r, &[0, F_ONE, F_2_5, F_FIFTY, F_NEG_ONE]);
            c.f[13] = pick(r, &[F_HALF, F_ONE, 0, 0x3c88_8889, F_NEG_ONE]);
            maybe_stale::<ScriptChannelObject>(c, r, REPLAY);
            args(c, &[REPLAY, FLAGS5]);
        });
    }

    /// Free lists of 0..=3 blocks of assorted sizes, requests that fit exactly, with a split,
    /// not at all, in the first, a later block (so the previous block is relinked) or none.
    #[test]
    fn in_seq_heap_alloc_boundary() {
        store_v0!(t, a5_heap_alloc);
        run(t, 0x0027_2308, SEEDS * 4, &|c, r, _| {
            fill(c, r, HEAP5, 0x10);
            let len = r.next_u32() % 4;
            for i in 0..len {
                let n = ARENA5 + 0x80 * i;
                fill(c, r, n, 0x20);
                let size = pick(r, &[4, 0x10, 0x20, 0x28, 0x30, 0x80]);
                put32(c, n, size);
                let next = if i + 1 < len { n + 0x80 } else { 0 };
                put32(c, n + HEAP_BLOCK_NEXT, next);
            }
            let head = if len == 0 { 0 } else { ARENA5 };
            put32(c, HEAP5 + HEAP_FREE_LIST, head);
            let want = pick(r, &[0, 1, 4, 5, 0x10, 0x11, 0x20, 0x3d]);
            maybe_stale::<InSeq>(c, r, HEAP5 - IN_SEQ_HEAP);
            args(c, &[HEAP5, want]);
        });
    }

    /// 0..=3 active events (end before and after the time: head, middle and tail unlinked), 0..=3
    /// keys (due and not due).
    #[test]
    fn in_seq_span_track_update_boundary() {
        store_v0!(t, a5_span_track_update);
        run(t, 0x0027_2f28, SEEDS * 4, &|c, r, _| {
            arm5(c);
            fill(c, r, REPLAY, 0x30);
            fill(c, r, FLAGS5, 4);
            let len = r.next_u32() % 4;
            let head = nodes5(c, r, len, SN_END, SN_NEXT, &[0, 1, 3, 50, 0xffff_ffff]);
            put32(c, REPLAY + SPAN_ACTIVE, head);
            for i in 0..len {
                maybe_stale::<BlockEntry>(c, r, NODES5 + 0x40 * i);
            }
            let len = r.next_u32() % 4;
            let key = keys5(c, r, len, 4, &[0, 1, 3, 50]);
            put32(c, REPLAY + TRK_CURSOR, key);
            c.f[12] = pick(r, &[0, F_ONE, F_2_5, F_FIFTY, F_NEG_ONE]);
            maybe_stale::<ScriptChannelBlock>(c, r, REPLAY);
            args(c, &[REPLAY, FLAGS5]);
        });
    }

    /// 0..=3 keys (due and not due), the remembered time equal to the time or not.
    #[test]
    fn in_seq_event_track_update_boundary() {
        store_v0!(t, a5_event_track_update);
        run(t, 0x0027_3330, SEEDS * 4, &|c, r, _| {
            arm5(c);
            fill(c, r, REPLAY, 0x30);
            fill(c, r, FLAGS5, 4);
            let len = r.next_u32() % 4;
            let key = keys5(c, r, len, 2, &[0, 1, 3, 50]);
            put32(c, REPLAY + TRK_CURSOR, key);
            let time = pick(r, &[0, F_ONE, F_2_5, F_FIFTY, F_NEG_ONE]);
            c.f[12] = time;
            let pending = pick(r, &[time, time, 0, F_TWO]);
            put32(c, REPLAY + EVENT_PENDING, pending);
            maybe_stale::<ScriptChannelEvent>(c, r, REPLAY);
            args(c, &[REPLAY, FLAGS5]);
        });
    }

    /// Idle, no comm object, a comm object; 0..=3 players of every kind (0 delete, 1..=3
    /// release, 4 nothing); with no players only the playing flag is cleared.
    #[test]
    fn in_seq_channel_stop_boundary() {
        run(a5_channel_stop, 0x0027_3dc0, SEEDS * 3, &|c, r, _| {
            arm5(c);
            c.hooks.miss = miss5;
            fill(c, r, REPLAY, 0x30);
            owner_fixture(c, r);
            listeners(c, r);
            let n = r.next_u32() % 4;
            header5(c, r, 0, n);
            players5(c, r, &[0, 1, 2, 3, 4, 7]);
            let playing = pick(r, &[0, 1, 1, 1]);
            put32(c, REPLAY + CH_PLAYING, playing);
            let comm = pick(r, &[0, LISTEN_A, LISTEN_A]);
            put32(c, REPLAY + CH_LISTENER_A, comm);
            put32(c, REPLAY + CH_TRACK, HDR5);
            put32(c, REPLAY + CH_TRACK_TABLE, TABLE5);
            put32(c, REPLAY + CH_LISTENER, OWNER);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// 0..=3 tracks with flags 0..=3 and results 0/1, with and without a comm object (no flags:
    /// one call, flags: two); frame and dt random.
    #[test]
    fn in_seq_channel_update_tracks_boundary() {
        store_v0!(t, a5_channel_update_tracks);
        run(t, 0x0027_43e8, SEEDS * 3, &|c, r, _| {
            arm5(c);
            c.hooks.miss = miss5;
            fill(c, r, REPLAY, 0x30);
            listeners(c, r);
            let n = r.next_u32() % 4;
            header5(c, r, 0, n);
            players5(c, r, &[0]);
            for i in 0..4u32 {
                let obj = OBJS5 + 0x80 * i;
                let flags = pick(r, &[0, 0, 1, 2, 3]);
                let result = pick(r, &[0, 1]);
                put32(c, obj + 0x10, flags);
                put32(c, obj + 0x14, result);
            }
            let comm = pick(r, &[0, LISTEN_A, LISTEN_A]);
            put32(c, REPLAY + CH_LISTENER_A, comm);
            put32(c, REPLAY + CH_TRACK, HDR5);
            put32(c, REPLAY + CH_TRACK_TABLE, TABLE5);
            c.f[12] = pick(r, &[0, F_ONE, F_2_5, F_NEG_ONE]);
            c.f[13] = pick(r, &[F_HALF, F_ONE, 0]);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY]);
        });
    }

    /// Not playing (1); no jump (one update); jump with 0..=3 players whose next key is before,
    /// at or after the time (several steps, until an update reports no progress).
    #[test]
    fn in_seq_channel_advance_boundary() {
        store_v0!(t, a5_channel_advance);
        run(t, 0x0027_4100, SEEDS * 4, &|c, r, _| {
            arm5(c);
            c.hooks.miss = miss5;
            fill(c, r, REPLAY, 0x30);
            mask5(c, r);
            let n = r.next_u32() % 4;
            header5(c, r, 0, n);
            players5(c, r, &[0xffff_ffff, 0, 1, 2, 3, 4, 100]);
            let playing = pick(r, &[0, 1, 1, 1]);
            put32(c, REPLAY + CH_PLAYING, playing);
            put32(c, REPLAY + CH_TRACK, HDR5);
            put32(c, REPLAY + CH_TRACK_TABLE, TABLE5);
            let jump = pick(r, &[0, 1, 1, 1]);
            c.f[12] = pick(r, &[0, F_ONE, F_2_5]);
            c.f[13] = pick(r, &[F_ONE, F_THREE, F_FOUR, F_TWENTY]);
            c.f[14] = pick(r, &[F_HALF, F_ONE]);
            maybe_stale::<ScriptPlayerEntity>(c, r, REPLAY);
            args(c, &[REPLAY, jump]);
        });
    }

    /// 0..=3 channels with progress answers of both kinds; speed above and at or below 1, the
    /// time at and off an integer, the integer part moving or not (the jump flag); no listener
    /// and a listener.
    #[test]
    fn in_seq_instance_advance_boundary() {
        store_v0!(t, a5_instance_advance);
        run(t, 0x0027_51a0, SEEDS * 4, &|c, r, _| {
            arm5(c);
            c.hooks.miss = miss5;
            fill(c, r, REPLAY, 0x30);
            listeners5(c, r);
            mask5(c, r);
            let count = r.next_u32() % 4;
            instance5(c, r, count);
            let listener = pick(r, &[0, LISTEN_A, LISTEN_A]);
            put32(c, ANS5 + 4, listener);
            c.f[12] = pick(r, &[0, F_HALF, F_ONE, F_1_5, F_TWO, F_2_5]);
            c.f[13] = pick(r, &[0, F_HALF, F_ONE, F_1_5, F_TWO, F_2_5]);
            c.f[14] = pick(r, &[F_HALF, F_ONE, F_1_5, F_TWO]);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }

    /// Every state (0 idle, 1 starting, 2 playing, 3 stopping, 4 finished, 5 other), paused or
    /// not, looping or not, a stop request, 0..=2 channels, no listener or a listener (with the
    /// loop answer 0 or 1), the length 0..=10 (never 0 where the time is advanced), positions
    /// before and after the end.
    #[test]
    fn in_seq_instance_tick_boundary() {
        run(a5_instance_tick, 0x0027_4de0, SEEDS * 6, &|c, r, _| {
            arm5(c);
            c.hooks.miss = miss5;
            fill(c, r, REPLAY, 0x30);
            listeners5(c, r);
            let count = r.next_u32() % 3;
            instance5(c, r, count);
            let state = pick(r, &[0, 1, 1, 2, 2, 3, 3, 4, 4, 5]);
            put32(c, REPLAY + IS_STATE, state);
            let pauses = pick(r, &[0, 0, 0, 1, 0xffff_ffff]);
            put32(c, REPLAY + IS_PAUSES, pauses);
            let looping = pick(r, &[0, 1]);
            put32(c, REPLAY + IS_LOOP, looping);
            let stop = pick(r, &[0, 0, 0, 1]);
            put32(c, REPLAY + IS_STOP_REQUEST, stop);
            let speed = pick(r, &[F_HALF, F_ONE, F_TWO, F_THREE, F_FIFTY, F_NEG_ONE]);
            put32(c, REPLAY + IS_SPEED, speed);
            let pos = pick(r, &[0, F_HALF, F_ONE, F_2_5, F_FOUR, F_NINE, F_TWENTY]);
            put32(c, REPLAY + IS_POS, pos);
            // The state a tick moves on from state 1 is 2.
            let advancing = matches!(state, 3 | 4);
            let len = if advancing {
                pick(r, &[1, 2, 3, 5, 10])
            } else {
                pick(r, &[0, 1, 3, 10])
            };
            put32(c, ANS5, len);
            let listener = pick(r, &[0, LISTEN_A, LISTEN_A]);
            put32(c, ANS5 + 4, listener);
            let keep = pick(r, &[0, 1]);
            put32(c, ANS5 + 8, keep);
            maybe_stale::<ScriptMainNode>(c, r, REPLAY - NODE_PLAYER);
            args(c, &[REPLAY]);
        });
    }
}
