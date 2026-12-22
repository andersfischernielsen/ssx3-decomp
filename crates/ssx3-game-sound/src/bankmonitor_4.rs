//! `bankmonitor_4` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-4`): the song
//! and music volume/PATH wrappers, the PATH tick wrappers, the platform track queries and
//! queueing, the bank-monitor free-instance search, the PATH branch and master-track picks,
//! the speech event player and the PATH track-control setter.
//!
//! The game objects (music players, PATH maps/tracks/network, bank monitor, speech system and
//! player, platform track slots and bank slots) stay in guest RAM at their game addresses and
//! layouts, through the named offsets below. Calls to every register-level callee stay calls by
//! address so the call logs match the generated bodies; the same-unit call in
//! `MusicPlayer_SetVolumePercent` stays a call by address of `SongInstance_SetVolumePercent`.
//! `PATH_SelectBranch` and `PATH_SelectMasterTrack` are leaf bodies and work in typed locals.
//!
//! `SpeechInstance_PlayEvent` builds its path string and the ninth argument (the gain) in a
//! scratch frame of the old size (`0x170`) at the old offsets (`frame + 0x10` buffer, `frame`
//! gain word); its virtual calls take all eight register arguments (and `f12`, the stack gain
//! word for `PlayPositional`), and `BankMonitor_AddTimer` gets the 64-bit timer constant from
//! `0x4a37d8`/`0x4a37e0` through `gcall_words`.
//!
//! Floats: `StreamArray_GetTimeRemaining`'s `f0` is converted with `FpuF32::to_i32` (`cvt.w.s`),
//! as the old body does; nothing else computes floats.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves (except the
//! speech scratch frame) and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::{arg, arg64, mult, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SONG_INSTANCE_SET_VOLUME_PERCENT: u32 = 0x002b_23e8;
const SONG_INSTANCE_PATH_CMD_A: u32 = 0x002b_2120;
const PATH_SET_VOLUME_PERCENT: u32 = 0x003d_5508;
const PATH_UPDATE: u32 = 0x003d_5128;
const PATH_PLAT_REFRESH_STATUS: u32 = 0x002a_efa8;
const PATH_PLAT_GET_QUEUED_ENTRY_VALUE: u32 = 0x002a_eaa8;
const BANK_MONITOR_POLL_FREE: u32 = 0x002a_bb80;
const PATH_PLAT_SET_VOLUME: u32 = 0x002a_f6c0;
const PATH_PLAT_FIND_BANK_SLOT: u32 = 0x002a_e230;
const PATH_PLAT_GET_TIME_MS: u32 = 0x002a_f370;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_PLAY: u32 = 0x003b_6820;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SNDSTRM_PURGE: u32 = 0x003b_78f8;
const SNDSTRM_QUEUE_MEMORY: u32 = 0x003b_7e10;
const SNDSTRM_QUEUE_FILE: u32 = 0x003b_78d8;
const SPEECH_BANK_HAS_ID: u32 = 0x002a_fa58;
const SPEECH_APPLY_EVENT_CONTEXT: u32 = 0x002b_1520;
const SPEECH_GET_LANGUAGE: u32 = 0x002b_03b8;
const LIBC_SPRINTF: u32 = 0x0041_7828;
const STREAM_TIME_REMAINING: u32 = 0x002a_ae78;
const STREAM_REQUESTS: u32 = 0x002a_ae08;
const STREAM_PLAYING: u32 = 0x002a_b028;
const STREAM_SET_VOLUME_SCALE_PTR: u32 = 0x002a_b0d0;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const PATH_SELECT_MAP: u32 = 0x003d_5450;

// --- Guest data and offsets. -------------------------------------------------------------------

const SONG_INSTANCE_PLAYING: u32 = 0x54;

const MP_ACTIVE: u32 = 0x418;
const MP_SONG: u32 = 0x408;

const PATH_PLAT_TRACKS: u32 = 0x004d_3e98;
const PLAT_TRACK_DIRTY: u32 = 0x65;
const PLAT_TRACK_STATE: u32 = 0x58;

const PATH_TRACK_FLAGS: u32 = 0x20;
const PATH_TRACK_SLOT: u32 = 0x54;

const BANK_MONITOR_INSTANCES: u32 = 0x8ec;
const BANK_MONITOR_INSTANCE_SIZE: u32 = 0xc0;
const BANK_MONITOR_INSTANCE_COUNT: i32 = 64;

/// Platform player slot (`tPathPlayer`) fields and the bank-slot record table.
const PLAT_QUEUE_TRACKS: u32 = 0x004d_3e98;
const PLAT_QUEUE_BANK_SLOTS: u32 = 0x004d_3ef8;
const BANK_SLOT_SIZE: u32 = 0x28;
const BANK_SLOT_HANDLE: u32 = 0x4;
const BANK_SLOT_LAST_PLAY: u32 = 0x24;
const PL_HANDLE: u32 = 0x0;
const PL_PATCH: u32 = 0x4;
const PL_PRELOAD_DATA: u32 = 0x28;
const PL_PRELOAD_LIMIT: u32 = 0x2c;
const PL_VOLUME: u32 = 0x30;
const PL_IS_BANK_PLAYER: u32 = 0x64;
const PL_DIRTY: u32 = 0x65;
const PL_REQUEST_COUNT: u32 = 0x66;
const PL_REQUESTS: u32 = 0x6c;
const REQ_LENGTH: u32 = 0x0;
const REQ_HANDLE: u32 = 0x4;
const REQ_SIZE: u32 = 0xc;

/// PATH network and node/tracker layout.
const PATH_NETWORK_GLOBAL: u32 = 0x0044_f420;
const NET_NODE_BASE: u32 = 0x34;
const NET_NODE_INDEX: u32 = 0x38;
const NET_TRACKERS: u32 = 0x58;
const NODE_WORD1: u32 = 0x4;
const NODE_BRANCHES: u32 = 0x10;
const TRACKER_LANE: u32 = 0x20;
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
const TRACK_CONTROL: u32 = 0x1;
const TRACK_PREV: u32 = 0x2;
const TRACK_DISABLED: u32 = 0x3;
const TRACK_LENGTH: u32 = 0x24;
const TRACK_HEADER: u32 = 0x30;
const TRACK_FLAGS: u32 = 0x36;

