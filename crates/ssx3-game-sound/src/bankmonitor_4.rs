//! `bankmonitor_4` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-4`): the song
//! and music volume/PATH wrappers, the PATH tick wrappers, the platform track queries and
//! queueing, the bank-monitor free-instance search, the PATH branch and master-track picks,
//! the speech event player and the PATH track-control setter.
//!
//! The music player's (`cMusicSys`) and the bank monitor's (`cBankMonitor`) own fields are typed
//! (`ssx3_game_base::audio::SsxAudio`). The other game objects (music players, PATH maps/tracks/network, bank monitor, speech system and
//! player, platform track slots and bank slots) stay in guest RAM at their game addresses and
//! layouts, through the named offsets below. Calls to every register-level callee stay calls by
//! address so the call logs match the generated bodies; the same-unit call in
//! `MusicPlayer_SetVolumePercent` stays a call by address of `SongInstance_SetVolumePercent`.
//! `PATH_SelectBranch` and `PATH_SelectMasterTrack` are leaf bodies and work in typed locals.
//!
//! `SpeechInstance_PlayEvent` lends its callee the path of the speech file, and passes it the gain as
//! a ninth argument, both on the stack.
//!
//! Floats: `StreamArray_GetTimeRemaining`'s `f0` is converted with `FpuF32::to_i32` (`cvt.w.s`),
//! as the old body does; nothing else computes floats.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves (but for the
//! lent path and ninth argument) and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::{mult, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::guest_call::{call_method, call_words, put_text};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::audio::{BANK_MONITOR, MUSIC_SYS, read_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::pathfinder::{
    read_player, read_request, read_track, with_player, with_request, with_track,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;
use ssx3_game_sys::printf::Arg;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PATH_UPDATE: u32 = 0x003d_5128;
const SPEECH_BANK_HAS_ID: u32 = 0x002a_fa58;
const SPEECH_APPLY_EVENT_CONTEXT: u32 = 0x002b_1520;
const SPEECH_GET_LANGUAGE: u32 = 0x002b_03b8;
const STREAM_TIME_REMAINING: u32 = 0x002a_ae78;
const STREAM_REQUESTS: u32 = 0x002a_ae08;
const STREAM_PLAYING: u32 = 0x002a_b028;
const STREAM_SET_VOLUME_SCALE_PTR: u32 = 0x002a_b0d0;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;

// --- Guest data and offsets. -------------------------------------------------------------------

const SONG_INSTANCE_PLAYING: u32 = 0x54;

#[cfg(test)]
const MP_ACTIVE: u32 = 0x418;
#[cfg(test)]
const MP_SONG: u32 = 0x408;

const PATH_PLAT_TRACKS: u32 = 0x004d_3e98;
#[cfg(test)]
const PLAT_TRACK_DIRTY: u32 = 0x65;
#[cfg(test)]
const PLAT_TRACK_STATE: u32 = 0x58;

#[cfg(test)]
const PATH_TRACK_FLAGS: u32 = 0x20;
#[cfg(test)]
const PATH_TRACK_SLOT: u32 = 0x54;

#[cfg(test)]
const BANK_MONITOR_INSTANCES: u32 = 0x8ec;
const BANK_MONITOR_INSTANCE_SIZE: u32 = 0xc0;
const BANK_MONITOR_INSTANCE_COUNT: i32 = 64;

/// Platform player slot (`tPathPlayer`) fields and the bank-slot record table.
const PLAT_QUEUE_TRACKS: u32 = 0x004d_3e98;
const PLAT_QUEUE_BANK_SLOTS: u32 = 0x004d_3ef8;
const BANK_SLOT_SIZE: u32 = 0x28;
const BANK_SLOT_HANDLE: u32 = 0x4;
const BANK_SLOT_LAST_PLAY: u32 = 0x24;
#[cfg(test)]
const PL_HANDLE: u32 = 0x0;
#[cfg(test)]
const PL_PRELOAD_DATA: u32 = 0x28;
#[cfg(test)]
const PL_PRELOAD_LIMIT: u32 = 0x2c;
const PL_VOLUME: u32 = 0x30;
#[cfg(test)]
const PL_IS_BANK_PLAYER: u32 = 0x64;
#[cfg(test)]
const PL_DIRTY: u32 = 0x65;
#[cfg(test)]
const PL_REQUEST_COUNT: u32 = 0x66;
#[cfg(test)]
const PL_REQUESTS: u32 = 0x6c;
const REQ_SIZE: u32 = 0xc;

/// PATH network and node/tracker layout.
const PATH_NETWORK_GLOBAL: u32 = 0x0044_f420;
const NET_NODE_BASE: u32 = 0x34;
const NET_NODE_INDEX: u32 = 0x38;
const NET_TRACKERS: u32 = 0x58;
const NODE_WORD1: u32 = 0x4;
const NODE_BRANCHES: u32 = 0x10;
#[cfg(test)]
const TRACKER_LANE: u32 = 0x20;
#[cfg(test)]
const TRACKER_NODE: u32 = 0x2c;

/// PATH player state and map/track layout.
const PATH_STATE: u32 = 0x0044_f420;
const PATH_ENABLED: u32 = 0x0044_f42c;
const PATH_CURRENT_MAP: u32 = 0x0044_f420;
const PATH_CURRENT_ID: u32 = 0x0044_f430;
const PATH_MAPS: u32 = 0x0051_7610;
const PATH_MAP_SIZE: u32 = 0x928;
const MAP_FLAGS: u32 = 0x30;
const MAP_LOADED: u32 = 0x34;
const MAP_TRACKS: u32 = 0x58;
#[cfg(test)]
const TRACK_CONTROL: u32 = 0x1;
#[cfg(test)]
const TRACK_PREV: u32 = 0x2;
#[cfg(test)]
const TRACK_DISABLED: u32 = 0x3;
#[cfg(test)]
const TRACK_LENGTH: u32 = 0x24;
#[cfg(test)]
const TRACK_HEADER: u32 = 0x30;
#[cfg(test)]
const TRACK_FLAGS: u32 = 0x36;

/// Speech system/instance/event layout.
const SPEECH_SYSTEM_GP: u32 = 0x6c4;
const SPEECH_PLAYER_VTABLE: u32 = 0x1bc;
const PLAYER_PLAY_POSITIONAL: u32 = 0x8;
const PLAYER_GET_VOLUME_ID: u32 = 0x10;
const PLAYER_UPDATE_VOLUME: u32 = 0x18;
const SPEECH_MONITOR: u32 = 0x1d8;
const SPEECH_STREAM: u32 = 0x4;
const SPEECH_BANK_COUNT: u32 = 0xf0;
const SPEECH_BANKS: u32 = 0xf4;
const SPEECH_HOLD: u32 = 0x8c8;
const SPEECH_P0: u32 = 0x8cc;
const SPEECH_P1: u32 = 0x8d0;
const SPEECH_P2: u32 = 0x8f4;
const SPEECH_P3: u32 = 0x8f8;
const SPEECH_GAIN: u32 = 0x8fc;
const SPEECH_LANG_PREFIXES: u32 = 0x158;
const SPEECH_LANG_SIZE: u32 = 0x14;
const SPEECH_EVENT_FILE_OFFSET: u32 = 0x4;
const SPEECH_EVENT_KEY: u32 = 0xc;
const SPEECH_NAME_OFFSET: u32 = 0x4;
const SPEECH_SHORT_NAME: u32 = 0x40;
const STR_PATH_FORMAT: u32 = 0x0048_32f8;
const STR_DATA_DIR: u32 = 0x004a_3590;
const TIMER_PLAYING: u32 = 0x004a_37d8;
const TIMER_IDLE: u32 = 0x004a_37e0;
const IDLE_DELAY_MS: i32 = 200;
/// Where a speech's path is in the lent memory, after the ninth argument of the call that gets
/// it, and the size of that memory (the old frame's 0x100-byte buffer).
const PATH_ON_STACK: u32 = 0x10;
const PLAY_EVENT_LENT: u32 = PATH_ON_STACK + 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn speech_system(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_add(SPEECH_SYSTEM_GP))
}

/// The music player's (`cMusicSys`, `this`) playing flag and current song instance.
fn music_player(c: &mut Cpu, this: u32) -> (bool, u32) {
    read_audio_base(c, this, MUSIC_SYS, |a| {
        (a.music_song_playing != 0, a.music_song_instance)
    })
}

// --- Simple wrappers. --------------------------------------------------------------------------

/// `void SongInstance_SetVolumePercent(SongInstance* self, s8 percent)` (0x2b23e8): when the
/// song is playing (`+0x54` non-zero), set the music tracks' volume through
/// `PATH_SetVolumePercent(0x11000002, percent)`.
pub fn song_instance_set_volume_percent(c: &mut Cpu, this: u32, percent: i8) -> R<()> {
    if rd32(c, this.wrapping_add(SONG_INSTANCE_PLAYING)) != 0 {
        crate::bankmonitor_5::call_path_set_volume_percent(c, 0x1100_0002, percent as i32 as u32)?;
    }
    Ok(())
}

/// `void MusicPlayer_PathCmdA(MusicPlayer* self, int value)` (0x2b3c28): when the player is active
/// and has a song instance, forward PATH command A to it with `value`, the track control value
/// that picks the music's branches.
pub fn music_player_path_cmd_a(c: &mut Cpu, this: u32, value: u32) -> R<()> {
    let (active, song) = music_player(c, this);
    if active && song != 0 {
        crate::bankmonitor_2::call_song_instance_path_cmd_a(c, value)?;
    }
    Ok(())
}

/// `void MusicPlayer_SetVolumePercent(MusicPlayer* self, s8 percent)` (0x2b3d10): when the
/// player is active and has a song instance, sets the song's PATH volume percentage.
pub fn music_player_set_volume_percent(c: &mut Cpu, this: u32, percent: i8) -> R<()> {
    let (active, song) = music_player(c, this);
    if active && song != 0 {
        call_song_instance_set_volume_percent(c, song, percent as i32 as u32)?;
    }
    Ok(())
}

/// `void PATH_UpdateTick42(void)` (0x3d54e8): the path tick, `PATH_Update(0x42)`.
pub fn path_update_tick42(c: &mut Cpu) -> R<()> {
    gcall(c, PATH_UPDATE, [0x42])?;
    Ok(())
}

