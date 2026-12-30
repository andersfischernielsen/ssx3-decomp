//! `src/replay/replaycache.cpp`, part 8, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-replaycache-8`): the replay player's frame stepping and snapshot recycling,
//! the rider-event and load entry points, the highlight search, the instrument-sequence
//! instance/channel restart and run-to-end drivers, and the curve track's small accessors.
//!
//! The `Replay` is typed (`ssx3_game_base::replay`); the sequence players, entities and spline
//! channels are typed too (`ssx3_game_base::inseq_state`, issue #407). The script data they point
//! to (headers, channel records), the channel-pointer tables and the vtables stay guest bytes.
//!
//! Every callee (and every function of this file or of its neighbours that another function
//! here calls, `Replay_StepFrame` into itself included) is a `gcall` by address, so the call
//! logs match the old bodies'.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames (the
//! cursor and event words handed to register-level callees are lent guest memory of 0x10 bytes,
//! `scratch::lend`), the stale argument registers the old bodies
//! pass on to callees that take fewer arguments (a channel player's `Stop()` got the player in
//! `a1`), and the register leftovers. The speed the old run-to-end body keeps in `f20`/`f21` is
//! the raw word of the field (`lwc1`/`swc1`), kept as `u32` bits here.

/// `InSeq_InstanceStart(instance, script)`.
#[cfg(test)]
const INSEQ_INSTANCE_START: u32 = 0x0027_4830;
/// `InSeq_InstanceUpdate(instance)` (`cScriptPlayerMain_UpdateFrame`).
#[cfg(test)]
const INSEQ_INSTANCE_UPDATE: u32 = 0x0027_4a30;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{
    read_channel_spline, read_script_player, read_script_player_entity, with_channel_spline,
    with_script_player,
};
use ssx3_game_base::race::{Ai, GameCamera, GameModule, ai_table_word, read_rider};
use ssx3_game_base::replay::{
    FRAME_LIST_AT, ReplayFrame, read_frame, read_frame_list, read_replay, with_replay,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `InSeq_GetInstance(self, id)`.
const INSEQ_GET_INSTANCE: u32 = 0x0027_2cc0;
/// `InSeq_InstanceRunToEnd(instance, flag)`.
#[cfg(test)]
const INSEQ_INSTANCE_RUN_TO_END: u32 = 0x0027_4868;
/// `InSeq_BlockGetSize(block)`.
#[cfg(test)]
const INSEQ_BLOCK_GET_SIZE: u32 = 0x0027_43c0;
/// `Replay_FreeSnapshot(replay, node)`.
#[cfg(test)]
const REPLAY_FREE_SNAPSHOT: u32 = 0x0027_0238;
/// `Replay_FindSnapshot(replay, tick)`.
const REPLAY_FIND_SNAPSHOT: u32 = 0x0026_e448;
/// `RunList_Seek(run_list, position)`.
#[cfg(test)]
const RUN_LIST_SEEK: u32 = 0x0026_d4d8;
/// `Replay_RestoreSnapshot(replay, snapshot)`.
#[cfg(test)]
const REPLAY_RESTORE_SNAPSHOT: u32 = 0x0026_db88;
/// `Replay_SeekToSnapshot(replay, index)`.
#[cfg(test)]
const REPLAY_SEEK_TO_SNAPSHOT: u32 = 0x0027_02f8;
/// `Replay_StepFrame(replay, reset)` (this unit's own function, called through the table).
#[cfg(test)]
const REPLAY_STEP_FRAME: u32 = 0x0027_03f0;
/// `Replay_SetState(replay, state)`.
#[cfg(test)]
const REPLAY_SET_STATE: u32 = 0x0026_f4a0;
/// The chase camera's clear-override call on the view's controller.
const CHASE_CLEAR_OVERRIDE: u32 = 0x0016_20d0;
/// `GameViews_Update(views)`.
const GAME_VIEWS_UPDATE: u32 = 0x0022_e840;
/// `Replay_FindRiderIndex(rider_id)`.
#[cfg(test)]
const REPLAY_FIND_RIDER_INDEX: u32 = 0x0027_0730;
/// `Replay_EmptyRiderHook(replay, data)`.
const REPLAY_EMPTY_RIDER_HOOK: u32 = 0x0027_05a8;
/// `Replay_BeginHighlight(replay, slot, data)`.
#[cfg(test)]
const REPLAY_BEGIN_HIGHLIGHT: u32 = 0x0027_0b88;
/// `SnapshotList_Clear(list)`.
#[cfg(test)]
const SNAPSHOT_LIST_CLEAR: u32 = 0x0026_e5c0;
/// `Replay_AllocSnapshot(replay)`.
#[cfg(test)]
const REPLAY_ALLOC_SNAPSHOT: u32 = 0x0027_0130;
/// `Snapshot_Read(node, &cursor)`.
#[cfg(test)]
const SNAPSHOT_READ: u32 = 0x0026_d678;
/// `SnapshotList_PushBack(list, node)`.
#[cfg(test)]
const SNAPSHOT_LIST_PUSH_BACK: u32 = 0x0026_e5d0;
/// `ReplayCache_Read(cache, &cursor)`.
#[cfg(test)]
const REPLAY_CACHE_READ: u32 = 0x0026_d558;

// --- Guest data. --------------------------------------------------------------------------------

/// `SSXApp` pointer (`gp - 0x848`), its `Game` at `+0x84` and the game's world at `+0xc` of that.
const SSX_APP: u32 = 0x004a_28a8;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_WORLD: u32 = 0xc;
/// The game's view manager (`cGameViewMan`) at `+0x84` of the game; its `PlayerCamera[0]` is at
/// `+4` (read through `view_camera`), which has the camera's controller at `+0xa8`, whose vtable
/// pointer is at `+0x14` (slot `+0x20` is the redraw).
#[cfg(test)]
const GAME_VIEWS: u32 = 0x84;
#[cfg(test)]
const VIEWS_FIRST: u32 = 0x4;
const CONTROLLER_VTABLE: u32 = 0x14;
const CONTROLLER_REDRAW_SLOT: u32 = 0x20;
const REPLAY_PART_DATA: u32 = 0xfc;

/// `Replay_SetState` state 3: the replay has ended; state 8: just loaded.
const STATE_ENDED: u32 = 3;
const STATE_LOADED: u32 = 8;
/// A frame's `Ranking` (`+0x20`), for a player index past the two ranking words.
const FRAME_RANKING: u32 = 0x20;
/// A replay's `InputCache` (`+0x48c`), for a slot past the two caches.
const INPUT_CACHE_AT: u32 = 0x48c;
// A saved replay: the snapshot count, the header words, the mode and the data.
const S_COUNT: u32 = 0x4;
const S_SEGMENT: u32 = 0x8;
const S_FLAG: u32 = 0xc;
const S_SAVED_A: u32 = 0x10;
const S_RECORD_TICK: u32 = 0x14;
const S_MODE: u32 = 0x18;
const S_DATA: u32 = 0x28;
// A sequence header: the channel count at `+1`, the first block at `+ u16 at +2`.
const SEQ_COUNT: u32 = 0x1;
const SEQ_FIRST: u32 = 0x2;
/// The entity's system header (script data): the record offset (a halfword at `+0`), the
/// channel count and an id.
const HDR_COUNT: u32 = 0x2;
const HDR_ID: u32 = 0x3;
/// A channel record: the payload size (a halfword) at `+2`, the payload after the 4 byte head.
const REC_SIZE: u32 = 0x2;
const REC_HEAD: u32 = 4;
/// A channel player's vtable pointer (at `+4`) and its slots: `Play` at `+0x8`, `Stop` at `+0x10`.
const PLAYER_VTABLE: u32 = 0x4;
const PLAYER_PLAY_SLOT: u32 = 0x8;
const PLAYER_STOP_SLOT: u32 = 0x10;
/// The entity comm's vtable pointer (at `+0`) and its slots: `OnInSeqKeyEvent` at `+0x18`,
/// `OnInSeqUpdate` at `+0x20`.
const COMM_VTABLE: u32 = 0x0;
const COMM_KEY_EVENT_SLOT: u32 = 0x18;
const COMM_UPDATE_SLOT: u32 = 0x20;
/// A spline channel's `mCurrKeyValue` (`GetValue` answers its address).
const CT_VALUE: u32 = 0x1c;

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

/// Call the virtual method at byte offset `slot` of the vtable whose pointer is at `obj +
/// vtable_at` (`{ i16 delta; i16; u32 fn }`, `this = obj + delta`) with up to three more
/// arguments.
fn vcall(c: &mut Cpu, obj: u32, vtable_at: u32, slot: u32, a: [u32; 3]) -> R<u32> {
    let vtable = rd32(c, obj.wrapping_add(vtable_at));
    let at = vtable.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let target = rd32(c, at.wrapping_add(4));
    gcall(c, target, [obj.wrapping_add(delta), a[0], a[1], a[2]])
}

/// A frame's ranking word of column `index` (`Ranking`, then `HighlightEndTick` for the two
/// columns past it); `None` past those.
fn ranking_of(f: &ReplayFrame, index: u32) -> Option<i32> {
    match index {
        0 | 1 => Some(f.ranking[index as usize]),
        2 | 3 => Some(f.highlight_end_tick[index as usize - 2]),
        _ => None,
    }
}

/// The ranking word of column `index` of `frame`.
fn ranking_word(c: &mut Cpu, frame: u32, index: u32) -> i32 {
    match read_frame(c, frame, |f| ranking_of(f, index)) {
        Some(v) => v,
        None => rd32(
            c,
            frame.wrapping_add(FRAME_RANKING.wrapping_add(index << 2)),
        ) as i32,
    }
}

/// Whether the replay lets a rider event through: none of the busy flags (`AutoReplay`,
/// `InstantReplay`, `ReplayError`, `EndReplay`) nor the state word is set.
fn replay_idle(c: &mut Cpu, replay: u32) -> bool {
    read_replay(c, replay, |r| {
        r.auto_replay | r.instant_replay | r.replay_error | r.end_replay | r.state
    }) == 0
}

// --- Functions. ---------------------------------------------------------------------------------

/// `InSeq_InstanceRestart(player)` (0x274810): `InSeq_InstanceStart(player, mLoopScript)`.
/// Answers what the start answered.
pub fn in_seq_instance_restart(c: &mut Cpu, this: u32) -> R<u32> {
    let script = read_script_player(c, this, |p| p.loop_script) as u32;
    crate::replaycache::call_a5_instance_start(c, this, script)
}

/// `cScriptPlayerMain_Preview(this, flag)` (0x274868, `InSeq_InstanceRunToEnd`): stores `flag` as
/// the preview comm interface, starts the player at speed 1.0 and updates it until its play
/// state is stopped, then puts the saved speed and loop script back and clears the interface.
/// The speed is put to 1.0 again before every update.
pub fn in_seq_instance_run_to_end(c: &mut Cpu, this: u32, flag: u32) -> R<()> {
    let (saved_speed, saved_script) = with_script_player(c, this, |p| {
        let saved = (p.play_speed.to_bits(), p.loop_script);
        p.preview_comm_interface = flag;
        p.play_speed = 1.0;
        saved
    });
    crate::replaycache::call_a5_instance_start(c, this, 0)?;
    while read_script_player(c, this, |p| p.play_state) != 0 {
        with_script_player(c, this, |p| p.play_speed = 1.0);
        crate::replaycache::call_a5_instance_update(c, this)?;
    }
    with_script_player(c, this, |p| {
        p.play_speed = f32::from_bits(saved_speed);
        p.loop_script = saved_script;
        p.preview_comm_interface = 0;
    });
    Ok(())
}

/// `InSeq_InstanceGetData(player)` (0x274c58): `mpData`.
pub fn in_seq_instance_get_data(c: &mut Cpu, this: u32) -> u32 {
    read_script_player(c, this, |p| p.data)
}

/// `InSeq_InstanceGetOwner(player)` (0x274c60): `mpManager` (the `InSeq`).
pub fn in_seq_instance_get_owner(c: &mut Cpu, this: u32) -> u32 {
    read_script_player(c, this, |p| p.manager)
}

/// `InSeq_GetChannelCount(sequence)` (0x274c68): the byte at `+1` of a sequence header.
pub fn in_seq_get_channel_count(c: &mut Cpu, seq: u32) -> u32 {
    c.lbu(seq.wrapping_add(SEQ_COUNT)) as u32
}

/// `InSeq_FindChannelData(sequence, count)` (0x274d90): walks `count` blocks of a sequence. The
/// first block is at `seq + u16 at +2`; each step adds the block's size word
/// (`InSeq_BlockGetSize`). Returns the address after the last block walked.
pub fn in_seq_find_channel_data(c: &mut Cpu, seq: u32, count: u32) -> R<u32> {
    let first = c.lhu(seq.wrapping_add(SEQ_FIRST)) as u32;
    let mut at = seq.wrapping_add(first);
    let mut left = count;
    while left != 0 {
        left = left.wrapping_sub(1);
        let size = crate::replaycache_7::call_block_get_size(c, at)?;
        at = at.wrapping_add(size);
    }
    Ok(at)
}

/// `Highlight* Replay_FindWeakestHighlight(replay, index, best, positive)` (0x270c58): scan the
/// snapshot list for nodes that are not busy (`+0x1f`), have `index` set in their mask (`+0x1e`)
/// and whose value in column `index` (the word at `+0x20 + 4 * index`) is positive (negative
/// when `positive` is zero) and not better than `best`'s; each such node replaces `best`.
/// Returns `best`. A leaf.
pub fn replay_find_weakest_highlight(
    c: &mut Cpu,
    replay: u32,
    index: u32,
    best: u32,
    positive: u32,
) -> u32 {
    let mut best = best;
    let mut node = read_frame_list(c, replay.wrapping_add(FRAME_LIST_AT), |l| l.tail);
    while node != 0 {
        let (mask, busy, value, next) = read_frame(c, node, |f| {
            (f.highlights as u32, f.chapter, ranking_of(f, index), f.next)
        });
        if (mask >> (index & 31)) & 1 != 0 && busy == 0 {
            let value = match value {
                Some(v) => v,
                None => ranking_word(c, node, index),
            };
            if positive != 0 && value > 0 {
                if ranking_word(c, best, index) >= value {
                    best = node;
                }
            } else if positive == 0 && value < 0 && value >= ranking_word(c, best, index) {
                best = node;
            }
        }
        node = next;
    }
    best
}

/// `void InSeq_RunToEnd(self, id, flag)` (0x272aa0): runs `InSeq_InstanceRunToEnd(flag)` on
/// `InSeq_GetInstance(self, id)`.
pub fn in_seq_run_to_end(c: &mut Cpu, this: u32, id: u32, flag: u32) -> R<()> {
    let instance = gcall(c, INSEQ_GET_INSTANCE, [this, id])?;
    call_instance_run_to_end(c, instance, flag)?;
    Ok(())
}

/// `u32 InSeq_ChannelRestart(entity)` (0x273f68, `cScriptPlayerEntity::Restart`): restarts a
/// playing entity. Stops each channel player, plays its channel record again (`Play(data,
/// entity, &events)`) and tells the entity comm about the events the channels raised
/// (`OnInSeqKeyEvent` when there are any, then `OnInSeqUpdate`, both with `0.0` in `f12` and the
/// update with `0.0` in `f13` too). Returns whether any channel changed (0 when the entity is
/// not playing). The header, the players table and the comm are read again after every call.
pub fn in_seq_channel_restart(c: &mut Cpu, this: u32) -> R<u32> {
    if read_script_player_entity(c, this, |e| e.is_playing) == 0 {
        return Ok(0);
    }
    // The events word each channel's `Play` fills: guest memory.
    lend(c, 0x10, |c, events| channel_restart_body(c, this, events))
}

fn channel_restart_body(c: &mut Cpu, this: u32, events: u32) -> R<u32> {
    let header = read_script_player_entity(c, this, |e| e.system_header);
    let first = c.lhu(header) as u32;
    let count = c.lbu(header.wrapping_add(HDR_COUNT)) as u32;
    let mut record = header.wrapping_add(first);
    let mut mask = 0u32;
    let mut changed = 0u32;
    let mut index = 0u32;
    if count != 0 {
        loop {
            let head = record;
            let data = record.wrapping_add(REC_HEAD);
            let players = read_script_player_entity(c, this, |e| e.channel_players);
            let player = rd32(c, players.wrapping_add(index << 2));
            vcall(c, player, PLAYER_VTABLE, PLAYER_STOP_SLOT, [0; 3])?;
            wr32(c, events, 0);
            let players = read_script_player_entity(c, this, |e| e.channel_players);
            let player = rd32(c, players.wrapping_add(index << 2));
            let played = vcall(
                c,
                player,
                PLAYER_VTABLE,
                PLAYER_PLAY_SLOT,
                [data, this, events],
            )?;
            let now = (played != 0 || changed != 0) as u32;
            let header = read_script_player_entity(c, this, |e| e.system_header);
            let size = c.lhu(head.wrapping_add(REC_SIZE)) as u32;
            let channels = c.lbu(header.wrapping_add(HDR_COUNT)) as i32;
            let raised = rd32(c, events);
            record = data.wrapping_add(size);
            index = index.wrapping_add(1);
            changed = now;
            mask |= raised;
            if (index as i32) >= channels {
                break;
            }
        }
    }
    let comm = read_script_player_entity(c, this, |e| e.entity_comm);
    if comm != 0 {
        if mask != 0 {
            let header = read_script_player_entity(c, this, |e| e.system_header);
            let id = c.lbu(header.wrapping_add(HDR_ID)) as u32;
            c.f[12] = 0;
            vcall(c, comm, COMM_VTABLE, COMM_KEY_EVENT_SLOT, [this, id, mask])?;
        }
        let (comm, header) =
            read_script_player_entity(c, this, |e| (e.entity_comm, e.system_header));
        let id = c.lbu(header.wrapping_add(HDR_ID)) as u32;
        c.f[12] = 0;
        c.f[13] = 0;
        vcall(c, comm, COMM_VTABLE, COMM_UPDATE_SLOT, [this, id, mask])?;
    }
    Ok(changed)
}

/// `void Replay_RecycleOldestSnapshot(replay)` (0x2701a0, `cReplay_freeOneReplayFrame`): two
/// passes over the live list from the cursor (`+0x3ac`; the second pass starts at the head,
/// `+0x3b0`): walk while the cursor's next two nodes exist; the first node after the cursor
/// whose keep bytes (`+0x1f`, `+0x1e`) are both zero becomes the new cursor's successor
/// (cursor = its next), is freed with `Replay_FreeSnapshot` and the function ends; otherwise
/// the cursor moves on to that node.
pub fn replay_recycle_oldest_snapshot(c: &mut Cpu, replay: u32) -> R<()> {
    let mut cursor = read_replay(c, replay, |r| r.next_candidate);
    for _pass in 0..2 {
        while cursor != 0 {
            let node = read_frame(c, cursor, |f| f.next);
            if node == 0 {
                break;
            }
            let (after, chapter, highlights) =
                read_frame(c, node, |f| (f.next, f.chapter, f.highlights));
            if after == 0 {
                break;
            }
            if chapter == 0 && highlights == 0 {
                with_replay(c, replay, |r| r.next_candidate = after);
                crate::snapshot_control::call_free_snapshot(c, replay, node)?;
                return Ok(());
            }
            cursor = node;
        }
        cursor = read_frame_list(c, replay.wrapping_add(FRAME_LIST_AT), |l| l.tail);
        with_replay(c, replay, |r| r.next_candidate = cursor);
    }
    Ok(())
}

/// `void Replay_StepFrame(replay, reset)` (0x2703f0): step the replay player one frame. With
/// `reset` it re-finds the current snapshot (`+0x488`), skips a finished one, re-seeks both run
/// lists at `+0x48c` to the snapshot's tick and restores the snapshot; without it the tick
/// (`+0x484`) advances, and past the last tick (`+0x3cc`) the replay either goes to state 3 or,
/// when looping (`+0x61c`), seeks to the start, steps once more with `reset` and redraws the
/// first view.
pub fn replay_step_frame(c: &mut Cpu, replay: u32, reset: u32) -> R<()> {
    if reset != 0 {
        let tick = read_replay(c, replay, |r| r.playback_tick);
        let frame = gcall(c, REPLAY_FIND_SNAPSHOT, [replay, tick as u32])?;
        with_replay(c, replay, |r| r.playback_frame = frame);
    }
    let (mut frame, tail) = read_replay(c, replay, |r| (r.playback_frame, r.save_frame));
    if frame != 0 && frame == tail {
        frame = read_frame(c, frame, |f| f.prev);
        with_replay(c, replay, |r| r.playback_frame = frame);
    }
    if reset != 0 {
        let tick = read_frame(c, frame, |f| f.frame_start_tick);
        let caches = with_replay(c, replay, |r| {
            r.playback_tick = tick;
            r.input_cache
        });
        for cache in caches {
            if cache != 0 {
                crate::playbackman::call_run_list_seek(c, cache, tick as u32)?;
            }
        }
        crate::playbackman::call_restore_snapshot(c, replay, frame)?;
        return Ok(());
    }
    let (tick, end, auto_replay) = read_replay(c, replay, |r| {
        (r.playback_tick, r.end_record_tick, r.auto_replay)
    });
    if tick < end {
        with_replay(c, replay, |r| r.playback_tick = tick.wrapping_add(1));
        return Ok(());
    }
    if auto_replay == 0 {
        with_replay(c, replay, |r| r.playback_tick = end);
        crate::replay_stream::call_set_state(c, replay, STATE_ENDED)?;
        return Ok(());
    }
    crate::snapshot_control::call_seek_to_snapshot(c, replay, 0)?;
    call_step_frame(c, replay, 1)?;
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let views = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let first = view_camera(c, views, 0);
    let controller = c.read_object::<GameCamera, _>(first, |g| g.chase_controller);
    gcall(c, CHASE_CLEAR_OVERRIDE, [controller])?;
    vcall(
        c,
        controller,
        CONTROLLER_VTABLE,
        CONTROLLER_REDRAW_SLOT,
        [0; 3],
    )?;
    gcall(c, GAME_VIEWS_UPDATE, [views])?;
    Ok(())
}

/// `void Replay_OnRiderEvent(replay, player, kind)` (0x2709d8): a rider event while a replay is
/// recorded. Ignored while the replay is busy (`+0x61c`, `+0x620`, `+0x610`, `+0x60c` or the
/// state word set) or when the player's rider is unknown (`Replay_FindRiderIndex(player)`
/// negative); otherwise kind 0 runs the empty rider hook and kind 1 begins a highlight, both
/// with the replay part (`+0x790`) of the object at `world + 0x28 + 4 * player`, `+0xfc`.
pub fn replay_on_rider_event(c: &mut Cpu, replay: u32, player: u32, kind: u32) -> R<()> {
    if !replay_idle(c, replay) {
        return Ok(());
    }
    let index = crate::replaycache::call_find_rider_index(c, player)?;
    if (index as i32) < 0 {
        return Ok(());
    }
    let world = world_ptr(c);
    let object = ai_table_word(c, world, player);
    match kind {
        0 => {
            let metrix = read_rider(c, object, |r| r.metrix);
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            gcall(
                c,
                REPLAY_EMPTY_RIDER_HOOK,
                [replay, metrix.wrapping_add(REPLAY_PART_DATA)],
            )?;
        }
        1 => {
            let metrix = read_rider(c, object, |r| r.metrix);
            crate::replaycache::call_a5_begin_highlight(
                c,
                replay,
                index,
                metrix.wrapping_add(REPLAY_PART_DATA),
            )?;
        }
        _ => {}
    }
    Ok(())
}

/// `int Replay_LoadSaved(replay, save)` (0x271758, `cReplay_load`): rebuild the replay from a
/// saved one. Returns 0 when the save's mode (`save + 0x18`) is not the world's rider count;
/// otherwise stores the header words, clears the snapshot list (`+0x3b0`), reads the save's
/// snapshots (`save + 4` of them: allocate, read from the cursor, push back), then each replay
/// cache slot (`+0x48c`..) that is set (the count is the mode), enters state 8 and returns 1.
/// The cursor (`char*`, starting at `save + 0x28`) is a one-word lent buffer the readers
/// advance.
pub fn replay_load_saved(c: &mut Cpu, replay: u32, save: u32) -> R<u32> {
    let world = world_ptr(c);
    let mode = rd32(c, save.wrapping_add(S_MODE));
    if mode != c.read_object::<Ai, _>(world, |a| a.players_allocated) as u32 {
        return Ok(0);
    }
    // The cursor the readers advance: guest memory.
    lend(c, 0x10, |c, cursor| -> R<u32> {
        let list = replay.wrapping_add(FRAME_LIST_AT);
        let segment = rd32(c, save.wrapping_add(S_SEGMENT));
        let flag = rd32(c, save.wrapping_add(S_FLAG));
        let saved = rd32(c, save.wrapping_add(S_SAVED_A));
        let end = rd32(c, save.wrapping_add(S_RECORD_TICK));
        with_replay(c, replay, |r| {
            r.loaded = 1;
            r.save_frame_ticks = segment as i32;
            r.replay_error = (flag != 0) as u32;
            r.record_tick = saved as i32;
            r.save_frame = 0;
            r.playback_tick = 0;
            r.end_record_tick = end as i32;
        });
        crate::replay::call_snapshot_list_clear(c, list)?;
        wr32(c, cursor, save.wrapping_add(S_DATA));
        if (rd32(c, save.wrapping_add(S_COUNT)) as i32) > 0 {
            let mut i = 0i32;
            loop {
                i = i.wrapping_add(1);
                let node = crate::replaycache::call_alloc_snapshot(c, replay)?;
                crate::playbackman::call_deserialize_snapshot(c, node, cursor)?;
                crate::replay_stream::call_push_snapshot(c, list, node)?;
                if i >= rd32(c, save.wrapping_add(S_COUNT)) as i32 {
                    break;
                }
            }
        }
        if (rd32(c, save.wrapping_add(S_MODE)) as i32) > 0 {
            let mut i = 0u32;
            loop {
                let cache = if i < 2 {
                    read_replay(c, replay, |r| r.input_cache[i as usize])
                } else {
                    rd32(c, replay.wrapping_add(INPUT_CACHE_AT + 4 * i))
                };
                if cache != 0 {
                    crate::playbackman::call_cache_deserialize(c, cache, cursor)?;
                }
                i = i.wrapping_add(1);
                if i as i32 >= rd32(c, save.wrapping_add(S_MODE)) as i32 {
                    break;
                }
            }
        }
        with_replay(c, replay, |r| {
            r.cmd = 1;
            r.state = STATE_LOADED;
        });
        Ok(1)
    })
}

/// `InSeq_CurveTrackStop(track)` (0x272680, `cScriptPlayerChannelSpline::Stop`): clears every
/// field of the spline channel (`mpData` .. `mpNextKey`).
pub fn in_seq_curve_track_stop(c: &mut Cpu, this: u32) {
    with_channel_spline(c, this, |t| {
        t.next_key = 0;
        t.data = 0;
        t.owner = 0;
        t.header = 0;
        t.curr_key = 0;
        t.curr_key_index = 0;
        t.curr_key_value = 0.0;
        t.curr_key_custom = 0;
    });
}

/// `InSeq_CurveTrackGetValuePtr(track)` (0x2752f0): the address of `mCurrKeyValue` (`+0x1c`,
/// inside the typed channel: its readers take a window).
pub fn in_seq_curve_track_get_value_ptr(this: u32) -> u32 {
    this.wrapping_add(CT_VALUE)
}

/// `InSeq_CurveTrack_v05(track)` (0x2752f8, `GetCustom`): `mpCurrKeyCustom`.
pub fn in_seq_curve_track_v05(c: &mut Cpu, this: u32) -> u32 {
    read_channel_spline(c, this, |t| t.curr_key_custom)
}

/// `InSeq_CurveTrackGetNextEventTime(track)` (0x275300): always `-1`.
pub fn in_seq_curve_track_get_next_event_time() -> u32 {
    u32::MAX
}

/// `InSeq_CurveTrackGetType(track)` (0x275308): always 0.
pub fn in_seq_curve_track_get_type() -> u32 {
    0
}

/// `InSeq_CurveTrackGetChannel(track)` (0x275310): `mpOwner` (the entity).
pub fn in_seq_curve_track_get_channel(c: &mut Cpu, this: u32) -> u32 {
    read_channel_spline(c, this, |t| t.owner)
}

/// `InSeq_CurveTrackIsStarted(track)` (0x275318): whether `mpData` is non-zero (the old body
/// compared the sign-extended word with zero unsigned).
pub fn in_seq_curve_track_is_started(c: &mut Cpu, this: u32) -> bool {
    read_channel_spline(c, this, |t| t.data) != 0
}

// --- Register adapters. -------------------------------------------------------------------------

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

/// An adapter for a function with no result that makes calls.
macro_rules! adapter_void {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            let ra = $c.g[RA][0];
            let r: R<()> = $call;
            if r.is_ok() {
                $c.g[RA][0] = ra;
                $c.pc = ra as u32;
            }
        }
    };
}