/// Speech system/instance/event layout.
const SPEECH_SYSTEM_GP: u32 = 0x6c4;
const SPEECH_PLAYER_VTABLE: u32 = 0x1bc;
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

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `f` with eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`) and return `v0`
/// (low word; these callees return void or an ignored int).
fn gcall_words(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u32> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// Open a scratch stack frame of `bytes` bytes below `sp`, run `f` with its base, and restore
/// `sp` on success.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

fn speech_system(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_add(SPEECH_SYSTEM_GP))
}

// --- Simple wrappers. --------------------------------------------------------------------------

/// `void SongInstance_SetVolumePercent(SongInstance* self, s8 percent)` (0x2b23e8): when the
/// song is playing (`+0x54` non-zero), set the music tracks' volume through
/// `PATH_SetVolumePercent(0x11000002, percent)`.
pub fn song_instance_set_volume_percent(c: &mut Cpu, this: u32, percent: i8) -> R<()> {
    if rd32(c, this.wrapping_add(SONG_INSTANCE_PLAYING)) != 0 {
        gcall(
            c,
            PATH_SET_VOLUME_PERCENT,
            [0x1100_0002, percent as i32 as u32],
        )?;
    }
    Ok(())
}

/// `void MusicPlayer_PathCmdA(MusicPlayer* self, int value)` (0x2b3c28): when the player is active
/// and has a song instance, forward PATH command A to it with `value`, the track control value
/// that picks the music's branches.
pub fn music_player_path_cmd_a(c: &mut Cpu, this: u32, value: u32) -> R<()> {
    if rd32(c, this.wrapping_add(MP_ACTIVE)) != 0 {
        let song = rd32(c, this.wrapping_add(MP_SONG));
        if song != 0 {
            gcall(c, SONG_INSTANCE_PATH_CMD_A, [song, value])?;
        }
    }
    Ok(())
}

/// `void MusicPlayer_SetVolumePercent(MusicPlayer* self, s8 percent)` (0x2b3d10): when the
/// player is active and has a song instance, sets the song's PATH volume percentage.
pub fn music_player_set_volume_percent(c: &mut Cpu, this: u32, percent: i8) -> R<()> {
    if rd32(c, this.wrapping_add(MP_ACTIVE)) != 0 {
        let song = rd32(c, this.wrapping_add(MP_SONG));
        if song != 0 {
            gcall(
                c,
                SONG_INSTANCE_SET_VOLUME_PERCENT,
                [song, percent as i32 as u32],
            )?;
        }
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
    if c.lb(track.wrapping_add(PLAT_TRACK_DIRTY)) != 0 {
        gcall(c, PATH_PLAT_REFRESH_STATUS, [0])?;
        track = rd32(c, slot);
    } else {
        // The old body re-reads the slot pointer in both arms before loading its state.
        track = rd32(c, slot);
    }
    Ok(rd32(c, track.wrapping_add(PLAT_TRACK_STATE)) as i32)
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
    let mut count = queued_slots(rd32(c, track.wrapping_add(PATH_TRACK_FLAGS)));
    while index < count {
        let slot = rd32(c, track.wrapping_add(PATH_TRACK_SLOT));
        let value = gcall(c, PATH_PLAT_GET_QUEUED_ENTRY_VALUE, [slot, index])? as i32;
        count = queued_slots(rd32(c, track.wrapping_add(PATH_TRACK_FLAGS)));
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
        let base = rd32(c, this.wrapping_add(BANK_MONITOR_INSTANCES));
        let free = gcall(c, BANK_MONITOR_POLL_FREE, [base.wrapping_add(offset)])?;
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
        gcall(c, PATH_PLAT_SET_VOLUME, [track, volume as i32 as u32])?;
    }
    if c.lb(slot.wrapping_add(PL_IS_BANK_PLAYER)) != 0 {
        let mut patch_offset = patch_offset;
        if patch_offset <= -1 {
            patch_offset = 0;
        }
        let bank_key = key.wrapping_shr(16);
        let bank_index = gcall(c, PATH_PLAT_FIND_BANK_SLOT, [track, bank_key])? as i32;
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
        wr32(c, slot.wrapping_add(PL_PATCH), m_patch);
        gcall(c, SND_LOCK, [])?;
        let play_handle = gcall(
            c,
            SND_PLAY,
            [bank_handle as u32, m_patch, slot.wrapping_add(PL_VOLUME)],
        )?;
        gcall(c, SND_UNLOCK, [])?;
        let now = gcall(c, PATH_PLAT_GET_TIME_MS, [])?;
        let bank_slot =
            PLAT_QUEUE_BANK_SLOTS.wrapping_add((bank_index as u32).wrapping_mul(BANK_SLOT_SIZE));
        wr32(c, bank_slot.wrapping_add(BANK_SLOT_LAST_PLAY), now);
        wr32(c, slot.wrapping_add(PL_HANDLE), bank_handle as u32);
        let reqs = rd32(c, slot.wrapping_add(PL_REQUESTS));
        wr32(c, reqs.wrapping_add(REQ_HANDLE), play_handle);
        let reqs2 = rd32(c, slot.wrapping_add(PL_REQUESTS));
        wr32(c, reqs2.wrapping_add(REQ_LENGTH), request_length);
        c.sb(slot.wrapping_add(PL_DIRTY), 1);
        return Ok(play_handle as i32);
    }
    // Stream mode.
    let file_offset = sx(key.wrapping_shl(7));
    if purge_first != 0 {
        let stream_handle = rd32(c, slot.wrapping_add(PL_HANDLE));
        gcall(c, SNDSTRM_PURGE, [stream_handle])?;
        let count = c.lb(slot.wrapping_add(PL_REQUEST_COUNT)) as i32;
        let mut left = count.wrapping_sub(1);
        if left > 0 {
            let mut offset = mult(c, left as u32, REQ_SIZE);
            while left > 0 {
                let subs = rd32(c, slot.wrapping_add(PL_REQUESTS));
                left = left.wrapping_sub(1);
                let at = offset.wrapping_add(subs);
                wr32(c, at.wrapping_sub(8), u32::MAX);
                let subs2 = rd32(c, slot.wrapping_add(PL_REQUESTS));
                let at2 = offset.wrapping_add(subs2);
                wr32(c, at2.wrapping_sub(0xc), u32::MAX);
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
    let preload = rd32(c, slot.wrapping_add(PL_PRELOAD_DATA));
    let handle = if preload != 0 && file_offset < sx(rd32(c, slot.wrapping_add(PL_PRELOAD_LIMIT))) {
        let stream_handle = rd32(c, slot.wrapping_add(PL_HANDLE));
        gcall(
            c,
            SNDSTRM_QUEUE_MEMORY,
            [stream_handle, hold, preload, file_offset as u32],
        )?
    } else {
        let stream_handle = rd32(c, slot.wrapping_add(PL_HANDLE));
        gcall(
            c,
            SNDSTRM_QUEUE_FILE,
            [stream_handle, hold, file_name, file_offset as u32],
        )?
    };
    if (handle as i32) >= 0 {
        let count = c.lb(slot.wrapping_add(PL_REQUEST_COUNT)) as i32;
        let mut left = count.wrapping_sub(1);
        if left > 0 {
            let mut offset = mult(c, left as u32, REQ_SIZE);
            while left > 0 {
                let subs = rd32(c, slot.wrapping_add(PL_REQUESTS));
                left = left.wrapping_sub(1);
                let at = offset.wrapping_add(subs);
                let value = Addr(at.wrapping_sub(REQ_SIZE)).read_u64_unaligned(c);
                let pos = rd32(c, at.wrapping_sub(4));
                Addr(at).write_u64_unaligned(c, value);
                wr32(c, at.wrapping_add(8), pos);
                offset = offset.wrapping_sub(REQ_SIZE);
                if left <= 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002ae980);
                }
            }
        }
        let reqs = rd32(c, slot.wrapping_add(PL_REQUESTS));
        wr32(c, reqs.wrapping_add(REQ_HANDLE), handle);
        let reqs2 = rd32(c, slot.wrapping_add(PL_REQUESTS));
        wr32(c, reqs2.wrapping_add(REQ_LENGTH), request_length);
    }
    c.sb(slot.wrapping_add(PL_DIRTY), 1);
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
    let tracker_table = net.wrapping_add(((header32 >> 14) & 0x7c) as u32);
    let tracker = rd32(c, tracker_table.wrapping_add(NET_TRACKERS));
    let tracker_node = c.lh(tracker.wrapping_add(TRACKER_NODE)) as i16 as i64;
    let branches = record.wrapping_add(NODE_BRANCHES);
    let mut best: i64 = -1;
    let mut lane = lane_arg;
    if tracker_node == node {
        let lane_word = rd32(c, tracker.wrapping_add(TRACKER_LANE));
        let lane4 = sext4(lane_word) as i32;
        let node_count = (header32 as i32) >> 28;
        lane = (lane4 & 0x7f) as i64;
        if node_count > 0 {
            let new_lane = lane4.wrapping_sub(1);
            let new_word = (lane_word & 0xffff_fff0) | (new_lane as u32 & 0xf);
            wr32(c, tracker.wrapping_add(TRACKER_LANE), new_word);
            let low4 = sext4((new_lane & 0xf) as u32) as i32;
            if low4 == -1 {
                c.sh(tracker.wrapping_add(TRACKER_NODE), u64::MAX);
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
                let mut d_lo = sx((lo as u32).wrapping_sub(lane32) as u32) as i64;
                let mut d_hi = sx((hi as u32).wrapping_sub(lane32) as u32) as i64;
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
            let disabled = c.lbu(track.wrapping_add(TRACK_DISABLED));
            if disabled == 0 {
                let flags = c.lh(track.wrapping_add(TRACK_FLAGS)) as i64;
                let mut valid = false;
                if flags >= 0 {
                    let header = rd32(c, track.wrapping_add(TRACK_HEADER));
                    valid = header != 0;
                }
                if valid {
                    let len = rd32(c, track.wrapping_add(TRACK_LENGTH));
                    let cur = rd32(c, state.wrapping_add(4));
                    if sx(cur) < sx(len) {
                        wr32(c, state.wrapping_add(4), len);
                        wr32(c, state, i);
                        let header = rd32(c, track.wrapping_add(TRACK_HEADER));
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

/// The virtual `PlayPositional` call (player vtable slot at `+8/+0xc`): eight register
/// arguments, `f12` loaded from `inst + 0x8f4`, and the gain word on the caller's stack at
/// `frame`. Returns the speech handle.
fn speech_play_start(c: &mut Cpu, inst: u32, event: u32, frame: u32, hold: Option<u32>) -> R<u32> {
    let system = speech_system(c);
    let vt = rd32(c, system.wrapping_add(SPEECH_PLAYER_VTABLE));
    let delta = c.lh(vt.wrapping_add(8)) as u32;
    let func = rd32(c, vt.wrapping_add(0xc));
    let this = system.wrapping_add(delta);
    let gain = rd32(c, inst.wrapping_add(SPEECH_GAIN));
    c.sw(frame, gain as u64);
    c.lwc1(12, inst.wrapping_add(SPEECH_P2));
    let t1 = match hold {
        Some(v) => v,
        None => rd32(c, inst.wrapping_add(SPEECH_HOLD)),
    };
    let stream = rd32(c, inst.wrapping_add(SPEECH_STREAM));
    let file_off = rd32(c, event.wrapping_add(SPEECH_EVENT_FILE_OFFSET));
    let p0 = rd32(c, inst.wrapping_add(SPEECH_P0));
    let p1 = rd32(c, inst.wrapping_add(SPEECH_P1));
    let p3 = rd32(c, inst.wrapping_add(SPEECH_P3));
    gcall(
        c,
        func,
        [
            this,
            stream,
            frame.wrapping_add(0x10),
            file_off,
            p0,
            t1,
            p1,
            p3,
        ],
    )
}

/// `int SpeechInstance_PlayEvent(SpeechInstance* self, SpeechEvent* ev)` (0x2b04d8): finds the
/// bank holding the event id, applies the event context, builds the bank's `.dat` path, gets
/// the volume id and stream state, and starts the speech (busy stream: hold -1 and a monitor
/// timer; idle stream: volume scale pointer and the instance's hold time).
pub fn speech_instance_play_event(c: &mut Cpu, inst: u32, event: u32) -> R<i32> {
    let banks = inst.wrapping_add(SPEECH_BANKS);
    let id = rd32(c, event);
    let mut idx: i32 = -1;
    let first_bank = rd32(c, banks.wrapping_add(id.wrapping_shl(2)));
    if gcall(c, SPEECH_BANK_HAS_ID, [first_bank, id])? != 0 {
        // The old body re-reads the event's bank id after the query.
        idx = rd32(c, event) as i32;
    } else {
        let count = rd32(c, inst.wrapping_add(SPEECH_BANK_COUNT)) as i32;
        if count > 0 {
            let mut i: i32 = 0;
            let mut cursor = banks;
            let mut bank = rd32(c, cursor);
            loop {
                let bank_id = rd32(c, event);
                cursor = cursor.wrapping_add(4);
                if gcall(c, SPEECH_BANK_HAS_ID, [bank, bank_id])? != 0 {
                    idx = i;
                }
                let count_now = rd32(c, inst.wrapping_add(SPEECH_BANK_COUNT)) as i32;
                i = i.wrapping_add(1);
                if !((i as i64) < (count_now as i64)) {
                    break;
                }
                bank = rd32(c, cursor);
                if event_due(c) {
                    deliver_event_here(c, 0x002b_0538);
                }
            }
        }
    }
    if idx < 0 {
        return Ok(-1);
    }
    let system = speech_system(c);
    let inst_index = rd32(c, inst);
    let key = c.lhu(event.wrapping_add(SPEECH_EVENT_KEY)) as u32;
    if gcall(c, SPEECH_APPLY_EVENT_CONTEXT, [system, inst_index, key])? == 0 {
        return Ok(-1);
    }
    with_stack(c, 0x170, |c, frame| -> R<i32> {
        let bank_slot = inst
            .wrapping_add(SPEECH_BANKS)
            .wrapping_add((idx as u32).wrapping_shl(2));
        let bank = rd32(c, bank_slot);
        let lang = gcall(
            c,
            SPEECH_GET_LANGUAGE,
            [bank.wrapping_add(SPEECH_NAME_OFFSET)],
        )?;
        let lang_off = mult(c, lang, SPEECH_LANG_SIZE);
        let system = speech_system(c);
        let bank = rd32(c, bank_slot);
        let prefix = sx(lang_off.wrapping_add(SPEECH_LANG_PREFIXES));
        let buf = frame.wrapping_add(0x10);
        gcall(
            c,
            LIBC_SPRINTF,
            [
                buf,
                STR_PATH_FORMAT,
                STR_DATA_DIR,
                system.wrapping_add(prefix as u32),
                bank.wrapping_add(SPEECH_NAME_OFFSET),
            ],
        )?;
        // GetSpeechVolumeIdentifier: slot +0x10.
        let system = speech_system(c);
        let bank = rd32(c, bank_slot);
        let vt = rd32(c, system.wrapping_add(SPEECH_PLAYER_VTABLE));
        let delta = c.lh(vt.wrapping_add(0x10)) as u32;
        let func = rd32(c, vt.wrapping_add(0x14));
        let this = system.wrapping_add(delta);
        let self_word = rd32(c, inst);
        let name = rd32(c, bank.wrapping_add(SPEECH_SHORT_NAME));
        let volume_id = gcall(c, func, [this, self_word, name])?;
        // Time remaining and stream requests.
        let system = speech_system(c);
        let streams = rd32(c, system);
        let stream_id = rd32(c, inst.wrapping_add(SPEECH_STREAM));
        gcall(c, STREAM_TIME_REMAINING, [streams, stream_id])?;
        let remaining = FpuF32(c.f[0]).to_i32();
        let system = speech_system(c);
        let streams = rd32(c, system);
        let stream_id = rd32(c, inst.wrapping_add(SPEECH_STREAM));
        let requests = gcall(c, STREAM_REQUESTS, [streams, stream_id])?;
        if requests == 0 {
            // Idle stream: update the volume scale pointer, then start with the instance's hold.
            let system = speech_system(c);
            let vt = rd32(c, system.wrapping_add(SPEECH_PLAYER_VTABLE));
            let delta = c.lh(vt.wrapping_add(0x18)) as u32;
            let func = rd32(c, vt.wrapping_add(0x1c));
            let this = system.wrapping_add(delta);
            let self_word = rd32(c, inst);
            let p1 = rd32(c, inst.wrapping_add(SPEECH_P1));
            let w = gcall(c, func, [this, self_word, volume_id, p1])?;
            if w != 0 {
                let system = speech_system(c);
                let streams = rd32(c, system);
                let stream_id = rd32(c, inst.wrapping_add(SPEECH_STREAM));
                gcall(c, STREAM_SET_VOLUME_SCALE_PTR, [streams, stream_id, w])?;
            }
            let handle = speech_play_start(c, inst, event, frame, None)?;
            return Ok(handle as i32);
        }
        let system = speech_system(c);
        let streams = rd32(c, system);
        let stream_id = rd32(c, inst.wrapping_add(SPEECH_STREAM));
        let playing = gcall(c, STREAM_PLAYING, [streams, stream_id])? != 0;
        let handle = speech_play_start(c, inst, event, frame, Some(u32::MAX))? as i32;
        if handle >= 0 {
            let system = speech_system(c);
            let streams = rd32(c, system);
            let timer_addr = if playing { TIMER_PLAYING } else { TIMER_IDLE };
            let timer = Addr(timer_addr).read_u64_unaligned(c);
            let delay = if playing { remaining } else { 0xc8 };
            let monitor = sx(rd32(c, streams).wrapping_add(SPEECH_MONITOR));
            gcall_words(
                c,
                BANK_MONITOR_ADD_TIMER,
                [
                    monitor,
                    sx(delay as u32),
                    timer,
                    sx(inst),
                    sx(handle as u32),
                    sx(volume_id),
                    0,
                    0,
                ],
            )?;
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
    if gcall(c, PATH_SELECT_MAP, [u32::MAX])? == 0 {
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
            if ((flags & 0xf000_0000) & mask) != 0 {
                if ((flags & 0x0f00_0000) & mask) != 0 {
                    if gcall(c, PATH_SELECT_MAP, [map_index & 0xff])? != 0 {
                        set_map_tracks(c, value)?;
                    }
                }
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
            let old = c.lbu(track.wrapping_add(TRACK_CONTROL));
            c.sb(track.wrapping_add(TRACK_CONTROL), value as u64);
            c.sb(track.wrapping_add(TRACK_PREV), old);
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
    let ra = c.g[RA][0];
    let r = song_instance_set_volume_percent(c, arg(c, 0), arg(c, 1) as u8 as i8);
    done_void(c, ra, r);
}

fn a_music_player_path_cmd_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_player_path_cmd_a(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_music_player_set_volume_percent(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_player_set_volume_percent(c, arg(c, 0), arg(c, 1) as u8 as i8);
    done_void(c, ra, r);
}

fn a_path_update_tick42(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_update_tick42(c);
    done_void(c, ra, r);
}

fn a_path_plat_get_track_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_get_track_state(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_path_track_get_queued_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_get_queued_count(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_bank_monitor_find_free_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_find_free_instance(c, arg(c, 0), arg(c, 1));
    done_value(c, ra, r);
}

fn a_path_plat_queue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_queue(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5) as u8 as i8,
        arg64(c, 6) as i64,
        arg(c, 7),
    );
    done_value(c, ra, r);
}

fn a_path_select_branch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = path_select_branch(c, arg64(c, 0) as i64, arg64(c, 1) as i64);
    set_ret(c, v as u32);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_path_update_tick20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_update_tick20(c);
    done_void(c, ra, r);
}

#[allow(dead_code)]
fn a_speech_instance_play_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_instance_play_event(c, arg(c, 0), arg(c, 1));
    done_value(c, ra, r);
}

fn a_path_set_track_control_value(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_set_track_control_value(c, arg(c, 0), arg(c, 1));
    done_value(c, ra, r);
}

fn a_path_select_master_track(c: &mut Cpu) {
    path_select_master_track(c);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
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
    const HID_COUNTER: u32 = FIX + 0x1a0;
    const HID_SCRIPT: u32 = FIX + 0x1b0;
    const FLAGS_AFTER: u32 = FIX + 0x1e0;
    const J_REFRESH_SLOT: u32 = FIX + 0x1e4;
    const J_REFRESH_PTR: u32 = FIX + 0x1e8;

    const F_ANS_BANK_IDX: u32 = FIX + 0x204;
    const F_ANS_PLAY: u32 = FIX + 0x208;
    const F_ANS_TIME: u32 = FIX + 0x20c;
    const F_ANS_QUEUE_MEM: u32 = FIX + 0x210;
    const F_ANS_QUEUE_FILE: u32 = FIX + 0x214;
    const F_ANS_APPLY: u32 = FIX + 0x218;
    const F_ANS_LANG: u32 = FIX + 0x21c;
    const F_ANS_SPRINTF: u32 = FIX + 0x220;
    const F_ANS_FLOAT_BITS: u32 = FIX + 0x224;
    const F_ANS_REQUESTS: u32 = FIX + 0x228;
    const F_ANS_PLAYING: u32 = FIX + 0x22c;
    const F_ANS_VOLUME: u32 = FIX + 0x230;
    const F_ANS_W: u32 = FIX + 0x234;
    const F_ANS_START_HANDLE: u32 = FIX + 0x238;
    const F_ANS_TIMER_RET: u32 = FIX + 0x23c;
    const F_ANS_SELECT_FIRST: u32 = FIX + 0x240;
    const F_ANS_SELECT_INDEX: u32 = FIX + 0x244;
    const F_ANS_SELECT_INDEX_ANS: u32 = FIX + 0x248;
    const F_ANS_SELECTED_MAP: u32 = FIX + 0x24c;

    const J_SPRINTF_T0: u32 = FIX + 0x300;
    const J_ADD_T0: u32 = FIX + 0x308;
    const J_ADD_T1: u32 = FIX + 0x310;
    const J_ADD_T2: u32 = FIX + 0x318;
    const J_ADD_T3: u32 = FIX + 0x320;
    const J_PLAY_T0: u32 = FIX + 0x328;
    const J_PLAY_T1: u32 = FIX + 0x330;
    const J_PLAY_T2: u32 = FIX + 0x338;
    const J_PLAY_T3: u32 = FIX + 0x340;
    const J_PLAY_STACK: u32 = FIX + 0x348;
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
    const SPEECH_INST: u32 = FIX + 0x4000;
    const SPEECH_EVENT: u32 = FIX + 0x5000;
    const SPEECH_VT: u32 = FIX + 0x5100;
    const SPEECH_BANKS: u32 = FIX + 0x5200;
    const SPEECH_SYS: u32 = FIX + 0x5400;
    const SPEECH_STREAMS: u32 = FIX + 0x5600;
    const SPEECH_MON: u32 = FIX + 0x5700;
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
    const VMETH_PLAY_POSITIONAL: u32 = 0x0011_dd98;
    const VMETH_VOLUME_ID: u32 = 0x0011_de60;
    const VMETH_UPDATE_VOLUME: u32 = 0x0011_df18;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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
                    return fall_back($c, prev_cell($name), ssx3_ee::$module::$gen);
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
    fake_fn!(fake_002b1520, s08, f_002b1520__generated, |c| c
        .bus
        .read32(F_ANS_APPLY));
    fake_fn!(fake_002b03b8, s08, f_002b03b8__generated, |c| c
        .bus
        .read32(F_ANS_LANG));
    fake_fn!(fake_002aae08, s08, f_002aae08__generated, |c| c
        .bus
        .read32(F_ANS_REQUESTS));
    fake_fn!(fake_002ab028, s08, f_002ab028__generated, |c| c
        .bus
        .read32(F_ANS_PLAYING));
    fake_fn!(fake_002ab0d0, s08, f_002ab0d0__generated, |c| 0);
    fake_fn!(fake_0011de60, s00, f_0011de60__generated, |c| c
        .bus
        .read32(F_ANS_VOLUME));
    fake_fn!(fake_0011df18, s00, f_0011df18__generated, |c| c
        .bus
        .read32(F_ANS_W));

    fn fake_002aefa8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002aefa8),
                ssx3_ee::s08::f_002aefa8__generated,
            );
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
            return fall_back(
                c,
                prev_cell(fake_002aeaa8),
                ssx3_ee::s08::f_002aeaa8__generated,
            );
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
            return fall_back(
                c,
                prev_cell(fake_002abb80),
                ssx3_ee::s08::f_002abb80__generated,
            );
        }
        let n = c.bus.read32(POLL_COUNTER);
        c.bus.write32(POLL_COUNTER, n.wrapping_add(1));
        let v = c.bus.read32(POLL_SCRIPT.wrapping_add(4 * (n % 16)));
        ret_sx(c, v);
    }

    fn fake_002afa58(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002afa58),
                ssx3_ee::s08::f_002afa58__generated,
            );
        }
        let n = c.bus.read32(HID_COUNTER);
        c.bus.write32(HID_COUNTER, n.wrapping_add(1));
        let v = c.bus.read32(HID_SCRIPT.wrapping_add(4 * (n % 8)));
        ret_sx(c, v);
    }

    fn fake_00417828(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00417828),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        c.bus.write64(J_SPRINTF_T0, c.g[T0][0]);
        let v = c.bus.read32(F_ANS_SPRINTF);
        ret_sx(c, v);
    }

    fn fake_002aae78(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002aae78),
                ssx3_ee::s08::f_002aae78__generated,
            );
        }
        c.f[0] = c.bus.read32(F_ANS_FLOAT_BITS);
        ret_sx(c, 0);
    }

    fn fake_002adca0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002adca0),
                ssx3_ee::s08::f_002adca0__generated,
            );
        }
        c.bus.write64(J_ADD_T0, c.g[T0][0]);
        c.bus.write64(J_ADD_T1, c.g[T1][0]);
        c.bus.write64(J_ADD_T2, c.g[T2][0]);
        c.bus.write64(J_ADD_T3, c.g[T3][0]);
        let v = c.bus.read32(F_ANS_TIMER_RET);
        ret_sx(c, v);
    }

    fn fake_0011dd98(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_0011dd98),
                ssx3_ee::s00::f_0011dd98__generated,
            );
        }
        c.bus.write64(J_PLAY_T0, c.g[T0][0]);
        c.bus.write64(J_PLAY_T1, c.g[T1][0]);
        c.bus.write64(J_PLAY_T2, c.g[T2][0]);
        c.bus.write64(J_PLAY_T3, c.g[T3][0]);
        let sp = c.g[SP][0] as u32;
        let stack = c.lw(sp);
        c.bus.write64(J_PLAY_STACK, stack);
        let v = c.bus.read32(F_ANS_START_HANDLE);
        ret_sx(c, v);
    }

    fn fake_003d5450(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_003d5450),
                ssx3_ee::s14::f_003d5450__generated,
            );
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
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B23E8),
                fake_002b23e8,
                prev_cell(fake_002b23e8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B2120),
                fake_002b2120,
                prev_cell(fake_002b2120),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D5508),
                fake_003d5508,
                prev_cell(fake_003d5508),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D5128),
                fake_003d5128,
                prev_cell(fake_003d5128),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AEFA8),
                fake_002aefa8,
                prev_cell(fake_002aefa8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AEAA8),
                fake_002aeaa8,
                prev_cell(fake_002aeaa8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ABB80),
                fake_002abb80,
                prev_cell(fake_002abb80),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF6C0),
                fake_002af6c0,
                prev_cell(fake_002af6c0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AE230),
                fake_002ae230,
                prev_cell(fake_002ae230),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_003b58a0,
                prev_cell(fake_003b58a0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B6820),
                fake_003b6820,
                prev_cell(fake_003b6820),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_003b58d8,
                prev_cell(fake_003b58d8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF370),
                fake_002af370,
                prev_cell(fake_002af370),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B78F8),
                fake_003b78f8,
                prev_cell(fake_003b78f8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B7E10),
                fake_003b7e10,
                prev_cell(fake_003b7e10),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B78D8),
                fake_003b78d8,
                prev_cell(fake_003b78d8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AFA58),
                fake_002afa58,
                prev_cell(fake_002afa58),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B1520),
                fake_002b1520,
                prev_cell(fake_002b1520),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B03B8),
                fake_002b03b8,
                prev_cell(fake_002b03b8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_00417828,
                prev_cell(fake_00417828),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AAE78),
                fake_002aae78,
                prev_cell(fake_002aae78),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AAE08),
                fake_002aae08,
                prev_cell(fake_002aae08),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AB028),
                fake_002ab028,
                prev_cell(fake_002ab028),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AB0D0),
                fake_002ab0d0,
                prev_cell(fake_002ab0d0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ADCA0),
                fake_002adca0,
                prev_cell(fake_002adca0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011DD98),
                fake_0011dd98,
                prev_cell(fake_0011dd98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011DE60),
                fake_0011de60,
                prev_cell(fake_0011de60),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011DF18),
                fake_0011df18,
                prev_cell(fake_0011df18),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D5450),
                fake_003d5450,
                prev_cell(fake_003d5450),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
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
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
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
            ssx3_ee::s08::f_002b23e8__generated,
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
        run(
            ssx3_ee::s08::f_002b3c28__generated,
            a_music_player_path_cmd_a,
            0x002b_3c28,
            36,
            &|c, r, seed| {
                fill_random(c, r, MUSIC, 0x500);
                let mode = seed % 3;
                put32(c, MUSIC + MP_ACTIVE, if mode == 0 { 0 } else { 1 });
                put32(c, MUSIC + MP_SONG, if mode == 2 { FIX + 0x1000 } else { 0 });
                let value = if seed % 2 == 0 { 127 } else { 1 + seed };
                args(c, &[MUSIC, value]);
            },
        );
    }

    // --- MusicPlayer_SetVolumePercent. ---------------------------------------------------------
    // Branches: inactive; active without song; active with song (positive/negative/low-byte
    // sign-extension values).

    #[test]
    fn music_player_set_volume_percent_boundary() {
        run(
            ssx3_ee::s08::f_002b3d10__generated,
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
        run(
            ssx3_ee::s14::f_003d54e8__generated,
            a_path_update_tick42,
            0x003d_54e8,
            16,
            &|c, r, _seed| {
                fill_random(c, r, FIX + 0x2000, 0x40);
            },
        );
    }

    #[test]
    fn path_update_tick20_boundary() {
        run(
            ssx3_ee::s14::f_003d54c8__generated,
            a_path_update_tick20,
            0x003d_54c8,
            16,
            &|c, r, _seed| {
                fill_random(c, r, FIX + 0x2000, 0x40);
            },
        );
    }

    // --- PATH_PlatGetTrackState. ---------------------------------------------------------------
    // Branches: null table slot; clean track; dirty track (refresh replacing the slot pointer
    // or leaving it).

    #[test]
    fn path_plat_get_track_state_boundary() {
        v0_pair!(
            old_plat_state,
            new_plat_state,
            ssx3_ee::s08::f_002aebd0__generated,
            a_path_plat_get_track_state
        );
        run(
            old_plat_state,
            new_plat_state,
            0x002a_ebd0,
            48,
            &|c, r, seed| {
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
            },
        );
    }

    // --- PATH_TrackGetQueuedCount. -------------------------------------------------------------
    // Branches: count 0; count > 0 with negative (skipped) and positive values; count re-read
    // each iteration and changed by the callee (shrunk / grown).

    #[test]
    fn path_track_get_queued_count_boundary() {
        v0_pair!(
            old_queued_count,
            new_queued_count,
            ssx3_ee::s14::f_003d4950__generated,
            a_path_track_get_queued_count
        );
        run(
            old_queued_count,
            new_queued_count,
            0x003d_4950,
            64,
            &|c, r, seed| {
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
            },
        );
    }

    // --- BankMonitor_FindFreeInstance. ---------------------------------------------------------
    // Branches: poll result 0/1 patterns; n = 0, positive reachable/not reachable, negative.

    #[test]
    fn bank_monitor_find_free_instance_boundary() {
        v0_pair!(
            old_find_free,
            new_find_free,
            ssx3_ee::s08::f_002acf60__generated,
            a_bank_monitor_find_free_instance
        );
        run(
            old_find_free,
            new_find_free,
            0x002a_cf60,
            96,
            &|c, r, seed| {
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
            },
        );
    }

    // --- PATH_PlatQueue. -----------------------------------------------------------------------
    // Branches: volume >= 0 / < 0; bank player (bank lookup fail / handle fail / valid, patch
    // offset clamped or not); stream player purge on/off with count clear loop; preload absent,
    // preloaded offset inside/outside; queue handle negative/positive; request shift loop;
    // dirty byte always set.

    #[test]
    fn path_plat_queue_boundary() {
        v0_pair!(
            old_plat_queue,
            new_plat_queue,
            ssx3_ee::s08::f_002ae7a8__generated,
            a_path_plat_queue
        );
        run(
            old_plat_queue,
            new_plat_queue,
            0x002a_e7a8,
            132,
            &|c, r, seed| {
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
            },
        );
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
        v0_pair!(
            old_select_branch,
            new_select_branch,
            ssx3_ee::s14::f_003d37a0__generated,
            a_path_select_branch
        );
        run(
            old_select_branch,
            new_select_branch,
            0x003d_37a0,
            144,
            &|c, r, seed| {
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
            },
        );
    }

    // --- SpeechInstance_PlayEvent. -------------------------------------------------------------
    // Branches: bank at event id; bank scan (found last/none, count 0/negative); apply request
    // fail; stream busy (playing/non-playing, start handle negative/non-negative, timers);
    // stream idle (volume scale pointer present/absent, hold time, buffer/stack gain).

    fn speech_setup(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, GAME_GP + SPEECH_SYSTEM_GP, SPEECH_SYS);
        fill_random(c, r, SPEECH_SYS, 0x200);
        put32(c, SPEECH_SYS + SPEECH_PLAYER_VTABLE, SPEECH_VT);
        put32(c, SPEECH_SYS, SPEECH_STREAMS);
        put32(c, SPEECH_STREAMS, SPEECH_MON);
        fill_random(c, r, SPEECH_MON, 0x200);
        // The vtable entry is a halfword delta and a function word at +4 of the offset.
        put16(c, SPEECH_VT + 8, ((r.next_u32() as i16 as i32) & !3) as u16);
        put32(c, SPEECH_VT + 0xc, VMETH_PLAY_POSITIONAL);
        put16(
            c,
            SPEECH_VT + 0x10,
            ((r.next_u32() as i16 as i32) & !3) as u16,
        );
        put32(c, SPEECH_VT + 0x14, VMETH_VOLUME_ID);
        put16(
            c,
            SPEECH_VT + 0x18,
            ((r.next_u32() as i16 as i32) & !3) as u16,
        );
        put32(c, SPEECH_VT + 0x1c, VMETH_UPDATE_VOLUME);

        put64(
            c,
            TIMER_PLAYING,
            r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
        );
        put64(
            c,
            TIMER_IDLE,
            r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
        );

        fill_random(c, r, SPEECH_INST, 0x900);
        let bank_count = match seed % 4 {
            0 => 0u32,
            1 => 1,
            2 => 3,
            _ => 0xffff_ffff,
        };
        put32(c, SPEECH_INST + SPEECH_BANK_COUNT, bank_count);
        fill_random(c, r, SPEECH_BANKS, 4 * 0x80);
        for i in 0..4u32 {
            let bank = SPEECH_BANKS + i * 0x80;
            put32(c, SPEECH_INST + SPEECH_BANKS + 4 * i, bank);
            put32(c, bank + SPEECH_SHORT_NAME, r.next_u32());
        }
        put32(c, SPEECH_INST, r.next_u32());
        put32(c, SPEECH_INST + SPEECH_STREAM, r.next_u32() | 1);
        put32(c, SPEECH_INST + SPEECH_HOLD, r.next_u32());
        put32(c, SPEECH_INST + SPEECH_P0, r.next_u32());
        put32(c, SPEECH_INST + SPEECH_P1, r.next_u32());
        put32(c, SPEECH_INST + SPEECH_P2, r.next_u32());
        put32(c, SPEECH_INST + SPEECH_P3, r.next_u32());
        put32(c, SPEECH_INST + SPEECH_GAIN, r.next_u32());

        let bank_id = match seed % 5 {
            0 => 0,
            _ => 1 + (r.next_u32() % 3),
        };
        fill_random(c, r, SPEECH_EVENT, 0x20);
        put32(c, SPEECH_EVENT, bank_id);
        put32(c, SPEECH_EVENT + SPEECH_EVENT_FILE_OFFSET, r.next_u32());
        put16(c, SPEECH_EVENT + SPEECH_EVENT_KEY, r.next_u32() as u16);

        // HasBankId answer script: direct check then bank scan.
        put32(c, HID_COUNTER, 0);
        for i in 0..8u32 {
            put32(c, HID_SCRIPT + 4 * i, 0);
        }
        let bank_mode = seed % 4;
        let found = matches!(bank_mode, 0 | 1 | 2);
        if bank_mode == 0 {
            put32(c, HID_SCRIPT, 1);
        } else if bank_mode == 1 {
            put32(c, HID_SCRIPT, 0);
            put32(c, HID_SCRIPT + 4 * 3, 1);
        } else if bank_mode == 2 {
            put32(c, HID_SCRIPT, 0);
            put32(c, HID_SCRIPT + 4 * 1, 1);
            put32(c, HID_SCRIPT + 4 * 2, 1);
        }
        put32(c, F_ANS_APPLY, if found && seed % 7 != 0 { 1 } else { 0 });
        put32(c, F_ANS_LANG, (seed % 3) as u32);
        put32(c, F_ANS_SPRINTF, 0);
        put32(c, F_ANS_VOLUME, r.next_u32());
        let floats = [
            0x4020_0000u32,
            0xc060_0000,
            0x42f6_0000,
            0x0000_0000,
            0x8000_0000,
            0x3fc0_0000,
        ];
        put32(c, F_ANS_FLOAT_BITS, floats[(seed as usize) % floats.len()]);
        let busy = (seed / 3) % 2 == 1;
        put32(c, F_ANS_REQUESTS, if busy { 1 } else { 0 });
        put32(c, F_ANS_PLAYING, if seed % 3 == 0 { 0 } else { 1 });
        put32(c, F_ANS_W, if seed % 2 == 0 { 0 } else { FIX + 0x1000 });
        let handle = match seed % 4 {
            0 => 0xffff_ffff,
            1 => 0,
            2 => r.next_u32() & 0x7fff_ffff,
            _ => r.next_u32(),
        };
        put32(c, F_ANS_START_HANDLE, handle);
        put32(c, F_ANS_TIMER_RET, 0);
        args(c, &[SPEECH_INST, SPEECH_EVENT]);
    }

    #[test]
    fn speech_instance_play_event_boundary() {
        v0_pair!(
            old_speech_play,
            new_speech_play,
            ssx3_ee::s08::f_002b04d8__generated,
            a_speech_instance_play_event
        );
        run(
            old_speech_play,
            new_speech_play,
            0x002b_04d8,
            144,
            &|c, r, seed| {
                speech_setup(c, r, seed);
            },
        );
    }

    // --- PATH_SetTrackControlValue. ------------------------------------------------------------
    // Branches: player disabled; selected map busy; SelectMap(-1) fail; value >= 0x80; map loop
    // loaded 0, top-nibble mismatch, second-nibble mismatch, SelectMap fail, SelectMap success
    // with 24 track slots (null and non-null, control/previous bytes written); final clear.

    #[test]
    fn path_set_track_control_value_boundary() {
        v0_pair!(
            old_set_track_control,
            new_set_track_control,
            ssx3_ee::s14::f_003d0d70__generated,
            a_path_set_track_control_value
        );
        run(
            old_set_track_control,
            new_set_track_control,
            0x003d_0d70,
            120,
            &|c, r, seed| {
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
                let mask =
                    [0x1000_0000u32, 0x0100_0000, 0x1100_0000, 0x1200_0000][(seed % 4) as usize];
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
            },
        );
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
            ssx3_ee::s14::f_003d4b00__generated,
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