/// `void PATH_UpdateTick20(void)` (0x3d54c8): the path tick, `PATH_Update(0x20)`.
pub fn path_update_tick20(c: &mut Cpu) -> R<()> {
    gcall(c, PATH_UPDATE, [0x20])?;
    Ok(())
}

// --- Platform track queries and queueing. ------------------------------------------------------

/// `int PATH_PlatGetTrackState(int idx)` (0x2aebd0): the state word of platform track `idx`,
/// refreshing the status first (`PATH_PlatRefreshStatus(0)`) when the track is marked dirty;
/// -8 for an empty slot.
pub fn path_plat_get_track_state(c: &mut Cpu, index: u32) -> R<i32> {
    let slot = PATH_PLAT_TRACKS.wrapping_add(index.wrapping_shl(2));
    let mut track = rd32(c, slot);
    if track == 0 {
        return Ok(-8);
    }
    if read_player(c, track, |p| p.dirty) != 0 {
        crate::bankmonitor::call_path_plat_refresh_status(c, 0)?;
        track = rd32(c, slot);
    } else {
        // The old body re-reads the slot pointer in both arms before loading its state.
        track = rd32(c, slot);
    }
    Ok(read_player(c, track, |p| p.busy) as i32)
}

fn queued_slots(flags: u32) -> u32 {
    (flags >> 14) & 0x1f
}

/// `int PATH_TrackGetQueuedCount(PathTrack* t)` (0x3d4950): sum the non-negative values of the
/// track's queued entries (`PATH_PlatGetQueuedEntryValue(t->slot, i)` for each of the
/// `(t->flags >> 14) & 31` entries; negative ones are errors and skipped).
pub fn path_track_get_queued_count(c: &mut Cpu, track: u32) -> R<i32> {
    let mut sum: u32 = 0;
    let mut index: u32 = 0;
    let mut count = queued_slots(read_track(c, track, |t| t.flags));
    while index < count {
        let slot = read_track(c, track, |t| t.handle);
        let value =
            crate::bankmonitor_3::call_path_plat_get_queued_entry_value(c, slot, index)? as i32;
        count = queued_slots(read_track(c, track, |t| t.flags));
        let next = index.wrapping_add(1);
        if value >= 0 {
            sum = sum.wrapping_add(value as u32);
        }
        index = next;
        if index >= count {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x003d_4980);
        }
    }
    Ok(sum as i32)
}

/// `int BankMonitor_FindFreeInstance(BankMonitor* this, int n)` (0x2acf60): the index of the
/// n-th free sound-bank instance (polling each with `BankMonitorInstance_PollFree`), or -1.
pub fn bank_monitor_find_free_instance(c: &mut Cpu, this: u32, n: u32) -> R<i32> {
    let mut left = n as i32;
    let mut index: u32 = 0;
    let mut offset: u32 = 0;
    loop {
        let base = read_audio_base(c, this, BANK_MONITOR, |a| a.bank_monitor_instance);
        let free = crate::bank_instance::call_poll_free(c, base.wrapping_add(offset))?;
        if free != 0 {
            left = left.wrapping_sub(1);
            if left == 0 {
                return Ok(index as i32);
            }
        }
        index = index.wrapping_add(1);
        offset = offset.wrapping_add(BANK_MONITOR_INSTANCE_SIZE);
        if (index as i32) >= BANK_MONITOR_INSTANCE_COUNT {
            return Ok(-1);
        }
        if event_due(c) {
            deliver_event_here(c, 0x002a_cf88);
        }
    }
}

/// `int PATH_PlatQueue(int track, int hold, char* name, u32 key, int length, s8 volume,
/// int patchOffset, int purgeFirst)` (0x2ae7a8): queue a track on its player slot.
pub fn path_plat_queue(
    c: &mut Cpu,
    track: u32,
    hold: u32,
    file_name: u32,
    key: u32,
    request_length: u32,
    volume: i8,
    patch_offset: i64,
    purge_first: u32,
) -> R<i32> {
    let slot = rd32(c, PLAT_QUEUE_TRACKS.wrapping_add(track.wrapping_shl(2)));
    if volume >= 0 {
        c.sb(slot.wrapping_add(PL_VOLUME), volume as u8 as u64);
        crate::bankmonitor_3::call_path_plat_set_volume(c, track, volume as i32 as u32)?;
    }
    if read_player(c, slot, |p| p.is_bank) != 0 {
        let mut patch_offset = patch_offset;
        if patch_offset <= -1 {
            patch_offset = 0;
        }
        let bank_key = key.wrapping_shr(16);
        let bank_index =
            crate::bankmonitor::call_path_plat_find_bank_slot(c, track, bank_key)? as i32;
        let mut bank_handle: i32 = -1;
        if bank_index >= 0 {
            let bank_slot = PLAT_QUEUE_BANK_SLOTS
                .wrapping_add((bank_index as u32).wrapping_mul(BANK_SLOT_SIZE));
            bank_handle = rd32(c, bank_slot.wrapping_add(BANK_SLOT_HANDLE)) as i32;
        }
        if bank_handle < 0 {
            return Ok(-1);
        }
        let m_patch = (key & 0xffff)
            .wrapping_add(patch_offset as u32)
            .wrapping_sub(1);
        with_player(c, slot, |p| p.patch = m_patch);
        ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
        let play_handle = ssx3_game_sys::snd::call_play(
            c,
            bank_handle as u32,
            m_patch,
            slot.wrapping_add(PL_VOLUME),
        )?;
        ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
        let now = crate::path_platform::call_path_plat_get_time_ms(c)?;
        let bank_slot =
            PLAT_QUEUE_BANK_SLOTS.wrapping_add((bank_index as u32).wrapping_mul(BANK_SLOT_SIZE));
        wr32(c, bank_slot.wrapping_add(BANK_SLOT_LAST_PLAY), now);
        let reqs = with_player(c, slot, |p| {
            p.handle = bank_handle as u32;
            p.requests
        });
        with_request(c, reqs, |r| r.handle = play_handle);
        let reqs2 = read_player(c, slot, |p| p.requests);
        with_request(c, reqs2, |r| r.length = request_length);
        with_player(c, slot, |p| p.dirty = 1);
        return Ok(play_handle as i32);
    }
    // Stream mode.
    let file_offset = sx(key.wrapping_shl(7));
    if purge_first != 0 {
        let stream_handle = read_player(c, slot, |p| p.handle);
        ssx3_game_sys::sndstrm::call_adapt_stop(c, stream_handle)?;
        let count = read_player(c, slot, |p| p.request_count) as i32;
        let mut left = count.wrapping_sub(1);
        if left > 0 {
            let mut offset = mult(c, left as u32, REQ_SIZE);
            while left > 0 {
                let subs = read_player(c, slot, |p| p.requests);
                left = left.wrapping_sub(1);
                let at = offset.wrapping_add(subs);
                with_request(c, at.wrapping_sub(REQ_SIZE), |r| {
                    r.handle = u32::MAX;
                    r.length = u32::MAX;
                });
                offset = offset.wrapping_sub(REQ_SIZE);
                if left <= 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002ae8f8);
                }
            }
        }
    }
    let (preload, preload_limit) = read_player(c, slot, |p| (p.preload_data, p.preload_size));
    let handle = if preload != 0 && file_offset < sx(preload_limit) {
        let stream_handle = read_player(c, slot, |p| p.handle);
        ssx3_game_sys::sndstrm::call_adapt_queue_file_offset(
            c,
            stream_handle,
            hold,
            preload,
            file_offset as u32,
        )?
    } else {
        let stream_handle = read_player(c, slot, |p| p.handle);
        ssx3_game_sys::snd_lookup::call_queue(
            c,
            stream_handle,
            hold,
            file_name,
            file_offset as u32,
        )?
    };
    if (handle as i32) >= 0 {
        let count = read_player(c, slot, |p| p.request_count) as i32;
        let mut left = count.wrapping_sub(1);
        if left > 0 {
            let mut offset = mult(c, left as u32, REQ_SIZE);
            while left > 0 {
                let subs = read_player(c, slot, |p| p.requests);
                left = left.wrapping_sub(1);
                let at = offset.wrapping_add(subs);
                let (length, handle, pos) = read_request(c, at.wrapping_sub(REQ_SIZE), |r| {
                    (r.length, r.handle, r.position)
                });
                with_request(c, at, |r| {
                    r.length = length;
                    r.handle = handle;
                    r.position = pos;
                });
                offset = offset.wrapping_sub(REQ_SIZE);
                if left <= 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002ae980);
                }
            }
        }
        let reqs = read_player(c, slot, |p| p.requests);
        with_request(c, reqs, |r| r.handle = handle);
        let reqs2 = read_player(c, slot, |p| p.requests);
        with_request(c, reqs2, |r| r.length = request_length);
    }
    with_player(c, slot, |p| p.dirty = 1);
    Ok(handle as i32)
}

// --- PATH branch/track selection (leaves). -----------------------------------------------------

fn sext4(v: u32) -> i64 {
    let x = ((v & 0xf) as i32) << 28;
    (x >> 28) as i64
}