macro_rules! leaf_void {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            $call;
            ret($c);
        }
    };
}

adapter!(a_instance_restart, |c| {
    let a = arg(c, 0);
    in_seq_instance_restart(c, a)
});
adapter_void!(a_instance_run_to_end, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_instance_run_to_end(c, a, b)
});
fn a_instance_get_data(c: &mut Cpu) {
    adapt(c, e_instance_get_data)
}

fn e_instance_get_data(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_instance_get_data(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_instance_get_owner(c: &mut Cpu) {
    adapt(c, e_instance_get_owner)
}

fn e_instance_get_owner(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_instance_get_owner(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_get_channel_count(c: &mut Cpu) {
    adapt(c, e_get_channel_count)
}

fn e_get_channel_count(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_get_channel_count(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

adapter!(a_find_channel_data, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_find_channel_data(c, a, b)
});
fn a_find_weakest_highlight(c: &mut Cpu) {
    adapt(c, e_find_weakest_highlight)
}

fn e_find_weakest_highlight(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b, d, e) = (a.w(0), a.w(1), a.w(2), a.w(3));
        replay_find_weakest_highlight(c, a, b, d, e)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

adapter_void!(a_run_to_end, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    in_seq_run_to_end(c, a, b, d)
});
adapter!(a_channel_restart, |c| {
    let a = arg(c, 0);
    in_seq_channel_restart(c, a)
});
adapter_void!(a_recycle_oldest_snapshot, |c| {
    let a = arg(c, 0);
    replay_recycle_oldest_snapshot(c, a)
});
adapter_void!(a_step_frame, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_step_frame(c, a, b)
});
adapter_void!(a_on_rider_event, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_on_rider_event(c, a, b, d)
});
adapter!(a_load_saved, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_load_saved(c, a, b)
});
leaf_void!(a_curve_track_stop, |c| {
    let a = arg(c, 0);
    in_seq_curve_track_stop(c, a)
});
fn a_curve_track_get_value_ptr(c: &mut Cpu) {
    adapt(c, e_curve_track_get_value_ptr)
}

fn e_curve_track_get_value_ptr(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_curve_track_get_value_ptr(a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_curve_track_v05(c: &mut Cpu) {
    adapt(c, e_curve_track_v05)
}

fn e_curve_track_v05(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_curve_track_v05(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_curve_track_get_next_event_time(c: &mut Cpu) {
    adapt(c, e_curve_track_get_next_event_time)
}

fn e_curve_track_get_next_event_time(c: &mut Cpu, _: &Args) -> Done {
    let v: u32 = { in_seq_curve_track_get_next_event_time() };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_curve_track_get_type(c: &mut Cpu) {
    adapt(c, e_curve_track_get_type)
}

fn e_curve_track_get_type(c: &mut Cpu, _: &Args) -> Done {
    let v: u32 = in_seq_curve_track_get_type();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_curve_track_get_channel(c: &mut Cpu) {
    adapt(c, e_curve_track_get_channel)
}

fn e_curve_track_get_channel(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_curve_track_get_channel(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_curve_track_is_started(c: &mut Cpu) {
    adapt(c, e_curve_track_is_started)
}

fn e_curve_track_is_started(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_curve_track_is_started(c, a) as u32
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Replay_RecycleOldestSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_recycle_oldest_snapshot(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002701a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_recycle_oldest_snapshot)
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
        let r: R<()> = {
            let a = x0;
            replay_recycle_oldest_snapshot(c, a)
        };
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_StepFrame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_step_frame(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002703f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_step_frame)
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
        let r: R<()> = {
            let (a, b) = (x0, x1);
            replay_step_frame(c, a, b)
        };
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_FindWeakestHighlight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_weakest_highlight(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270c58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_weakest_highlight)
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
        let v: u32 = {
            let (a, b, d, e) = (x0, x1, x2, x3);
            replay_find_weakest_highlight(c, a, b, d, e)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_LoadSaved called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_saved(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00271758;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_saved)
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
            replay_load_saved(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceRestart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_restart(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274810;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_restart)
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
            in_seq_instance_restart(c, a)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceRunToEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_run_to_end(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274868;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_run_to_end)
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
        let r: R<()> = {
            let (a, b) = (x0, x1);
            in_seq_instance_run_to_end(c, a, b)
        };
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_FindChannelData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_channel_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274d90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_channel_data)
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
            in_seq_find_channel_data(c, a, b)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0027_4810, a_instance_restart, "InSeq_InstanceRestart"),
    (0x0027_4868, a_instance_run_to_end, "InSeq_InstanceRunToEnd"),
    (0x0027_4c58, a_instance_get_data, "InSeq_InstanceGetData"),
    (0x0027_4c60, a_instance_get_owner, "InSeq_InstanceGetOwner"),
    (0x0027_4c68, a_get_channel_count, "InSeq_GetChannelCount"),
    (0x0027_4d90, a_find_channel_data, "InSeq_FindChannelData"),
    (
        0x0027_0c58,
        a_find_weakest_highlight,
        "Replay_FindWeakestHighlight",
    ),
    (0x0027_2aa0, a_run_to_end, "InSeq_RunToEnd"),
    (0x0027_3f68, a_channel_restart, "InSeq_ChannelRestart"),
    (
        0x0027_01a0,
        a_recycle_oldest_snapshot,
        "Replay_RecycleOldestSnapshot",
    ),
    (0x0027_03f0, a_step_frame, "Replay_StepFrame"),
    (0x0027_09d8, a_on_rider_event, "Replay_OnRiderEvent"),
    (0x0027_1758, a_load_saved, "Replay_LoadSaved"),
    (0x0027_2680, a_curve_track_stop, "InSeq_CurveTrackStop"),
    (
        0x0027_52f0,
        a_curve_track_get_value_ptr,
        "InSeq_CurveTrackGetValuePtr",
    ),
    (0x0027_52f8, a_curve_track_v05, "InSeq_CurveTrack_v05"),
    (
        0x0027_5300,
        a_curve_track_get_next_event_time,
        "InSeq_CurveTrackGetNextEventTime",
    ),
    (
        0x0027_5308,
        a_curve_track_get_type,
        "InSeq_CurveTrackGetType",
    ),
    (
        0x0027_5310,
        a_curve_track_get_channel,
        "InSeq_CurveTrackGetChannel",
    ),
    (
        0x0027_5318,
        a_curve_track_is_started,
        "InSeq_CurveTrackIsStarted",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, hold_live, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::{
        NODE_PLAYER, ScriptChannelSpline, ScriptMainNode, ScriptPlayerEntity,
    };
    use ssx3_game_base::race::{Rider, with_rider};
    use ssx3_game_base::replay::{
        FREE_FRAME_LIST_AT, HIGHLIGHTS, Replay, ReplayFrame, ReplayFrameList, ReplayHighlight,
        highlight_addr,
    };

    // A `ScriptPlayerEntity`: the system header, the channel players, the playing flag and the
    // entity comm.
    const CH_HEADER: u32 = 0x1c;
    const CH_PLAYERS: u32 = 0x24;
    const CH_PLAYING: u32 = 0x28;
    const CH_COMM: u32 = 0x2c;
    /// A spline channel's `mpData` (the "started" word).
    const CT_STARTED: u32 = 0x8;

    // A `Replay`.
    const R_STATE: u32 = 0x0;
    const R_CURSOR: u32 = 0x3ac;
    const R_LIVE_LIST: u32 = FRAME_LIST_AT;
    const R_RECORD_TICK: u32 = 0x3cc;
    const R_TAIL: u32 = 0x3d0;
    const R_PLAYBACK_TICK: u32 = 0x484;
    const R_PLAYBACK_FRAME: u32 = 0x488;
    const R_CACHES: u32 = 0x48c;
    const R_END_REPLAY: u32 = 0x60c;
    const R_REPLAY_ERROR: u32 = 0x610;
    const R_AUTO_REPLAY: u32 = 0x61c;
    const R_INSTANT_REPLAY: u32 = 0x620;
    // A frame.
    const N_NEXT: u32 = 0x14;
    const N_NEXT_FRAME: u32 = 0x18;
    const N_KEEP_A: u32 = 0x1e;
    const N_KEEP_B: u32 = 0x1f;
    const N_VALUES: u32 = 0x20;
    const N_TICK: u32 = 0x30;

    const VIEW_CONTROLLER: u32 = 0xa8;
    const WORLD_OBJECTS: u32 = 0x28;

    const WORLD_RIDER_COUNT: u32 = 0x7c;

    const SEEDS: u32 = 100;
    /// Gate, call counter, where the wrappers store `v0`, and the answers of the two callees the
    /// fixtures steer (this file's own words).
    const GATE: u32 = DATA + 0x7e00;
    const MAGIC: u32 = 0x6e8a_c3d1;
    const COUNTER: u32 = DATA + 0x7e04;
    const RES: u32 = DATA + 0x7e08;
    const ANS_RIDER: u32 = DATA + 0x7e10;
    const ANS_SNAP: u32 = DATA + 0x7e14;
    /// The replay part the two hooks of a rider event are given (the comparison of the calls
    /// drops trailing arguments).
    const PART_ARG: u32 = DATA + 0x7e18;

    // The fixture data lives in `DATA + 0x70000 ..`.
    /// The object under test (an instance, a replay, an entity or a track).
    const THIS: u32 = DATA + 0x70000;
    /// Snapshot nodes (0x100 apart) and a separate "best" node.
    const NODES: u32 = DATA + 0x71000;
    const BEST: u32 = DATA + 0x71a00;
    /// A saved replay.
    const SAVE: u32 = DATA + 0x72000;
    /// The system header and its records.
    const HDR: u32 = DATA + 0x72200;
    /// The channel players table, the players (0x40 apart) and their vtables.
    const PLAYERS: u32 = DATA + 0x72500;
    const PLAYER_OBJS: u32 = DATA + 0x72600;
    const PLAYER_VTS: u32 = DATA + 0x72800;
    /// The entity comm and its vtable.
    const COMM: u32 = DATA + 0x72a00;
    const COMM_VT: u32 = DATA + 0x72a40;
    /// `SSXApp` -> game -> world, the view list, its first view, the controller and its vtable.
    const APP: u32 = DATA + 0x73000;
    const GAME: u32 = DATA + 0x73100;
    const WORLD: u32 = DATA + 0x73200;
    const VIEWS: u32 = DATA + 0x73400;
    const VIEW: u32 = DATA + 0x73500;
    const CONTROLLER: u32 = DATA + 0x73600;
    const CONTROLLER_VT: u32 = DATA + 0x73700;
    /// Snapshots the replay player steps between.
    const SNAP_A: u32 = DATA + 0x73900;
    const SNAP_B: u32 = DATA + 0x73a00;
    /// The riders' objects (0x800 apart; the replay part is at `+0x790`).
    const OBJS: u32 = DATA + 0x74000;

    /// Dummy call targets (no function there: the machine's miss hook logs them).
    const T_STOP: u32 = 0x4b00;
    const T_PLAY: u32 = 0x4b08;
    const T_KEY: u32 = 0x4b10;
    const T_UPDATE: u32 = 0x4b18;
    const T_REDRAW: u32 = 0x4b20;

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

    /// Keep the replay at `replay` typed (header, both lists, both highlights) and the frames at
    /// `frames`. Call it last in a fixture; the harness writes the objects back before the old
    /// body runs.
    fn hold_replay(c: &mut Cpu, replay: u32, frames: &[u32]) {
        hold_live::<Replay>(c, replay);
        hold_live::<ReplayFrameList>(c, replay + FRAME_LIST_AT);
        hold_live::<ReplayFrameList>(c, replay + FREE_FRAME_LIST_AT);
        for i in 0..HIGHLIGHTS {
            hold_live::<ReplayHighlight>(c, highlight_addr(replay, i));
        }
        for &frame in frames {
            hold_live::<ReplayFrame>(c, frame);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            put32(c, at + 4 * w, r.next_u32());
        }
    }

    /// The miss hook: the channel player's `Play` answers a bit of its data's first word and
    /// raises (writes through its events pointer) the low bits of the second; every other
    /// dummy target is logged and answered as the machine does.
    fn miss(c: &mut Cpu, target: u32) {
        if target == T_PLAY {
            let (data, events) = (c.g[A1][0] as u32, c.g[A3][0] as u32);
            let w0 = c.bus.read32(data);
            let w1 = c.bus.read32(data + 4);
            fakes::fake_call(c, target);
            c.bus.write32(events, w1 & 3);
            c.g[V0][0] = sx(w0 & 1);
            return;
        }
        fakes::fake_call(c, target);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x7e00_0000 ^ entry as u64, 0);
                c.hooks.miss = miss;
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). ---------------------------------------------------------

    /// Answer from the call index, the target and the first argument only; a few callees have
    /// an effect the loops of their callers need (a start sets the state, an update counts it
    /// down) or an answer the fixture steers.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let a0 = c.g[A0][0] as u32;
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ a0 as u64);
        let mut v0 = DATA + 0x77000 + (h as u32 & 0xff0);
        match addr {
            REPLAY_FIND_RIDER_INDEX => v0 = c.bus.read32(ANS_RIDER),
            REPLAY_FIND_SNAPSHOT => v0 = c.bus.read32(ANS_SNAP),
            REPLAY_EMPTY_RIDER_HOOK => put32(c, PART_ARG, c.g[A1][0] as u32),
            REPLAY_BEGIN_HIGHLIGHT => put32(c, PART_ARG, c.g[A2][0] as u32),
            INSEQ_INSTANCE_START => {
                let state = ((h as u32) >> 8) % 4;
                with_script_player(c, a0, |p| p.play_state = state as i32);
            }
            INSEQ_INSTANCE_UPDATE => {
                with_script_player(c, a0, |p| {
                    if p.play_state as u32 > 0 {
                        p.play_state = p.play_state.wrapping_sub(1);
                    }
                });
            }
            _ => {}
        }
        c.g[V0][0] = sx(v0);
        for r in [A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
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
        (fk_start, PV_START, INSEQ_INSTANCE_START, ssx3_ee::s07::OVERRIDE_00274830, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_update, PV_UPDATE, INSEQ_INSTANCE_UPDATE, ssx3_ee::s07::OVERRIDE_00274A30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_instance, PV_GET_INSTANCE, INSEQ_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_00272CC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_run_to_end, PV_RUN_TO_END, INSEQ_INSTANCE_RUN_TO_END, ssx3_ee::s07::OVERRIDE_00274868, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_block_size, PV_BLOCK_SIZE, INSEQ_BLOCK_GET_SIZE, ssx3_ee::s07::OVERRIDE_002743C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_free_snapshot, PV_FREE_SNAPSHOT, REPLAY_FREE_SNAPSHOT, ssx3_ee::s07::OVERRIDE_00270238, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_snapshot, PV_FIND_SNAPSHOT, REPLAY_FIND_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026E448, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_run_list_seek, PV_RUN_LIST_SEEK, RUN_LIST_SEEK, ssx3_ee::s07::OVERRIDE_0026D4D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_restore_snapshot, PV_RESTORE_SNAPSHOT, REPLAY_RESTORE_SNAPSHOT, ssx3_ee::s07::OVERRIDE_0026DB88, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_seek_to_snapshot, PV_SEEK_TO_SNAPSHOT, REPLAY_SEEK_TO_SNAPSHOT, ssx3_ee::s07::OVERRIDE_002702F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_step_frame, PV_STEP_FRAME, REPLAY_STEP_FRAME, ssx3_ee::s07::OVERRIDE_002703F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_state, PV_SET_STATE, REPLAY_SET_STATE, ssx3_ee::s07::OVERRIDE_0026F4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_chase_clear, PV_CHASE_CLEAR, CHASE_CLEAR_OVERRIDE, ssx3_ee::s01::OVERRIDE_001620D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_views_update, PV_VIEWS_UPDATE, GAME_VIEWS_UPDATE, ssx3_ee::s05::OVERRIDE_0022E840, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_rider, PV_FIND_RIDER, REPLAY_FIND_RIDER_INDEX, ssx3_ee::s07::OVERRIDE_00270730, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_empty_hook, PV_EMPTY_HOOK, REPLAY_EMPTY_RIDER_HOOK, ssx3_ee::s07::OVERRIDE_002705A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_begin_highlight, PV_BEGIN_HIGHLIGHT, REPLAY_BEGIN_HIGHLIGHT, ssx3_ee::s07::OVERRIDE_00270B88, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_clear, PV_LIST_CLEAR, SNAPSHOT_LIST_CLEAR, ssx3_ee::s07::OVERRIDE_0026E5C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_alloc_snapshot, PV_ALLOC_SNAPSHOT, REPLAY_ALLOC_SNAPSHOT, ssx3_ee::s07::OVERRIDE_00270130, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_snapshot_read, PV_SNAPSHOT_READ, SNAPSHOT_READ, ssx3_ee::s07::OVERRIDE_0026D678, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_push_back, PV_PUSH_BACK, SNAPSHOT_LIST_PUSH_BACK, ssx3_ee::s07::OVERRIDE_0026E5D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cache_read, PV_CACHE_READ, REPLAY_CACHE_READ, ssx3_ee::s07::OVERRIDE_0026D558, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// `SSXApp` -> game -> world with `count` riders, the table of rider objects at `+0x28`
    /// (four, each with a random replay part), and the view list down to the controller whose
    /// redraw slot has a delta and `T_REDRAW`.
    fn world_with(c: &mut Cpu, r: &mut Rng, count: u32) {
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_WORLD, WORLD);
        put32(c, WORLD + WORLD_RIDER_COUNT, count);
        for i in 0..4u32 {
            let object = OBJS + 0x800 * i;
            put32(c, WORLD + WORLD_OBJECTS + 4 * i, object);
            let metrix = r.next_u32();
            with_rider(c, object, |r| r.metrix = metrix);
        }
        put32(c, GAME + GAME_VIEWS, VIEWS);
        put32(c, VIEWS + VIEWS_FIRST, VIEW);
        put32(c, VIEW + VIEW_CONTROLLER, CONTROLLER);
        put32(c, CONTROLLER + CONTROLLER_VTABLE, CONTROLLER_VT);
        let delta = pick(r, &[0, 8, 0xffff_fff8]);
        c.bus
            .write16(CONTROLLER_VT + CONTROLLER_REDRAW_SLOT, delta as u16);
        put32(c, CONTROLLER_VT + CONTROLLER_REDRAW_SLOT + 4, T_REDRAW);
    }

    // --- Tests. ----------------------------------------------------------------------------------

    #[test]
    fn in_seq_instance_restart_boundary() {
        store_v0!(t, a_instance_restart);
        run(t, 0x0027_4810, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, THIS, 0x20);
            maybe_stale::<ScriptMainNode>(c, r, THIS - NODE_PLAYER);
            args(c, &[THIS]);
        });
    }

    /// The start leaves state 0 (no update), 1, 2 or 3 (that many updates); random saved speed,
    /// loop script and flag.
    #[test]
    fn in_seq_instance_run_to_end_boundary() {
        run(a_instance_run_to_end, 0x0027_4868, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, THIS, 0x20);
            let flag = r.next_u32();
            maybe_stale::<ScriptMainNode>(c, r, THIS - NODE_PLAYER);
            args(c, &[THIS, flag]);
        });
    }

    #[test]
    fn in_seq_instance_get_data_boundary() {
        store_v0!(t, a_instance_get_data);
        run(t, 0x0027_4c58, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            maybe_stale::<ScriptMainNode>(c, r, THIS - NODE_PLAYER);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn in_seq_instance_get_owner_boundary() {
        store_v0!(t, a_instance_get_owner);
        run(t, 0x0027_4c60, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            maybe_stale::<ScriptMainNode>(c, r, THIS - NODE_PLAYER);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn in_seq_get_channel_count_boundary() {
        store_v0!(t, a_get_channel_count);
        run(t, 0x0027_4c68, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            args(c, &[THIS]);
        });
    }

    /// Counts 0 (no walk) to 4; the first-block offset random (the walk only adds to it).
    #[test]
    fn in_seq_find_channel_data_boundary() {
        store_v0!(t, a_find_channel_data);
        run(t, 0x0027_4d90, SEEDS, &|c, r, seed| {
            arm(c);
            fill(c, r, THIS, 0x20);
            args(c, &[THIS, seed % 5]);
        });
    }

    /// Lists of 0 to 6 nodes with random masks, busy bytes and signed values (zero, positive,
    /// negative, equal); every column 0..3; `positive` zero, one and another non-zero word;
    /// the best node a list node or a separate one.
    #[test]
    fn replay_find_weakest_highlight_boundary() {
        store_v0!(t, a_find_weakest_highlight);
        run(t, 0x0027_0c58, 400, &|c, r, seed| {
            fill(c, r, THIS + 0x3a0, 0x20);
            let len = seed % 7;
            let values = [
                0,
                1,
                5,
                9,
                0xffff_ffff,
                0xffff_fffb,
                0x8000_0000,
                0x7fff_ffff,
            ];
            let mut next = 0;
            for i in (0..len).rev() {
                let node = NODES + 0x100 * i;
                fill(c, r, node, 0x10);
                put32(c, node + N_NEXT, next);
                let mask = pick(r, &[0xff, 0xff, 0x0f, 0x05, 0]);
                c.bus.write8(node + N_KEEP_A, mask as u8);
                let busy = pick(r, &[0, 0, 0, 1]);
                c.bus.write8(node + N_KEEP_B, busy as u8);
                for col in 0..4 {
                    let v = pick(r, &values);
                    put32(c, node + N_VALUES + 4 * col, v);
                }
                next = node;
            }
            put32(c, THIS + R_LIVE_LIST, next);
            fill(c, r, BEST, 0x10);
            for col in 0..4 {
                let v = pick(r, &values);
                put32(c, BEST + N_VALUES + 4 * col, v);
            }
            let best = if len > 0 && seed % 3 == 0 {
                NODES + 0x100 * (seed % len)
            } else {
                BEST
            };
            if seed % 2 == 0 {
                let nodes: Vec<u32> = (0..len).map(|i| NODES + 0x100 * i).collect();
                hold_replay(c, THIS, &nodes);
            }
            let index = pick(r, &[0, 1, 2, 3]);
            let positive = pick(r, &[0, 1, 0x8000_0000]);
            args(c, &[THIS, index, best, positive]);
        });
    }

    #[test]
    fn in_seq_run_to_end_boundary() {
        run(a_run_to_end, 0x0027_2aa0, SEEDS, &|c, r, _| {
            arm(c);
            let (a, b, d) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[a, b, d]);
        });
    }

    /// An entity not playing; playing with 0 to 3 channels (records of 8, 16 or 32 payload
    /// bytes, their players' `Play` answering 0 or 1 and raising 0..3), the comm absent or
    /// present (no events: only the update; events: both).
    #[test]
    fn in_seq_channel_restart_boundary() {
        store_v0!(t, a_channel_restart);
        run(t, 0x0027_3f68, 300, &|c, r, seed| {
            fill(c, r, THIS, 0x20);
            let count = seed % 4;
            let playing = pick(r, &[0, 1, 1, 1]);
            let with_comm = r.next_u32() % 3 != 0;
            put32(c, THIS + CH_PLAYING, playing);
            put32(c, THIS + CH_HEADER, HDR);
            put32(c, THIS + CH_PLAYERS, PLAYERS);
            put32(c, THIS + CH_COMM, if with_comm { COMM } else { 0 });
            fill(c, r, HDR, 4);
            c.bus.write16(HDR, 8);
            c.bus.write8(HDR + HDR_COUNT, count as u8);
            let mut record = HDR + 8;
            for i in 0..count {
                let size = pick(r, &[8, 16, 32]);
                fill(c, r, record, 12);
                c.bus.write16(record + REC_SIZE, size as u16);
                record += REC_HEAD + size;
                let player = PLAYER_OBJS + 0x40 * i;
                let vtable = PLAYER_VTS + 0x40 * i;
                fill(c, r, player, 8);
                put32(c, player + PLAYER_VTABLE, vtable);
                for (slot, target) in [(PLAYER_PLAY_SLOT, T_PLAY), (PLAYER_STOP_SLOT, T_STOP)] {
                    let delta = pick(r, &[0, 8, 0xffff_fff8]);
                    c.bus.write16(vtable + slot, delta as u16);
                    put32(c, vtable + slot + 4, target);
                }
                put32(c, PLAYERS + 4 * i, player);
            }
            put32(c, COMM + COMM_VTABLE, COMM_VT);
            for (slot, target) in [(COMM_KEY_EVENT_SLOT, T_KEY), (COMM_UPDATE_SLOT, T_UPDATE)] {
                let delta = pick(r, &[0, 8, 0xffff_fff8]);
                c.bus.write16(COMM_VT + slot, delta as u16);
                put32(c, COMM_VT + slot + 4, target);
            }
            maybe_stale::<ScriptPlayerEntity>(c, r, THIS);
            args(c, &[THIS]);
        });
    }

    /// Chains of 0 to 5 nodes with the cursor on a node or empty, the keep bytes mostly zero:
    /// the walk ends early (cursor empty, one or two nodes left), frees a node, or goes round
    /// to the head for the second pass and gives up.
    #[test]
    fn replay_recycle_oldest_snapshot_boundary() {
        run(
            a_recycle_oldest_snapshot,
            0x0027_01a0,
            400,
            &|c, r, seed| {
                arm(c);
                fill(c, r, THIS + 0x3a0, 0x20);
                let len = seed % 6;
                let mut next = 0;
                for i in (0..len).rev() {
                    let node = NODES + 0x100 * i;
                    fill(c, r, node, 0x10);
                    put32(c, node + N_NEXT, next);
                    let a = pick(r, &[0, 0, 0, 1, 0x80]);
                    let b = pick(r, &[0, 0, 0, 1]);
                    c.bus.write8(node + N_KEEP_A, a as u8);
                    c.bus.write8(node + N_KEEP_B, b as u8);
                    next = node;
                }
                put32(c, THIS + R_LIVE_LIST, next);
                let cursor = if len == 0 || r.next_u32() % 4 == 0 {
                    0
                } else {
                    NODES + 0x100 * (r.next_u32() % len)
                };
                put32(c, THIS + R_CURSOR, cursor);
                if seed % 2 == 0 {
                    let nodes: Vec<u32> = (0..len).map(|i| NODES + 0x100 * i).collect();
                    hold_replay(c, THIS, &nodes);
                }
                args(c, &[THIS]);
            },
        );
    }

    /// With and without `reset`; the tail equal to the found snapshot or not; null frame;
    /// caches empty or set; the tick below, at and above the end (also negative), the replay
    /// looping or not.
    #[test]
    fn replay_step_frame_boundary() {
        run(a_step_frame, 0x0027_03f0, 600, &|c, r, seed| {
            arm(c);
            world_with(c, r, 1);
            fill(c, r, THIS, 0x1a0);
            for snap in [SNAP_A, SNAP_B] {
                fill(c, r, snap, 0x20);
                let next = pick(r, &[SNAP_A, SNAP_B, SNAP_B, 0]);
                put32(c, snap + N_NEXT_FRAME, next);
                let tick = pick(r, &[0, 1, 77, 0xffff_ffff]);
                put32(c, snap + N_TICK, tick);
            }
            let found = pick(r, &[SNAP_A, SNAP_B]);
            put32(c, ANS_SNAP, found);
            let frame = pick(r, &[SNAP_A, SNAP_B, 0]);
            put32(c, THIS + R_PLAYBACK_FRAME, frame);
            let tail = pick(r, &[SNAP_A, SNAP_B, 0, found]);
            put32(c, THIS + R_TAIL, tail);
            for i in 0..2 {
                let cache = pick(r, &[0, THIS + 0x700]);
                put32(c, THIS + R_CACHES + 4 * i, cache);
            }
            let ticks = [0, 1, 5, 9, 0xffff_fffe, 0x7fff_ffff];
            let tick = pick(r, &ticks);
            let end = pick(r, &ticks);
            put32(c, THIS + R_PLAYBACK_TICK, tick);
            put32(c, THIS + R_RECORD_TICK, end);
            let looping = pick(r, &[0, 1, 7]);
            put32(c, THIS + R_AUTO_REPLAY, looping);
            let reset = [0, 1, 2][seed as usize % 3];
            if seed % 2 == 0 {
                hold_replay(c, THIS, &[SNAP_A, SNAP_B]);
            }
            // Half the seeds: the view manager is typed (its block stale).
            if (seed / 2) % 2 == 1 {
                hold_live::<ssx3_game_base::view_man::GameViewMan>(c, VIEWS);
            }
            args(c, &[THIS, reset]);
        });
    }

    /// One of the five busy words set (or none), the rider unknown (negative index) or known,
    /// every kind (0, 1, others) and every player 0..3, whose rider is live.
    #[test]
    fn replay_on_rider_event_boundary() {
        run(a_on_rider_event, 0x0027_09d8, 600, &|c, r, seed| {
            arm(c);
            world_with(c, r, 1);
            fill(c, r, THIS, 0x1a0);
            let words = [
                R_AUTO_REPLAY,
                R_INSTANT_REPLAY,
                R_REPLAY_ERROR,
                R_END_REPLAY,
                R_STATE,
            ];
            for w in words {
                put32(c, THIS + w, 0);
            }
            let which = r.next_u32() % 10;
            if let Some(&w) = words.get(which as usize) {
                let word = r.next_u32() | 1;
                put32(c, THIS + w, word);
            }
            let index = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            put32(c, ANS_RIDER, index);
            let player = seed % 4;
            let kind = pick(r, &[0, 0, 1, 1, 2, 0xffff_ffff]);
            if seed % 2 == 0 {
                hold_replay(c, THIS, &[]);
            }
            hold_live::<Rider>(c, OBJS + 0x800 * player);
            args(c, &[THIS, player, kind]);
        });
    }

    /// The mode equal to the world's rider count (0 to 3, or negative) or not; 0 to 3 saved
    /// snapshots (or a negative count); the cache slots set or empty; a zero and a non-zero
    /// header flag.
    #[test]
    fn replay_load_saved_boundary() {
        store_v0!(t, a_load_saved);
        run(t, 0x0027_1758, 600, &|c, r, seed| {
            arm(c);
            fill(c, r, THIS, 0x1a0);
            fill(c, r, SAVE, 0x20);
            let mode = pick(r, &[0, 1, 2, 2, 3, 0xffff_ffff]);
            let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, SAVE + S_MODE, mode);
            put32(c, SAVE + S_COUNT, count);
            let flag = pick(r, &[0, 1, 0x8000_0000]);
            put32(c, SAVE + S_FLAG, flag);
            let riders = if r.next_u32() % 4 == 0 {
                mode.wrapping_add(1)
            } else {
                mode
            };
            world_with(c, r, riders);
            for i in 0..3 {
                let cache = pick(r, &[0, THIS + 0x700]);
                put32(c, THIS + R_CACHES + 4 * i, cache);
            }
            // The game never has more than two caches: slot 2 is a highlight word.
            if seed % 2 == 0 && mode <= 2 {
                hold_replay(c, THIS, &[]);
            }
            args(c, &[THIS, SAVE]);
        });
    }

    #[test]
    fn in_seq_curve_track_stop_boundary() {
        run(a_curve_track_stop, 0x0027_2680, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            maybe_stale::<ScriptChannelSpline>(c, r, THIS);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn in_seq_curve_track_get_value_ptr_boundary() {
        store_v0!(t, a_curve_track_get_value_ptr);
        run(t, 0x0027_52f0, SEEDS, &|c, r, _| {
            let word = r.next_u32() & !3;
            let this = pick(r, &[THIS, 0xffff_fff0, 0, word]);
            args(c, &[this]);
        });
    }

    #[test]
    fn in_seq_curve_track_v05_boundary() {
        store_v0!(t, a_curve_track_v05);
        run(t, 0x0027_52f8, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            maybe_stale::<ScriptChannelSpline>(c, r, THIS);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn in_seq_curve_track_get_next_event_time_boundary() {
        store_v0!(t, a_curve_track_get_next_event_time);
        run(t, 0x0027_5300, 8, &|c, r, _| {
            let a = r.next_u32();
            args(c, &[a]);
        });
    }

    #[test]
    fn in_seq_curve_track_get_type_boundary() {
        store_v0!(t, a_curve_track_get_type);
        run(t, 0x0027_5308, 8, &|c, r, _| {
            let a = r.next_u32();
            args(c, &[a]);
        });
    }

    #[test]
    fn in_seq_curve_track_get_channel_boundary() {
        store_v0!(t, a_curve_track_get_channel);
        run(t, 0x0027_5310, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            maybe_stale::<ScriptChannelSpline>(c, r, THIS);
            args(c, &[THIS]);
        });
    }

    /// The started word zero, positive, negative and the maximum.
    #[test]
    fn in_seq_curve_track_is_started_boundary() {
        store_v0!(t, a_curve_track_is_started);
        run(t, 0x0027_5318, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x20);
            let word = pick(r, &[0, 1, 0x8000_0000, 0xffff_ffff, 0x7fff_ffff]);
            put32(c, THIS + CT_STARTED, word);
            maybe_stale::<ScriptChannelSpline>(c, r, THIS);
            args(c, &[THIS]);
        });
    }
}