/// `int PATH_SelectBranch(int node, int lane)` (0x3d37a0): pick the branch of path node `node`
/// whose signed byte range `[lo, hi]` contains `lane`, else the branch whose range is closest
/// (-1 for a node without branches). If the node's tracker is queued on this node, its own lane
/// (low nibble sign-extended) replaces `lane`, and with a positive node count it is consumed
/// (decremented; at -1 the tracker is released by setting its node to -1).
pub fn path_select_branch(c: &mut Cpu, node: i64, lane_arg: i64) -> i32 {
    let net = rd32(c, PATH_NETWORK_GLOBAL);
    let node_index = rd32(c, net.wrapping_add(NET_NODE_INDEX));
    let node_base = rd32(c, net.wrapping_add(NET_NODE_BASE));
    let idx_at = node_index.wrapping_add((node as u32).wrapping_shl(1));
    let record_offset = (c.lh(idx_at) as i16 as i32).wrapping_mul(4) as u32;
    let record = node_base.wrapping_add(record_offset);
    let header = c.lw(record);
    let header32 = header as u32;
    let tracker_table = net.wrapping_add((header32 >> 14) & 0x7c);
    let tracker = rd32(c, tracker_table.wrapping_add(NET_TRACKERS));
    let tracker_node =
        ssx3_game_base::pathfinder::read_track(c, tracker, |t| t.fixed) as i16 as i64;
    let branches = record.wrapping_add(NODE_BRANCHES);
    let mut best: i64 = -1;
    let mut lane = lane_arg;
    if tracker_node == node {
        let lane_word = ssx3_game_base::pathfinder::read_track(c, tracker, |t| t.flags);
        let lane4 = sext4(lane_word) as i32;
        let node_count = (header32 as i32) >> 28;
        lane = (lane4 & 0x7f) as i64;
        if node_count > 0 {
            let new_lane = lane4.wrapping_sub(1);
            let new_word = (lane_word & 0xffff_fff0) | (new_lane as u32 & 0xf);
            ssx3_game_base::pathfinder::with_track(c, tracker, |t| t.flags = new_word);
            let low4 = sext4((new_lane & 0xf) as u32) as i32;
            if low4 == -1 {
                ssx3_game_base::pathfinder::with_track(c, tracker, |t| t.fixed = 0xffff);
            }
        }
    }
    let word1 = rd32(c, record.wrapping_add(NODE_WORD1));
    let branch_count = (word1 >> 12) & 0x1f;
    let mut index: u32 = 0;
    loop {
        if index >= branch_count {
            break;
        }
        let entry = branches.wrapping_add(index.wrapping_shl(2));
        let lo = c.lb(entry) as i64;
        if lane >= lo {
            let hi = c.lb(entry.wrapping_add(1)) as i64;
            if hi >= lane {
                best = c.lh(entry.wrapping_add(2)) as i64;
                break;
            }
        }
        index = index.wrapping_add(1);
        if event_due(c) {
            deliver_event_here(c, 0x003d_3838);
        }
    }
    if best < 0 {
        let base = branches;
        if branch_count > 0 {
            let mut remaining = branch_count as i32;
            let mut best_dist: i32 = 0x7f;
            let lane32 = lane as u32;
            let mut cursor = base;
            let mut best_entry = base;
            loop {
                let lo = c.lb(cursor) as i32;
                let hi = c.lb(cursor.wrapping_add(1)) as i32;
                let mut d_lo = sx((lo as u32).wrapping_sub(lane32)) as i64;
                let mut d_hi = sx((hi as u32).wrapping_sub(lane32)) as i64;
                if !(-1i64 < d_lo) {
                    d_lo = sx(0u32.wrapping_sub(d_lo as u32) as u32) as i64;
                }
                if !(-1i64 < d_hi) {
                    d_hi = sx(0u32.wrapping_sub(d_hi as u32) as u32) as i64;
                }
                if !(d_lo < d_hi) {
                    d_lo = d_hi;
                }
                let dist = d_lo;
                let closer = dist < best_dist as i64;
                remaining = remaining.wrapping_sub(1);
                if closer {
                    best_dist = dist as i32;
                    best_entry = cursor;
                }
                cursor = cursor.wrapping_add(4);
                if remaining == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003d_38a0);
                }
            }
            best = c.lhu(best_entry.wrapping_add(2)) as i64;
        } else {
            best = -1;
        }
    }
    best as i32
}

/// `void PATH_SelectMasterTrack(void)` (0x3d4b00): picks the longest of the 24 PATH tracks
/// that is present, enabled (`+3 == 0`), has a header and a non-negative `+0x36`: index,
/// length (unsigned 64-bit compare of the sign-extended words, strictly longer wins) and kind
/// (`header[0] >> 21 & 0x3f`) into the state's master selection (reset to -1/0/0 first).
pub fn path_select_master_track(c: &mut Cpu) {
    let state = rd32(c, PATH_STATE);
    wr32(c, state, u32::MAX);
    wr32(c, state.wrapping_add(4), 0);
    wr32(c, state.wrapping_add(8), 0);
    let mut i: u32 = 0;
    let mut track = rd32(c, state.wrapping_add(MAP_TRACKS));
    loop {
        if track != 0 {
            let (disabled, node, header, len) =
                read_track(c, track, |t| (t.paused, t.node, t.header, t.lead));
            if disabled == 0 {
                let valid = node >= 0 && header != 0;
                if valid {
                    let cur = rd32(c, state.wrapping_add(4));
                    if sx(cur) < sx(len) {
                        wr32(c, state.wrapping_add(4), len);
                        wr32(c, state, i);
                        let word = rd32(c, header);
                        wr32(c, state.wrapping_add(8), (word >> 21) & 0x3f);
                    }
                }
            }
        }
        i = i.wrapping_add(1);
        if i >= 24 {
            break;
        }
        track = rd32(
            c,
            state
                .wrapping_add(MAP_TRACKS)
                .wrapping_add(i.wrapping_mul(4)),
        );
        if event_due(c) {
            deliver_event_here(c, 0x003d_4b30);
        }
    }
}

// --- Speech event playback. --------------------------------------------------------------------

/// Calls the method at `slot` of the player, the speech system, which is the first of `args`.
fn call_player<const N: usize>(c: &mut Cpu, slot: u32, args: [u64; N]) -> R<u64> {
    let methods = rd32(c, (args[0] as u32).wrapping_add(SPEECH_PLAYER_VTABLE));
    call_method(c, methods.wrapping_add(slot), args)
}

/// The speech system's streams (the `cStreamSys` its `_vb$10cStreamSys` names, `audio +
/// 0x5560`), as a whole (sign-extended) register.
fn speech_streams(c: &mut Cpu) -> u64 {
    let system = speech_system(c);
    sx(vbase(c, system))
}

/// Starts the speech from the file `path`; returns its handle. `lent` is the lent memory at the
/// callee's `sp`, where its ninth argument goes.
fn start_speech(
    c: &mut Cpu,
    this: u32,
    event: u32,
    lent: u32,
    path: u64,
    hold: Option<u64>,
) -> R<u64> {
    let at = |offset: u32| this.wrapping_add(offset);
    let gain = c.lw(at(SPEECH_GAIN));
    c.sw(lent, gain);
    c.f[12] = rd32(c, at(SPEECH_P2));
    let stream = c.lw(at(SPEECH_STREAM));
    let offset = c.lw(event.wrapping_add(SPEECH_EVENT_FILE_OFFSET));
    let p0 = c.lw(at(SPEECH_P0));
    let hold = hold.unwrap_or_else(|| c.lw(at(SPEECH_HOLD)));
    let (p1, p3) = (c.lw(at(SPEECH_P1)), c.lw(at(SPEECH_P3)));
    let player = sx(speech_system(c));
    let args = [player, stream, path, offset, p0, hold, p1, p3];
    call_player(c, PLAYER_PLAY_POSITIONAL, args)
}

/// The index of the bank that has the speech of `event`, or a negative number: the one the event
/// names, or else the last of the instance's banks that has it.
fn speech_bank(c: &mut Cpu, this: u32, event: u32) -> R<i32> {
    let banks = this.wrapping_add(SPEECH_BANKS);
    let id = c.lw(event);
    let bank = c.lw(banks.wrapping_add((id as u32).wrapping_shl(2)));
    if call_words(c, SPEECH_BANK_HAS_ID, &[bank, id])? != 0 {
        return Ok(rd32(c, event) as i32);
    }
    let count = |c: &mut Cpu| rd32(c, this.wrapping_add(SPEECH_BANK_COUNT)) as i32;
    let mut found = -1;
    let mut index = 0;
    while index < count(c) {
        let bank = c.lw(banks.wrapping_add((index as u32).wrapping_shl(2)));
        let id = c.lw(event);
        if call_words(c, SPEECH_BANK_HAS_ID, &[bank, id])? != 0 {
            found = index;
        }
        index += 1;
        // The loop head delivers a due event before each further pass, as the file's other
        // loops do.
        if index < count(c) && event_due(c) {
            deliver_event_here(c, 0x002b_0538);
        }
    }
    Ok(found)
}

/// `int SpeechInstance_PlayEvent(SpeechInstance* self, SpeechEvent* ev)` (0x2b04d8): says the
/// speech of `event` from the bank that has it. If the instance's stream still speaks, a timer
/// tells the monitor when the new speech takes over; else its volume is set first. Returns the
/// speech's handle, or -1.
pub fn speech_instance_play_event(c: &mut Cpu, inst: u64, event: u32) -> R<u64> {
    const NOTHING: u64 = u64::MAX;
    let this = inst as u32;
    let bank = speech_bank(c, this, event)?;
    if bank < 0 {
        return Ok(NOTHING);
    }
    let system = sx(speech_system(c));
    let channel = c.lw(this);
    let key = c.lhu(event.wrapping_add(SPEECH_EVENT_KEY));
    if call_words(c, SPEECH_APPLY_EVENT_CONTEXT, &[system, channel, key])? == 0 {
        return Ok(NOTHING);
    }

    let slot = this
        .wrapping_add(SPEECH_BANKS)
        .wrapping_add((bank as u32).wrapping_shl(2));
    let name = |c: &mut Cpu| rd32(c, slot).wrapping_add(SPEECH_NAME_OFFSET);
    let bank_name = sx(name(c));
    let language = call_words(c, SPEECH_GET_LANGUAGE, &[bank_name])? as u32;
    let prefix = speech_system(c)
        .wrapping_add(SPEECH_LANG_PREFIXES)
        .wrapping_add(language.wrapping_mul(SPEECH_LANG_SIZE));
    // The ninth argument of the player's `PlayPositional` at `lent + 0`, then the speech's path,
    // which it reads.
    lend(c, PLAY_EVENT_LENT, |c, lent| {
        let path = sx(lent.wrapping_add(PATH_ON_STACK));
        let parts = [STR_DATA_DIR, prefix, name(c)];
        put_text(c, path as u32, STR_PATH_FORMAT, &parts.map(Arg::GuestStr));

        let bank = rd32(c, slot);
        let short_name = c.lw(bank.wrapping_add(SPEECH_SHORT_NAME));
        let channel = c.lw(this);
        let player = sx(speech_system(c));
        let volume = call_player(c, PLAYER_GET_VOLUME_ID, [player, channel, short_name])?;
        let stream = c.lw(this.wrapping_add(SPEECH_STREAM));
        let streams = speech_streams(c);
        call_words(c, STREAM_TIME_REMAINING, &[streams, stream])?;
        let remaining = FpuF32(c.f[0]).to_i32();
        let stream = c.lw(this.wrapping_add(SPEECH_STREAM));
        let streams = speech_streams(c);
        if call_words(c, STREAM_REQUESTS, &[streams, stream])? == 0 {
            let channel = c.lw(this);
            let p1 = c.lw(this.wrapping_add(SPEECH_P1));
            let player = sx(speech_system(c));
            let scale = call_player(c, PLAYER_UPDATE_VOLUME, [player, channel, volume, p1])?;
            if scale != 0 {
                let stream = c.lw(this.wrapping_add(SPEECH_STREAM));
                let streams = speech_streams(c);
                call_words(c, STREAM_SET_VOLUME_SCALE_PTR, &[streams, stream, scale])?;
            }
            return start_speech(c, this, event, lent, path, None);
        }

        let stream = c.lw(this.wrapping_add(SPEECH_STREAM));
        let streams = speech_streams(c);
        let playing = call_words(c, STREAM_PLAYING, &[streams, stream])? != 0;
        let handle = start_speech(c, this, event, lent, path, Some(u64::MAX))?;
        if handle as i64 >= 0 {
            let (delay, callback) = if playing {
                (remaining, TIMER_PLAYING)
            } else {
                (IDLE_DELAY_MS, TIMER_IDLE)
            };
            let callback = Addr(callback).read_u64_unaligned(c);
            // The stream system's `_vb$12cBankManager`, then its bank monitor.
            let streams = speech_streams(c) as u32;
            let monitor = sx(vbase(c, streams).wrapping_add(SPEECH_MONITOR));
            let delay = sx(delay as u32);
            let args = [monitor, delay, callback, inst, handle, volume, 0, 0];
            call_words(c, BANK_MONITOR_ADD_TIMER, &args)?;
        }
        Ok(handle)
    })
}

/// `int PATH_SetTrackControlValue(u32 mask, u32 value)` (0x3d0d70): set the control byte of
/// every track of every loaded path map whose id flags match `mask` in both its top and second
/// nibbles (the old value moves to the previous-value byte). Fails with -18 unless the player
/// is on, no map is selected and `PATH_SelectMap(-1)` succeeds; values of 0x80 and above
/// change nothing. Clears the selection and returns 0.
pub fn path_set_track_control_value(c: &mut Cpu, mask: u32, value: u32) -> R<i32> {
    if c.lbu(PATH_ENABLED) == 0 {
        return Ok(-18);
    }
    if rd32(c, PATH_CURRENT_ID) != 0 {
        return Ok(-18);
    }
    if crate::path_events::call_select_map(c, u32::MAX)? == 0 {
        return Ok(-18);
    }
    if value < 0x80 {
        set_track_values(c, mask, value)?;
    }
    wr32(c, PATH_CURRENT_MAP, 0);
    wr32(c, PATH_CURRENT_ID, 0);
    Ok(0)
}

fn set_track_values(c: &mut Cpu, mask: u32, value: u32) -> R<()> {
    let mut map_index: u32 = 0;
    loop {
        let base = PATH_MAPS.wrapping_add(map_index.wrapping_mul(PATH_MAP_SIZE));
        let loaded = rd32(c, base.wrapping_add(MAP_LOADED));
        let next_map = map_index.wrapping_add(1);
        if loaded != 0 {
            let flags = rd32(c, base.wrapping_add(MAP_FLAGS));
            if ((flags & 0xf000_0000) & mask) != 0
                && ((flags & 0x0f00_0000) & mask) != 0
                && crate::path_events::call_select_map(c, map_index & 0xff)? != 0
            {
                set_map_tracks(c, value)?;
            }
        }
        map_index = next_map;
        if (sx(map_index) as i64) >= 4 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x003d_0e00);
        }
    }
    Ok(())
}

fn set_map_tracks(c: &mut Cpu, value: u32) -> R<()> {
    let mut index: u32 = 0;
    let mut map = rd32(c, PATH_CURRENT_MAP);
    loop {
        let slot = map
            .wrapping_add(index.wrapping_shl(2))
            .wrapping_add(MAP_TRACKS);
        let track = rd32(c, slot);
        let next = index.wrapping_add(1);
        if track != 0 {
            with_track(c, track, |t| {
                let old = t.control;
                t.control = value as u8;
                t.prev = old;
            });
        }
        index = next;
        let more = (sx(index) as i64) < 24;
        map = rd32(c, PATH_CURRENT_MAP);
        if !more {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, 0x003d_0e50);
        }
    }
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_value(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_song_instance_set_volume_percent(c: &mut Cpu) {
    adapt(c, e_song_instance_set_volume_percent)
}

fn e_song_instance_set_volume_percent(c: &mut Cpu, a: &Args) -> Done {
    song_instance_set_volume_percent(c, a.w(0), a.w(1) as u8 as i8)?;
    Ok(Out::VOID)
}

fn a_music_player_path_cmd_a(c: &mut Cpu) {
    adapt(c, e_music_player_path_cmd_a)
}

fn e_music_player_path_cmd_a(c: &mut Cpu, a: &Args) -> Done {
    music_player_path_cmd_a(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_music_player_set_volume_percent(c: &mut Cpu) {
    adapt(c, e_music_player_set_volume_percent)
}

fn e_music_player_set_volume_percent(c: &mut Cpu, a: &Args) -> Done {
    music_player_set_volume_percent(c, a.w(0), a.w(1) as u8 as i8)?;
    Ok(Out::VOID)
}

fn a_path_update_tick42(c: &mut Cpu) {
    adapt(c, e_path_update_tick42)
}

fn e_path_update_tick42(c: &mut Cpu, _: &Args) -> Done {
    path_update_tick42(c)?;
    Ok(Out::VOID)
}

fn a_path_plat_get_track_state(c: &mut Cpu) {
    adapt(c, e_path_plat_get_track_state)
}

fn e_path_plat_get_track_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_plat_get_track_state(c, a.w(0))? as u32))
}

fn a_path_track_get_queued_count(c: &mut Cpu) {
    adapt(c, e_path_track_get_queued_count)
}

fn e_path_track_get_queued_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_track_get_queued_count(c, a.w(0))? as u32))
}

fn a_bank_monitor_find_free_instance(c: &mut Cpu) {
    adapt(c, e_bank_monitor_find_free_instance)
}

fn e_bank_monitor_find_free_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        bank_monitor_find_free_instance(c, a.w(0), a.w(1))? as u32,
    ))
}

fn a_path_plat_queue(c: &mut Cpu) {
    adapt(c, e_path_plat_queue)
}

fn e_path_plat_queue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_plat_queue(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5) as u8 as i8,
        a.d(6) as i64,
        a.w(7),
    )? as u32))
}

fn a_path_select_branch(c: &mut Cpu) {
    adapt(c, e_path_select_branch)
}

fn e_path_select_branch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        path_select_branch(c, a.d(0) as i64, a.d(1) as i64) as u32,
    ))
}

fn a_path_update_tick20(c: &mut Cpu) {
    adapt(c, e_path_update_tick20)
}

fn e_path_update_tick20(c: &mut Cpu, _: &Args) -> Done {
    path_update_tick20(c)?;
    Ok(Out::VOID)
}

fn a_speech_instance_play_event(c: &mut Cpu) {
    adapt(c, e_speech_instance_play_event)
}

fn e_speech_instance_play_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(speech_instance_play_event(c, a.d(0), a.w(1))?))
}

fn a_path_set_track_control_value(c: &mut Cpu) {
    adapt(c, e_path_set_track_control_value)
}

fn e_path_set_track_control_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        path_set_track_control_value(c, a.w(0), a.w(1))? as u32
    ))
}

fn a_path_select_master_track(c: &mut Cpu) {
    adapt(c, e_path_select_master_track)
}

fn e_path_select_master_track(c: &mut Cpu, _: &Args) -> Done {
    path_select_master_track(c);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// MusicPlayer_PathCmdA called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_path_cmd_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b3c28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_path_cmd_a)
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
        let r = music_player_path_cmd_a(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_SetVolumePercent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_set_volume_percent(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b3d10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_set_volume_percent)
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
        let r = music_player_set_volume_percent(c, x0, x1 as u8 as i8);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_FindFreeInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_find_free_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002acf60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_find_free_instance)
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
        let r = bank_monitor_find_free_instance(c, x0, x1);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechInstance_PlayEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_instance_play_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b04d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_instance_play_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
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
        if let Ok(v) = speech_instance_play_event(c, ssx3_ee_rt::cpu::sx(x0), x1) {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_SetTrackControlValue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_set_track_control_value(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d0d70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_set_track_control_value)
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
        let r = path_set_track_control_value(c, x0, x1);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_SetVolumePercent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_song_instance_set_volume_percent(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b23e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_song_instance_set_volume_percent)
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
        let r = song_instance_set_volume_percent(c, x0, x1 as u8 as i8);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_SelectMasterTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_select_master_track(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d4b00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_select_master_track)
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
        path_select_master_track(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_23e8,
        a_song_instance_set_volume_percent,
        "SongInstance_SetVolumePercent",
    ),
    (
        0x002b_3c28,
        a_music_player_path_cmd_a,
        "MusicPlayer_PathCmdA",
    ),
    (
        0x002b_04d8,
        a_speech_instance_play_event,
        "SpeechInstance_PlayEvent",
    ),
    (
        0x002b_3d10,
        a_music_player_set_volume_percent,
        "MusicPlayer_SetVolumePercent",
    ),
    (0x003d_54e8, a_path_update_tick42, "PATH_UpdateTick42"),
    (
        0x002a_ebd0,
        a_path_plat_get_track_state,
        "PATH_PlatGetTrackState",
    ),
    (
        0x003d_4950,
        a_path_track_get_queued_count,
        "PATH_TrackGetQueuedCount",
    ),
    (
        0x002a_cf60,
        a_bank_monitor_find_free_instance,
        "BankMonitor_FindFreeInstance",
    ),
    (0x002a_e7a8, a_path_plat_queue, "PATH_PlatQueue"),
    (0x003d_37a0, a_path_select_branch, "PATH_SelectBranch"),
    (0x003d_54c8, a_path_update_tick20, "PATH_UpdateTick20"),
    (
        0x003d_0d70,
        a_path_set_track_control_value,
        "PATH_SetTrackControlValue",
    ),
    (
        0x003d_4b00,
        a_path_select_master_track,
        "PATH_SelectMasterTrack",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/assignments.json`).
    const GATE: u32 = DATA + 0x21c0;
    const MAGIC: u32 = 0x5e20_000d;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;

    // Script/counter/answer words: FIX + 0x100 .. 0x500.
    const SCRIPT_COUNTER: u32 = FIX + 0x100;
    const SCRIPT: u32 = FIX + 0x110;
    const POLL_COUNTER: u32 = FIX + 0x140;
    const POLL_SCRIPT: u32 = FIX + 0x150;
    const FLAGS_AFTER: u32 = FIX + 0x1e0;
    const J_REFRESH_SLOT: u32 = FIX + 0x1e4;
    const J_REFRESH_PTR: u32 = FIX + 0x1e8;

    const F_ANS_BANK_IDX: u32 = FIX + 0x204;
    const F_ANS_PLAY: u32 = FIX + 0x208;
    const F_ANS_TIME: u32 = FIX + 0x20c;
    const F_ANS_QUEUE_MEM: u32 = FIX + 0x210;
    const F_ANS_QUEUE_FILE: u32 = FIX + 0x214;
    const F_ANS_SELECT_FIRST: u32 = FIX + 0x240;
    const F_ANS_SELECT_INDEX: u32 = FIX + 0x244;
    const F_ANS_SELECT_INDEX_ANS: u32 = FIX + 0x248;
    const F_ANS_SELECTED_MAP: u32 = FIX + 0x24c;

    const J_TRACK_CONTROL: u32 = FIX + 0x350;

    // Objects.
    const SONG: u32 = FIX + 0x1000;
    const MUSIC: u32 = FIX + 0x1100;
    const TRACK_OBJ: u32 = FIX + 0x1200;
    const REFRESH_TRACK: u32 = FIX + 0x1300;
    const REFRESH_TRACK2: u32 = FIX + 0x1340;
    const BANK_MON: u32 = FIX + 0x2000;
    const PLAT_SLOT: u32 = FIX + 0x3000;
    const PLAT_REQS: u32 = FIX + 0x3100;
    const BM_INST_BASE: u32 = FIX + 0x1_0000;
    const SELECTED_MAP: u32 = FIX + 0x8000;
    const SELECTED_TRACKS: u32 = FIX + 0x9000;
    const NET: u32 = FIX + 0xb000;
    const NODE_INDEX: u32 = FIX + 0xb100;
    const NODE_RECORDS: u32 = FIX + 0xc000;
    const NODE_BASE_PTR: u32 = FIX + 0xc200;
    const TRACKERS: u32 = FIX + 0xd000;
    const MASTER_STATE: u32 = FIX + 0xe000;
    const MASTER_TRACKS: u32 = FIX + 0xe100;

    // Virtual-method stand-ins (real functions with override slots).

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn fill_random(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            c.bus.write32(at.wrapping_add(i), r.next_u32());
        }
    }

    fn fill_zero(c: &mut Cpu, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            c.bus.write32(at.wrapping_add(i), 0);
        }
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        const R: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, r) in R.iter().enumerate() {
            c.g[*r][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn ret_sx(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! fake_fn {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $expr:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                let v: u32 = { $expr };
                ret_sx($c, v);
            }
        };
    }

    fake_fn!(fake_002b23e8, s08, f_002b23e8__generated, |c| 0);
    fake_fn!(fake_002b2120, s08, f_002b2120__generated, |c| {
        put32(c, J_TRACK_CONTROL, arg(c, 1));
        0
    });
    fake_fn!(fake_003d5508, s14, f_003d5508__generated, |c| 0);
    fake_fn!(fake_003d5128, s14, f_003d5128__generated, |c| 0);
    fake_fn!(fake_002af6c0, s08, f_002af6c0__generated, |c| 0);
    fake_fn!(fake_002ae230, s08, f_002ae230__generated, |c| c
        .bus
        .read32(F_ANS_BANK_IDX));
    fake_fn!(fake_003b58a0, s13, f_003b58a0__generated, |c| 0);
    fake_fn!(fake_003b58d8, s13, f_003b58d8__generated, |c| 0);
    fake_fn!(fake_003b6820, s13, f_003b6820__generated, |c| c
        .bus
        .read32(F_ANS_PLAY));
    fake_fn!(fake_002af370, s08, f_002af370__generated, |c| c
        .bus
        .read32(F_ANS_TIME));
    fake_fn!(fake_003b78f8, s13, f_003b78f8__generated, |c| 0);
    fake_fn!(fake_003b7e10, s13, f_003b7e10__generated, |c| c
        .bus
        .read32(F_ANS_QUEUE_MEM));
    fake_fn!(fake_003b78d8, s13, f_003b78d8__generated, |c| c
        .bus
        .read32(F_ANS_QUEUE_FILE));

    fn fake_002aefa8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let slot = c.bus.read32(J_REFRESH_SLOT);
        if slot != 0 {
            let ptr = c.bus.read32(J_REFRESH_PTR);
            c.bus.write32(slot, ptr);
        }
        ret_sx(c, 0);
    }

    fn fake_002aeaa8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(SCRIPT_COUNTER);
        c.bus.write32(SCRIPT_COUNTER, n.wrapping_add(1));
        let v = c.bus.read32(SCRIPT.wrapping_add(4 * (n % 8)));
        let next = c.bus.read32(FLAGS_AFTER);
        if next != 0 {
            c.bus.write32(FLAGS_AFTER, 0);
            c.bus
                .write32(TRACK_OBJ.wrapping_add(PATH_TRACK_FLAGS), next);
        }
        ret_sx(c, v);
    }

    fn fake_002abb80(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(POLL_COUNTER);
        c.bus.write32(POLL_COUNTER, n.wrapping_add(1));
        let v = c.bus.read32(POLL_SCRIPT.wrapping_add(4 * (n % 16)));
        ret_sx(c, v);
    }

    fn fake_003d5450(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let idx = c.g[A0][0] as u32;
        let v = if idx == 0xffff_ffff {
            c.bus.read32(F_ANS_SELECT_FIRST)
        } else {
            let selected = c.bus.read32(F_ANS_SELECT_INDEX);
            if (idx & 0xff) == selected {
                let ans = c.bus.read32(F_ANS_SELECT_INDEX_ANS);
                if ans != 0 {
                    let map = c.bus.read32(F_ANS_SELECTED_MAP);
                    c.bus.write32(PATH_CURRENT_MAP, map);
                }
                ans
            } else {
                0
            }
        };
        ret_sx(c, v);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002b_23e8, fake_002b23e8);
            hook(0x002b_2120, fake_002b2120);
            hook(0x003d_5508, fake_003d5508);
            hook(0x003d_5128, fake_003d5128);
            hook(0x002a_efa8, fake_002aefa8);
            hook(0x002a_eaa8, fake_002aeaa8);
            hook(0x002a_bb80, fake_002abb80);
            hook(0x002a_f6c0, fake_002af6c0);
            hook(0x002a_e230, fake_002ae230);
            hook(0x003b_58a0, fake_003b58a0);
            hook(0x003b_6820, fake_003b6820);
            hook(0x003b_58d8, fake_003b58d8);
            hook(0x002a_f370, fake_002af370);
            hook(0x003b_78f8, fake_003b78f8);
            hook(0x003b_7e10, fake_003b7e10);
            hook(0x003b_78d8, fake_003b78d8);
            hook(0x003d_5450, fake_003d5450);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- SongInstance_SetVolumePercent. --------------------------------------------------------
    // Branches: playing flag zero / non-zero; percent low byte positive, zero and negative.

    #[test]
    fn song_instance_set_volume_percent_boundary() {
        run(
            a_song_instance_set_volume_percent,
            0x002b_23e8,
            48,
            &|c, r, seed| {
                fill_random(c, r, SONG, 0x80);
                put32(
                    c,
                    SONG + SONG_INSTANCE_PLAYING,
                    if seed % 3 == 0 { 0 } else { r.next_u32() | 1 },
                );
                let p = match seed % 5 {
                    0 => 0x00,
                    1 => 0x7f,
                    2 => 0x80,
                    3 => 0xff,
                    _ => r.next_u32(),
                };
                args(c, &[SONG, p]);
            },
        );
    }

    // --- MusicPlayer_PathCmdA. -----------------------------------------------------------------
    // Branches: inactive; active without a song; active with a song instance.

    #[test]
    fn music_player_path_cmd_a_boundary() {
        run(a_music_player_path_cmd_a, 0x002b_3c28, 36, &|c, r, seed| {
            fill_random(c, r, MUSIC, 0x500);
            let mode = seed % 3;
            put32(c, MUSIC + MP_ACTIVE, if mode == 0 { 0 } else { 1 });
            put32(c, MUSIC + MP_SONG, if mode == 2 { FIX + 0x1000 } else { 0 });
            let value = if seed % 2 == 0 { 127 } else { 1 + seed };
            args(c, &[MUSIC, value]);
        });
    }

    // --- MusicPlayer_SetVolumePercent. ---------------------------------------------------------
    // Branches: inactive; active without song; active with song (positive/negative/low-byte
    // sign-extension values).

    #[test]
    fn music_player_set_volume_percent_boundary() {
        run(
            a_music_player_set_volume_percent,
            0x002b_3d10,
            48,
            &|c, r, seed| {
                fill_random(c, r, MUSIC, 0x500);
                let mode = seed % 3;
                put32(c, MUSIC + MP_ACTIVE, if mode == 0 { 0 } else { 1 });
                put32(c, MUSIC + MP_SONG, if mode == 2 { FIX + 0x1000 } else { 0 });
                let p = match seed % 4 {
                    0 => 0x80,
                    1 => 0xff,
                    2 => 0x7f,
                    _ => r.next_u32(),
                };
                args(c, &[MUSIC, p]);
            },
        );
    }

    // --- PATH_UpdateTick42 / PATH_UpdateTick20. ------------------------------------------------

    #[test]
    fn path_update_tick42_boundary() {
        run(a_path_update_tick42, 0x003d_54e8, 16, &|c, r, _seed| {
            fill_random(c, r, FIX + 0x2000, 0x40);
        });
    }

    #[test]
    fn path_update_tick20_boundary() {
        run(a_path_update_tick20, 0x003d_54c8, 16, &|c, r, _seed| {
            fill_random(c, r, FIX + 0x2000, 0x40);
        });
    }

    // --- PATH_PlatGetTrackState. ---------------------------------------------------------------
    // Branches: null table slot; clean track; dirty track (refresh replacing the slot pointer
    // or leaving it).

    #[test]
    fn path_plat_get_track_state_boundary() {
        v0_pair!(new_plat_state, a_path_plat_get_track_state);
        run(new_plat_state, 0x002a_ebd0, 48, &|c, r, seed| {
            let idx = (seed % 4) as u32;
            let slot = PATH_PLAT_TRACKS.wrapping_add(idx * 4);
            let mode = (seed / 4) % 3;
            match mode {
                0 => {
                    put32(c, slot, 0);
                }
                1 => {
                    fill_random(c, r, TRACK_OBJ, 0x80);
                    put8(c, TRACK_OBJ + PLAT_TRACK_DIRTY, 0);
                    put32(c, TRACK_OBJ + PLAT_TRACK_STATE, r.next_u32());
                    put32(c, slot, TRACK_OBJ);
                }
                _ => {
                    fill_random(c, r, REFRESH_TRACK, 0x80);
                    fill_random(c, r, REFRESH_TRACK2, 0x80);
                    put8(c, REFRESH_TRACK2 + PLAT_TRACK_DIRTY, 1);
                    put32(c, REFRESH_TRACK + PLAT_TRACK_STATE, r.next_u32());
                    put32(c, REFRESH_TRACK2 + PLAT_TRACK_STATE, r.next_u32());
                    put32(c, slot, REFRESH_TRACK2);
                    put32(c, J_REFRESH_SLOT, slot);
                    let replacement = if seed % 2 == 0 {
                        REFRESH_TRACK
                    } else {
                        REFRESH_TRACK2
                    };
                    put32(c, J_REFRESH_PTR, replacement);
                }
            }
            args(c, &[idx]);
        });
    }

    // --- PATH_TrackGetQueuedCount. -------------------------------------------------------------
    // Branches: count 0; count > 0 with negative (skipped) and positive values; count re-read
    // each iteration and changed by the callee (shrunk / grown).

    #[test]
    fn path_track_get_queued_count_boundary() {
        v0_pair!(new_queued_count, a_path_track_get_queued_count);
        run(new_queued_count, 0x003d_4950, 64, &|c, r, seed| {
            fill_random(c, r, TRACK_OBJ, 0x80);
            let count = [0u32, 1, 2, 4, 7, 3][(seed % 6) as usize];
            let flags = (count << 14) | (r.next_u32() & !(0x1f << 14));
            put32(c, TRACK_OBJ + PATH_TRACK_FLAGS, flags);
            put32(c, TRACK_OBJ + PATH_TRACK_SLOT, r.next_u32());
            for i in 0..8u32 {
                let v = match (seed + i) % 4 {
                    0 => (-(1 + i as i32)) as u32,
                    1 => ((i as i32) + 5) as u32,
                    2 => 0x7ff0_0000 + i,
                    _ => r.next_u32(),
                };
                put32(c, SCRIPT + 4 * i, v);
            }
            put32(c, SCRIPT_COUNTER, 0);
            if seed % 3 == 0 {
                let next_count = if seed % 2 == 0 {
                    1u32
                } else {
                    (count + 2).min(7)
                };
                put32(
                    c,
                    FLAGS_AFTER,
                    (next_count << 14) | (r.next_u32() & !(0x1f << 14)),
                );
            }
            args(c, &[TRACK_OBJ]);
        });
    }

    // --- BankMonitor_FindFreeInstance. ---------------------------------------------------------
    // Branches: poll result 0/1 patterns; n = 0, positive reachable/not reachable, negative.

    #[test]
    fn bank_monitor_find_free_instance_boundary() {
        v0_pair!(new_find_free, a_bank_monitor_find_free_instance);
        run(new_find_free, 0x002a_cf60, 96, &|c, r, seed| {
            fill_random(c, r, BANK_MON, 0x900);
            put32(c, BANK_MON + BANK_MONITOR_INSTANCES, BM_INST_BASE);
            let mode = seed % 5;
            for i in 0..16u32 {
                let v = match mode {
                    0 => 0,
                    1 => {
                        if i % 2 == 0 {
                            1
                        } else {
                            0
                        }
                    }
                    2 => {
                        if i % 3 == 1 {
                            1
                        } else {
                            0
                        }
                    }
                    3 => {
                        if (i as u32 + seed) % 4 == 0 {
                            1
                        } else {
                            0
                        }
                    }
                    _ => (r.next_u32() & 1) as u32,
                };
                put32(c, POLL_SCRIPT + 4 * i, v);
            }
            put32(c, POLL_COUNTER, 0);
            let n = [0u32, 1, 2, 3, 5, 0xffff_ffff][(seed % 6) as usize];
            args(c, &[BANK_MON, n]);
        });
    }

    // --- PATH_PlatQueue. -----------------------------------------------------------------------
    // Branches: volume >= 0 / < 0; bank player (bank lookup fail / handle fail / valid, patch
    // offset clamped or not); stream player purge on/off with count clear loop; preload absent,
    // preloaded offset inside/outside; queue handle negative/positive; request shift loop;
    // dirty byte always set.

    #[test]
    fn path_plat_queue_boundary() {
        v0_pair!(new_plat_queue, a_path_plat_queue);
        run(new_plat_queue, 0x002a_e7a8, 132, &|c, r, seed| {
            let track = (seed % 3) as u32;
            let table_slot = PATH_PLAT_TRACKS.wrapping_add(track * 4);
            put32(c, table_slot, PLAT_SLOT);
            fill_random(c, r, PLAT_SLOT, 0x78);
            fill_random(c, r, PLAT_REQS, 12 * 8);
            put32(c, PLAT_SLOT + PL_HANDLE, r.next_u32());
            put32(c, PLAT_SLOT + PL_REQUESTS, PLAT_REQS);
            put32(c, PLAT_SLOT + PL_VOLUME, r.next_u32());
            put8(c, PLAT_SLOT + PL_DIRTY, (r.next_u32() & 0x7f) as u8);

            let case = (seed / 3) % 12;
            let is_bank = case <= 3;
            put8(
                c,
                PLAT_SLOT + PL_IS_BANK_PLAYER,
                if is_bank { 1 } else { 0 },
            );

            let mut vol_byte = (r.next_u32() & 0xff) as u8;
            if seed % 2 == 0 {
                vol_byte = (vol_byte & 0x7f) as u8;
            }
            let vol_word = (r.next_u32() & !0xff) | vol_byte as u32;
            let mut key = r.next_u32();
            let patch_offset = (match seed % 5 {
                0 => -1i32,
                1 => -5,
                2 => 0,
                3 => 1,
                _ => 9,
            }) as u32;
            let mut purge = 0u32;
            let mut handle_ans = r.next_u32() | 1;

            match case {
                0 => {
                    put32(c, F_ANS_BANK_IDX, 0xffff_ffff);
                    put32(c, F_ANS_PLAY, handle_ans);
                    put32(c, F_ANS_TIME, r.next_u32());
                }
                1 => {
                    let bi = (r.next_u32() % 4) as u32;
                    put32(c, F_ANS_BANK_IDX, bi);
                    let bs = PLAT_QUEUE_BANK_SLOTS.wrapping_add(bi * BANK_SLOT_SIZE);
                    put32(c, bs + BANK_SLOT_HANDLE, 0xffff_ffff);
                    put32(c, F_ANS_PLAY, handle_ans);
                    put32(c, F_ANS_TIME, r.next_u32());
                }
                2 | 3 => {
                    let bi = (r.next_u32() % 4) as u32;
                    put32(c, F_ANS_BANK_IDX, bi);
                    let bs = PLAT_QUEUE_BANK_SLOTS.wrapping_add(bi * BANK_SLOT_SIZE);
                    put32(c, bs + BANK_SLOT_HANDLE, r.next_u32() & 0x7fff_ffff);
                    put32(c, bs + BANK_SLOT_LAST_PLAY, r.next_u32());
                    put32(c, F_ANS_PLAY, handle_ans);
                    put32(c, F_ANS_TIME, r.next_u32());
                }
                4 => {
                    put8(c, PLAT_SLOT + PL_REQUEST_COUNT, 0);
                    put32(c, PLAT_SLOT + PL_PRELOAD_DATA, 0);
                    handle_ans &= 0x7fff_ffff;
                }
                5 => {
                    purge = 1;
                    put8(c, PLAT_SLOT + PL_REQUEST_COUNT, 1);
                    put32(c, PLAT_SLOT + PL_PRELOAD_DATA, 0);
                    handle_ans &= 0x7fff_ffff;
                }
                6 => {
                    purge = 1;
                    put8(c, PLAT_SLOT + PL_REQUEST_COUNT, 4);
                    put32(c, PLAT_SLOT + PL_PRELOAD_DATA, FIX + 0x3500);
                    put32(c, PLAT_SLOT + PL_PRELOAD_LIMIT, 0x1000);
                    key = r.next_u32() % 16;
                    handle_ans &= 0x7fff_ffff;
                }
                7 => {
                    put8(c, PLAT_SLOT + PL_REQUEST_COUNT, 3);
                    put32(c, PLAT_SLOT + PL_PRELOAD_DATA, FIX + 0x3500);
                    put32(c, PLAT_SLOT + PL_PRELOAD_LIMIT, 0);
                    handle_ans &= 0x7fff_ffff;
                }
                8 => {
                    purge = 1;
                    put8(c, PLAT_SLOT + PL_REQUEST_COUNT, 2);
                    put32(c, PLAT_SLOT + PL_PRELOAD_DATA, 0);
                    handle_ans = 0xffff_ffff;
                }
                9 => {
                    put8(c, PLAT_SLOT + PL_REQUEST_COUNT, 0x80);
                    put32(c, PLAT_SLOT + PL_PRELOAD_DATA, 0);
                    handle_ans &= 0x7fff_ffff;
                }
                10 => {
                    purge = 1;
                    put8(c, PLAT_SLOT + PL_REQUEST_COUNT, 0);
                    put32(c, PLAT_SLOT + PL_PRELOAD_DATA, FIX + 0x3500);
                    put32(c, PLAT_SLOT + PL_PRELOAD_LIMIT, 0x7fff_ffff);
                    key = r.next_u32() % 16;
                    handle_ans &= 0x7fff_ffff;
                }
                _ => {
                    purge = (r.next_u32() & 1) as u32;
                    let cnt = match r.next_u32() % 5 {
                        0 => 0u8,
                        1 => 1,
                        2 => 2,
                        3 => 4,
                        _ => 0x80,
                    };
                    put8(c, PLAT_SLOT + PL_REQUEST_COUNT, cnt);
                    put32(
                        c,
                        PLAT_SLOT + PL_PRELOAD_DATA,
                        if r.next_u32() & 1 == 0 {
                            0
                        } else {
                            FIX + 0x3500
                        },
                    );
                    put32(c, PLAT_SLOT + PL_PRELOAD_LIMIT, r.next_u32());
                    if r.next_u32() & 3 == 0 {
                        handle_ans = 0xffff_ffff;
                    }
                }
            }
            put32(c, F_ANS_QUEUE_MEM, handle_ans);
            put32(c, F_ANS_QUEUE_FILE, handle_ans);
            put32(c, F_ANS_PLAY, handle_ans);
            let file_name = FIX + 0x3400;
            fill_zero(c, FIX + 0x3500, 0x100);
            args(
                c,
                &[
                    track,
                    r.next_u32(),
                    file_name,
                    key,
                    r.next_u32(),
                    vol_word,
                    patch_offset,
                    purge,
                ],
            );
        });
    }

    // --- PATH_SelectBranch. --------------------------------------------------------------------
    // Branches: node without branches; branch containing lane; nearest branch scan with
    // distances/closer/non-closer and lhu target; negative branch target falling into nearest;
    // tracker matched with positive count (consume + release at -1) and non-positive count;
    // tracker not matched; negative node index offset.

    fn write_branch(c: &mut Cpu, base: u32, i: u32, lo: i8, hi: i8, target: i16) {
        let e = base + 0x10 + 4 * i;
        put8(c, e, lo as u8);
        put8(c, e + 1, hi as u8);
        put16(c, e + 2, target as u16);
    }

    #[test]
    fn path_select_branch_boundary() {
        v0_pair!(new_select_branch, a_path_select_branch);
        run(new_select_branch, 0x003d_37a0, 144, &|c, r, seed| {
            put32(c, PATH_NETWORK_GLOBAL, NET);
            put32(c, NET + NET_NODE_BASE, NODE_BASE_PTR);
            put32(c, NET + NET_NODE_INDEX, NODE_INDEX);
            fill_random(c, r, TRACKERS, 8 * 0x40);
            for ti in 0..8u32 {
                put32(c, NET + NET_TRACKERS + 4 * ti, TRACKERS + ti * 0x40);
            }
            let negative_node = seed % 13 == 0;
            for i in 0..8u32 {
                if i == 0 && negative_node {
                    put16(c, NODE_INDEX + 2 * i, (-0x60i16) as u16);
                } else {
                    put16(c, NODE_INDEX + 2 * i, (i * 0x30) as u16);
                }
            }
            let node = if negative_node { 0 } else { (seed % 4) as u32 };
            let record = if negative_node {
                NODE_RECORDS + 0x80
            } else {
                NODE_BASE_PTR + node * 0xc0
            };
            fill_random(c, r, record, 0xc0);
            let case = (seed / 4) % 9;
            let lane_in = match seed % 7 {
                0 => 0i32,
                1 => 5,
                2 => 100,
                3 => -200,
                4 => 0x1000,
                5 => -5,
                _ => (r.next_u32() % 256) as i32 - 128,
            };

            let tracker_index = (r.next_u32() % 6) as u32;
            let tracker = TRACKERS + tracker_index * 0x40;
            let tracker_matched = matches!(case, 5 | 6 | 7);
            put16(
                c,
                tracker + TRACKER_NODE,
                if tracker_matched {
                    node as i16 as u16
                } else {
                    (node as i16).wrapping_add(1) as u16
                },
            );
            let lane_low = match case {
                5 => 0, // release when decremented
                6 => 5,
                _ => (r.next_u32() & 0xf) as u32,
            };
            put32(c, tracker + TRACKER_LANE, (r.next_u32() & !0xf) | lane_low);

            let header = ((match case {
                5 => 3u32,
                6 => 0u32,
                7 => 0x8,
                _ => r.next_u32() & 0xf,
            }) << 28)
                | (tracker_index << 14)
                | (r.next_u32() & 0x3fff);
            put32(c, record, header);

            let branch_count = match case {
                0 => 0u32,
                1 => 1,
                2 => 1,
                3 => 4,
                4 => 2,
                5 => 3,
                6 => 2,
                _ => r.next_u32() % 6,
            };
            put32(
                c,
                record + NODE_WORD1,
                (branch_count << 12) | (r.next_u32() & 0xfff),
            );
            let effective_lane = if tracker_matched {
                (sext4(lane_low) as i32 & 0x7f) as i8
            } else if lane_in >= -128 && lane_in <= 127 {
                lane_in as i8
            } else {
                50
            };
            match case {
                0 => {}
                1 => {
                    write_branch(
                        c,
                        record,
                        0,
                        effective_lane.wrapping_sub(5),
                        effective_lane.wrapping_add(5),
                        10,
                    );
                }
                2 => {
                    write_branch(
                        c,
                        record,
                        0,
                        effective_lane.wrapping_add(50),
                        effective_lane.wrapping_add(60),
                        20,
                    );
                }
                3 => {
                    write_branch(
                        c,
                        record,
                        0,
                        effective_lane.wrapping_add(40),
                        effective_lane.wrapping_add(50),
                        100,
                    );
                    write_branch(
                        c,
                        record,
                        1,
                        effective_lane.wrapping_sub(50),
                        effective_lane.wrapping_sub(40),
                        200,
                    );
                    write_branch(
                        c,
                        record,
                        2,
                        effective_lane.wrapping_add(80),
                        effective_lane.wrapping_add(90),
                        300,
                    );
                    write_branch(
                        c,
                        record,
                        3,
                        effective_lane.wrapping_sub(20),
                        effective_lane.wrapping_sub(15),
                        400,
                    );
                }
                4 => {
                    write_branch(
                        c,
                        record,
                        0,
                        effective_lane.wrapping_sub(2),
                        effective_lane.wrapping_add(2),
                        -5,
                    );
                    write_branch(
                        c,
                        record,
                        1,
                        effective_lane.wrapping_add(30),
                        effective_lane.wrapping_add(40),
                        20,
                    );
                }
                5 | 6 => {
                    write_branch(
                        c,
                        record,
                        0,
                        effective_lane.wrapping_sub(10),
                        effective_lane.wrapping_add(10),
                        0x123,
                    );
                    write_branch(
                        c,
                        record,
                        1,
                        effective_lane.wrapping_add(50),
                        effective_lane.wrapping_add(60),
                        0x456,
                    );
                    if branch_count > 2 {
                        write_branch(c, record, 2, -100, -90, 0x789);
                    }
                }
                _ => {
                    for i in 0..branch_count {
                        write_branch(
                            c,
                            record,
                            i,
                            (r.next_u32() % 256) as i8,
                            (r.next_u32() % 256) as i8,
                            r.next_u32() as i16,
                        );
                    }
                }
            }
            args(c, &[node, lane_in as u32]);
        });
    }

    // --- PATH_SetTrackControlValue. ------------------------------------------------------------
    // Branches: player disabled; selected map busy; SelectMap(-1) fail; value >= 0x80; map loop
    // loaded 0, top-nibble mismatch, second-nibble mismatch, SelectMap fail, SelectMap success
    // with 24 track slots (null and non-null, control/previous bytes written); final clear.

    #[test]
    fn path_set_track_control_value_boundary() {
        v0_pair!(new_set_track_control, a_path_set_track_control_value);
        run(new_set_track_control, 0x003d_0d70, 120, &|c, r, seed| {
            let mode = seed % 8;
            put8(c, PATH_ENABLED, if mode == 0 { 0 } else { 1 });
            put32(c, PATH_CURRENT_ID, if mode == 1 { 1 } else { 0 });
            put32(
                c,
                PATH_CURRENT_MAP,
                if mode == 2 { 0 } else { r.next_u32() },
            );
            if mode == 2 {
                // SelectMap(-1) fails.
                put32(c, F_ANS_SELECT_FIRST, 0);
            } else {
                put32(c, F_ANS_SELECT_FIRST, 1);
            }
            let mask = [0x1000_0000u32, 0x0100_0000, 0x1100_0000, 0x1200_0000][(seed % 4) as usize];
            let value = if mode == 3 {
                0x80 + (r.next_u32() & 0x7f)
            } else if mode == 4 {
                0x80
            } else {
                (r.next_u32() & 0x7f) as u32
            };
            for i in 0..4u32 {
                let base = PATH_MAPS.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
                let loaded = match i {
                    0 => 0,
                    1 => 1,
                    2 => 1,
                    3 => {
                        if mode % 2 == 1 {
                            0
                        } else {
                            1
                        }
                    }
                    _ => 0,
                };
                let flags = match i {
                    0 => r.next_u32(),
                    1 => mask & 0xf000_0000,
                    2 => mask,
                    3 => mask,
                    _ => 0,
                };
                put32(c, base + MAP_LOADED, loaded);
                put32(c, base + MAP_FLAGS, flags);
            }
            put32(c, F_ANS_SELECT_INDEX, 2);
            put32(c, F_ANS_SELECT_INDEX_ANS, if mode == 5 { 0 } else { 1 });
            put32(c, F_ANS_SELECTED_MAP, SELECTED_MAP);
            fill_zero(c, SELECTED_MAP, 0x100);
            for i in 0..24u32 {
                let track = if i % 3 == 0 {
                    0
                } else {
                    SELECTED_TRACKS + i * 0x40
                };
                put32(c, SELECTED_MAP + MAP_TRACKS + 4 * i, track);
                if track != 0 {
                    let obj = SELECTED_TRACKS + i * 0x40;
                    put32(c, obj, r.next_u32());
                    put8(c, obj + TRACK_CONTROL, (r.next_u32() & 0xff) as u8);
                    put8(c, obj + TRACK_PREV, (r.next_u32() & 0xff) as u8);
                }
            }
            args(c, &[mask, value]);
        });
    }

    // --- PATH_SelectMasterTrack. ---------------------------------------------------------------
    // Branches: track null; disabled non-zero; flags negative; header null; length not longer;
    // longer (index/length/kind writes); signed-extended unsigned compare quirk with 0xffffffff.

    fn setup_master_track(
        c: &mut Cpu,
        r: &mut Rng,
        i: u32,
        ptr: u32,
        disabled: u8,
        flags: i16,
        header: bool,
        len: u32,
    ) {
        put32(c, MASTER_STATE + MAP_TRACKS + 4 * i, ptr);
        if ptr == 0 {
            return;
        }
        let t = MASTER_TRACKS + i * 0x40;
        put8(c, t + TRACK_DISABLED, disabled);
        put16(c, t + TRACK_FLAGS, flags as u16);
        if header {
            let h = t + 0x38;
            put32(c, t + TRACK_HEADER, h);
            put32(c, h, r.next_u32());
        } else {
            put32(c, t + TRACK_HEADER, 0);
        }
        put32(c, t + TRACK_LENGTH, len);
    }

    #[test]
    fn path_select_master_track_boundary() {
        run(
            a_path_select_master_track,
            0x003d_4b00,
            64,
            &|c, r, seed| {
                put32(c, 0x0044_f420, MASTER_STATE);
                fill_random(c, r, MASTER_STATE, 0xb8);
                fill_random(c, r, MASTER_TRACKS, 24 * 0x40);
                for i in 0..24u32 {
                    put32(c, MASTER_STATE + MAP_TRACKS + 4 * i, 0);
                }
                setup_master_track(c, r, 0, MASTER_TRACKS, 0, 0, true, 10);
                setup_master_track(c, r, 1, MASTER_TRACKS + 0x40, 0, 0, true, 5);
                setup_master_track(c, r, 2, MASTER_TRACKS + 0x80, 1, 0, true, 1000);
                setup_master_track(c, r, 3, MASTER_TRACKS + 0xc0, 0, 0, true, 30 + (seed % 5));
                setup_master_track(c, r, 4, 0, 0, 0, false, 0);
                setup_master_track(
                    c,
                    r,
                    5,
                    MASTER_TRACKS + 0x140,
                    0,
                    0,
                    true,
                    if seed % 2 == 0 {
                        0xffff_ffff
                    } else {
                        0x7fff_ffff
                    },
                );
                setup_master_track(c, r, 6, MASTER_TRACKS + 0x180, 0, -1, true, 999);
                setup_master_track(c, r, 7, MASTER_TRACKS + 0x1c0, 0, 0, false, 999);
                for i in 8..24u32 {
                    let ptr = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        MASTER_TRACKS + i * 0x40
                    };
                    let disabled = (r.next_u32() & 1) as u8;
                    let flags = r.next_u32() as i16;
                    let header = r.next_u32() & 1 == 0;
                    let len = r.next_u32();
                    setup_master_track(c, r, i, ptr, disabled, flags, header, len);
                }
            },
        );
    }
}

#[cfg(test)]
mod value_tests {
    use super::*;
    use crate::audio_fakes;
    use crate::difftest::{GAME_GP, Rng, fill};
    use crate::driver_fakes::{
        self, OBJECT, OTHER, Row, Script, VIRTUAL_A, VIRTUAL_B, pick, pointer, rand64, record,
    };

    const PLAY: u32 = VIRTUAL_A;
    const VOLUME_ID: u32 = VIRTUAL_B;
    const UPDATE_VOLUME: u32 = VIRTUAL_B + 0x10;

    const SYSTEMS: [u32; 2] = [OTHER, OTHER + 0x200];
    const TABLES: [u32; 2] = [OTHER + 0x400, OTHER + 0x440];
    const STREAMS: u32 = OTHER + 0x480;
    const EVENT: u32 = OTHER + 0x500;
    const BANKS: u32 = OTHER + 0x600;

    fn play_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        audio_fakes::texts(c);
        // The speech's path format and folder (the synthetic image has hash bytes there, whose
        // conversions run the old frame's buffer over its saved `ra`), as `speechsys.cpp` has
        // them.
        crate::difftest::put_c_str(c, STR_PATH_FORMAT, "%s%s%s.dat");
        crate::difftest::put_c_str(c, STR_DATA_DIR, "data/");
        fill(c, r, OBJECT, 0x900 / 4);
        fill(c, r, OTHER, 0x800 / 4);
        c.bus.write32(GAME_GP + 0x6c4, SYSTEMS[0]);
        for (system, table) in SYSTEMS.into_iter().zip(TABLES) {
            c.bus.write32(system, STREAMS);
            c.bus.write32(system + 0x1bc, table);
            for language in 0..5 {
                audio_fakes::text(c, r, system + 0x158 + 0x14 * language, 0x13);
            }
            for (slot, target) in [(8, PLAY), (0x10, VOLUME_ID), (0x18, UPDATE_VOLUME)] {
                c.bus.write32(table + slot + 4, target);
            }
        }
        for (target, lanes) in [(PLAY, 8), (VOLUME_ID, 3), (UPDATE_VOLUME, 4)] {
            s.virtual_lanes(target, lanes);
        }
        for bank in 0..4 {
            let at = BANKS + 0x80 * bank;
            c.bus.write32(OBJECT + 0xf4 + 4 * bank, at);
            audio_fakes::text(c, r, at + 4, 0x3b);
        }
        let random = r.next_u32();
        let count = pick(r, &[0, 1, 2, 3, 4, u32::MAX]);
        c.bus.write32(OBJECT + 0xf0, count);
        c.bus.write32(EVENT, r.next_u32() % 4);

        let has = [(); 5].map(|()| pick(r, &[0, 0, 0, 1, 1 << 32]));
        s.answers(SPEECH_BANK_HAS_ID, &has);
        for target in [
            SPEECH_APPLY_EVENT_CONTEXT,
            STREAM_REQUESTS,
            STREAM_PLAYING,
            UPDATE_VOLUME,
        ] {
            let answer = pick(r, &[0, 1, 1, 1 << 32, 1 << 63]);
            s.always(target, answer);
        }
        let language = u64::from(r.next_u32() % 5);
        s.always(
            SPEECH_GET_LANGUAGE,
            pick(r, &[language, language | 1 << 32]),
        );
        let handle = rand64(r);
        s.always(PLAY, pick(r, &[0, 1, u64::MAX, 1 << 63, 1 << 31, handle]));
        let time = r.edge_f32();
        s.float(
            STREAM_TIME_REMAINING,
            pick(r, &[0x4020_0000, 0xc060_0000, 0x42f6_0000, 0, time]),
        );
        s.effect(PLAY, |c, _| {
            let (gain, path) = (c.g[SP][0] as u32, c.g[A2][0] as u32);
            record([c.bus.read32(gain), c.f[12]]);
            audio_fakes::record_text(c, path);
        });
        s.effect(BANK_MONITOR_ADD_TIMER, |c, _| {
            let playing = c.bus.read64(TIMER_PLAYING);
            driver_fakes::saw(u64::from(c.g[A2][0] == playing));
        });
        let (at, value) = pick(
            r,
            &[
                (GAME_GP + 0x6c4, SYSTEMS[1]),
                (OBJECT, random),
                (OBJECT + 4, random),
                (OBJECT + 0xf0, random % 5),
                (OBJECT + 0xf4, BANKS + 0x180),
                (OBJECT + 0xf8, BANKS + 0x180),
                (OBJECT + 0x8c8, random),
                (OBJECT + 0x8fc, random),
                (EVENT, random % 4),
                (EVENT, u32::MAX),
                (STREAMS, random),
            ],
        );
        s.store_at(r.next_u32() % 12, at, value);
        // The callee's store reaches the typed vbase word when one is live.
        s.on_store(|c, addr, value| crate::difftest::store32(c, addr, value));
        c.g[A0][0] = pointer(r, OBJECT);
        c.g[A1][0] = pointer(r, EVENT);
        // About half the seeds: the speech systems' and the stream system's vbase words are
        // typed objects.
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            ssx3_game_base::vbase::adopt_vbases(c, 0, &[SYSTEMS[0], SYSTEMS[1], STREAMS]);
        }
    }

    #[test]
    fn speech_instance_play_event_boundary() {
        const HAS: u32 = SPEECH_BANK_HAS_ID;
        const APPLY: u32 = SPEECH_APPLY_EVENT_CONTEXT;
        const LANGUAGE: u32 = SPEECH_GET_LANGUAGE;
        const TIME: u32 = STREAM_TIME_REMAINING;
        const REQUESTS: u32 = STREAM_REQUESTS;
        const TIMER: u32 = BANK_MONITOR_ADD_TIMER;
        let row = Row {
            entry: 0x002b_04d8,
            table: TYPED,
            seeds: 4800,
            unwind_seeds: 90,
            fixture: play_fixture,
            exits: &[
                (&[HAS], Some(u64::MAX)),
                (&[HAS; 5], Some(u64::MAX)),
                (&[HAS, APPLY], Some(u64::MAX)),
                (
                    &[
                        HAS,
                        APPLY,
                        LANGUAGE,
                        VOLUME_ID,
                        TIME,
                        REQUESTS,
                        UPDATE_VOLUME,
                        PLAY,
                    ],
                    None,
                ),
                (
                    &[
                        HAS,
                        APPLY,
                        LANGUAGE,
                        VOLUME_ID,
                        TIME,
                        REQUESTS,
                        UPDATE_VOLUME,
                        STREAM_SET_VOLUME_SCALE_PTR,
                        PLAY,
                    ],
                    None,
                ),
                (
                    &[
                        HAS,
                        APPLY,
                        LANGUAGE,
                        VOLUME_ID,
                        TIME,
                        REQUESTS,
                        STREAM_PLAYING,
                        PLAY,
                    ],
                    None,
                ),
                (
                    &[
                        HAS,
                        APPLY,
                        LANGUAGE,
                        VOLUME_ID,
                        TIME,
                        REQUESTS,
                        STREAM_PLAYING,
                        PLAY,
                        TIMER,
                    ],
                    None,
                ),
            ],
            kept: &[],
            watch: &[GAME_GP + 0x6c0..GAME_GP + 0x6d0],
        };
        // A timer for a stream that plays, and one for a stream that does not.
        driver_fakes::check_cases(row, &[0, 1]);
    }
}
