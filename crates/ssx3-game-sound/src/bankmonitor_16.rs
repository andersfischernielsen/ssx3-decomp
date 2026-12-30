//! `bankmonitor_16` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-16`): the music
//! player's loop-bank idle callback and sed-value getter, the platform-track sound stop, the PATH
//! conditional-block skipper, the PATH status wrapper, event broadcast/count/append helpers, the
//! PATH event mark-bit setters, the PATH debug/nop/time leaves and wrappers, PATH shutdown and the
//! PATH track-stream/unload/map-callback wrappers.
//!
//! The music player, banks, platform tracks, PATH globals/maps and events stay in guest RAM at
//! their game addresses and layouts, through the named offsets below. Calls to every other
//! function stay `gcall`/`gcall_full` calls by address so the call logs match the generated bodies.
//!
//! `PATH_TrackGetStatus` takes the track's position from [`beat_pos`] as a value.
//!
//! `PATH_BroadcastEvent` builds the 16-byte event and the 16-byte queue header in a lent 0x20-byte
//! block at the old offsets (`header = +0x10`, `item = +0`); the typed code clears and fills both
//! and lends them to the legacy queue/copy helpers, as the accepted
//! bankmonitor_6 `PATH_TrackQueueNode` bridge does. `PATH_AddEventToMaps` and `PATH_BroadcastEvent`
//! keep the old whole 64-bit mask registers (`gcall_full`) because the callees and the map-flag
//! comparisons read the high word.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent broadcast event/header), the dead variadic argument spill of `PATH_DebugPrintf` /
//! `PATH_DebugStub` (it writes only into its own discarded stack frame), stale argument registers
//! for callees that ignore them, and the `v0` leftovers of void functions (`PATH_SkipCondBlock`,
//! `PATH_DebugPrintf`, `PATH_DebugStub`, `PATH_NopStub`, `PATH_SetEventMarkBit`,
//! `PATH_ClearEventMarkBits`, `PATH_TrackCallStream`, `PATH_SetMapCallbacks`). Kernel services:
//! none (the sound lock/unlock wrappers are still called by address).

use crate::abi::{ret, set_ret};
use crate::bankmonitor_17::beat_pos;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::pathfinder::{read_player, read_request, read_track, with_player, with_track};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SND_BANK_GET_HANDLE: u32 = 0x002b_9f88;
const SND_BANK_IS_IN_USE: u32 = 0x003b_65d0;
const PATH_SELECT_MAP: u32 = 0x003d_5450;
const PATH_FIND_TRACK: u32 = 0x003d_5290;
const PATH_TRACK_GET_STATUS: u32 = 0x003d_0cc8;
const PATHI_COPY_EVENT: u32 = 0x003d_2068;
const PATH_ADD_EVENT_TO_MAPS: u32 = 0x003d_1f80;
const PATH_PLAT_GET_TIME_MS: u32 = 0x002a_f370;
const PATH_PLAT_SET_TRACK_FILE: u32 = 0x002a_e768;
const PATH_PLAT_REMOVE_BANK: u32 = 0x002a_e328;
const PATH_NOP_STUB: u32 = 0x003d_16c8;
const PATH_GET_TIME_VALUE: u32 = 0x003d_16d0;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `MusicPlayer`: current song (`+0x408`), active flag (`+0x418`); its `+0` holder's `+0` bank
/// manager whose `+0xacc` word is the bank table; a song's loop index (`+0x34`) and loops-active
/// word (`+0x4c`); a bank-table record is `0x60` bytes with its state word at `+0`.
const MP_SONG: u32 = 0x408;
const MP_ACTIVE: u32 = 0x418;
const SONG_LOOP_INDEX: u32 = 0x34;
const SONG_LOOPS_ACTIVE: u32 = 0x4c;
const BANK_TABLE: u32 = 0xacc;
const BANK_RECORD_SIZE: u32 = 0x60;

/// Platform track table (30 slots of 4-byte pointers to `PathPlayer`s) and the player fields the
/// fixtures write: the bank flag (`+0x64`), dirty flag (`+0x65`), request table (`+0x6c`, the
/// first request's handle at `+4`) and stream handle (`+0`).
const PLAT_TRACKS: u32 = 0x004d_3e98;
#[cfg(test)]
const TRACK_SOUND_FLAG: u32 = 0x64;
#[cfg(test)]
const TRACK_STOPPED: u32 = 0x65;
#[cfg(test)]
const TRACK_SOUND: u32 = 0x6c;
#[cfg(test)]
const TRACK_STREAM: u32 = 0x0;

/// PATH global state: started byte, selected map id, selected map pointer, current time value.
const PATH_STARTED: u32 = 0x0044_f42c;
const PATH_SELECTED_ID: u32 = 0x0044_f430;
const PATH_SELECTED_MAP: u32 = 0x0044_f420;
const PATH_TICK: u32 = 0x0044_f438;
const PATH_TIME_VALUE: u32 = 0x0044_f43c;

/// PATH event map table: four maps of `0x928` bytes, flags at `+0x30`, loaded flag at `+0x34`,
/// event definition table pointer at `+0x40`, base definition pointer at `+0x34`, queue list at
/// `+0xdc` (16 pointers), group/player mask at `+0x30`, and event count at `+0x91c`.
const PATH_MAPS: u32 = 0x0051_7610;
const PATH_MAP_SIZE: u32 = 0x928;
const MAP_LEAD_MS: u32 = 0xc;
const MAP_FLAGS: u32 = 0x30;
const MAP_LOADED: u32 = 0x34;
const MAP_TABLE: u32 = 0x40;
const MAP_QUEUES: u32 = 0xdc;
const MAP_COUNT: u32 = 0x91c;
const EVENT_DEF_MARK: u32 = 0x0c;
const EVENT_MARK_BIT: u32 = 0x2000_0000;
const EVENT_DONE_BIT: u32 = 0x0400_0000;

/// `PATH_SkipCondBlock` record fields (16-byte records): flags word at `+8`, type byte at `+9`;
/// conditional type is 1; the block markers live in `flags & 0x300000` (enter `0x100000`,
/// leave/pop `0x200000` or `0x300000`).
const REC_FLAGS: u32 = 0x8;
const REC_TYPE: u32 = 0x9;
const REC_SIZE: u32 = 0x10;
const COND_TYPE: u64 = 1;
const BLOCK_MASK: u64 = 0x30_0000;
const BLOCK_ENTER: u64 = 0x10_0000;
const BLOCK_POP: u64 = 0x20_0000;
const BLOCK_BOTH: u64 = 0x30_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `gcall` with whole 64-bit argument registers and the callee's whole 64-bit `v0` preserved.
fn gcall_full(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    Ok(icall(c, f, &Args::whole_zeroed(a, 4))?.v0)
}

// --- Music player / song leaves. ---------------------------------------------------------------

/// `void MusicPlayer_LoopBankIdleCallback(MusicPlayer* p)` (0x2b47c0): under the sound lock, check
/// the bank-table state word (`bankman->table + song->+0x34 * 0x60`) of the current song. When it
/// is 1, ask the bank manager for the bank handle and whether it is in use; an unused bank is
/// idle. Unless the bank is idle, clear the song's loops-active word at `+0x4c`. Returns 0 when
/// idle and 1 when it cleared the word (the old body's final v0).
pub fn music_player_loop_bank_idle_callback(c: &mut Cpu, this: u32) -> R<u32> {
    let holder = rd32(c, this);
    let song = rd32(c, this.wrapping_add(MP_SONG));
    let loop_index = rd32(c, song.wrapping_add(SONG_LOOP_INDEX));
    let bank_manager = rd32(c, holder);

    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;

    let table = rd32(c, bank_manager.wrapping_add(BANK_TABLE));
    let state = rd32(
        c,
        table.wrapping_add(loop_index.wrapping_mul(BANK_RECORD_SIZE)),
    );
    let mut idle = false;
    if state == 1 {
        let handle = gcall_full(c, SND_BANK_GET_HANDLE, &[sx(bank_manager), sx(loop_index)])?;
        gcall_full(c, SND_BANK_IS_IN_USE, &[handle])?;
        let in_use = c.g[V0][0];
        idle = (in_use ^ 1) < 1;
    }
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    if idle {
        Ok(0)
    } else {
        let song = rd32(c, this.wrapping_add(MP_SONG));
        wr32(c, song.wrapping_add(SONG_LOOPS_ACTIVE), 0);
        Ok(1)
    }
}

/// `int MusicPlayer_GetSedValue(MusicPlayer* p)` (0x2b48c8): -1 when the player is inactive or
/// has no song; otherwise the song instance's sed value (`SongInstance_GetSedValue`).
pub fn music_player_get_sed_value(c: &mut Cpu, this: u32) -> R<i32> {
    if rd32(c, this.wrapping_add(MP_ACTIVE)) == 0 {
        return Ok(-1);
    }
    let song = rd32(c, this.wrapping_add(MP_SONG));
    if song == 0 {
        return Ok(-1);
    }
    let v = crate::bankmonitor_3::call_song_instance_get_sed_value(c, song)?;
    Ok(v as i32)
}

// --- Platform track sound stop. ----------------------------------------------------------------

/// `int PATH_PlatStopTrackSound(int idx)` (0x2af838): under the sound lock, stop the platform
/// track's sound handle when its `+0x64` flag is set, otherwise its stream handle; then mark the
/// track stopped (`+0x65 = 1`). Returns 0.
pub fn path_plat_stop_track_sound(c: &mut Cpu, index: u32) -> R<i32> {
    let slot = PLAT_TRACKS.wrapping_add(index.wrapping_shl(2));
    let track = rd32(c, slot);
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    if read_player(c, track, |p| p.is_bank) != 0 {
        let sound = read_player(c, track, |p| p.requests);
        let handle = read_request(c, sound, |r| r.handle);
        ssx3_game_sys::snd_handles::call_stop(c, handle)?;
    } else {
        let stream = read_player(c, track, |p| p.handle);
        ssx3_game_sys::sndstrm::call_adapt_stop(c, stream)?;
    }
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    with_player(c, track, |p| p.dirty = 1);
    Ok(0)
}

// --- PATH conditional block skipper. -----------------------------------------------------------

/// `void PATH_SkipCondBlock(PATHAction* a, int n, PATHAction* end)` (0x3d0b78): walk 16-byte
/// action records from `a+0x10` up to `end`, tracking conditional nesting in `a3` and `n`; sets
/// the done bit (`0x4000000`) on a record whenever `n <= 0` on the way out.
pub fn path_skip_cond_block(c: &mut Cpu, a: u64, n: u64, end: u64) {
    let mut a0 = sx((a as u32).wrapping_add(REC_SIZE));
    let mut a1 = n;
    let a2 = end;
    let mut a3: u64 = 0;
    if a2 < a0 || (a1 as i64) < 0 {
        return;
    }
    let mut ty = c.lbu((a0 as u32).wrapping_add(REC_TYPE)) as u64;
    loop {
        if ty == COND_TYPE {
            let flags = c.lw((a0 as u32).wrapping_add(REC_FLAGS)) & BLOCK_MASK;
            if flags == BLOCK_ENTER {
                a3 = sx((a3 as u32).wrapping_add(1));
            } else if flags == BLOCK_POP || flags == BLOCK_BOTH {
                let before = a3;
                let positive = (0i64 < before as i64) as u64;
                a3 = sx((before as u32).wrapping_sub(1));
                if positive == 0 {
                    a1 = sx((a1 as u32).wrapping_sub(1));
                }
            }
        }
        if (a1 as i64) > 0 {
            a0 = sx((a0 as u32).wrapping_add(REC_SIZE));
        } else {
            let flags = c.lw((a0 as u32).wrapping_add(REC_FLAGS)) as u32;
            c.sw(
                (a0 as u32).wrapping_add(REC_FLAGS),
                (flags | EVENT_DONE_BIT) as u64,
            );
            a0 = sx((a0 as u32).wrapping_add(REC_SIZE));
        }
        if a2 < a0 {
            break;
        }
        if (a1 as i64) < 0 {
            break;
        }
        ty = c.lbu((a0 as u32).wrapping_add(REC_TYPE)) as u64;
        if event_due(c) {
            deliver_event_here(c, 0x003d_0ba8);
        }
    }
}

// --- PATH status wrapper. ----------------------------------------------------------------------

/// `int PATH_GetTrackStatus(int id)` (0x3d0ca0): the status of the track `PATH_FindTrack(id)`
/// finds, from `PATH_TrackGetStatus(track)`.
pub fn path_get_track_status(c: &mut Cpu, id: u64) -> R<i32> {
    let track = gcall_full(c, PATH_FIND_TRACK, &[id])?;
    let status = gcall_full(c, PATH_TRACK_GET_STATUS, &[track])?;
    Ok(status as i32)
}

/// A PATH track (`PathTrack`): the fields the fixture writes. `stop_at` is the tick to start at
/// (or 0), `word100` the status the track keeps.
#[cfg(test)]
const PT_LEAD_MS: u32 = 0x24;
#[cfg(test)]
const PT_NODE: u32 = 0x36;
#[cfg(test)]
const PT_START_TICK: u32 = 0x4c;

const STATUS_NO_TRACK: i32 = 1;
const STATUS_IDLE: u32 = 2;
const STATUS_WAITING: u32 = 3;
const STATUS_DUE: u32 = 4;
const STATUS_ENDING: u32 = 5;
const STATUS_PLAYING: u32 = 7;

/// `int PATH_TrackGetStatus(PATHTrack* track)` (0x3d0cc8): what `track` is doing, which it also
/// keeps in the track: waiting for its start tick, due to start, idle, playing a node, or so near
/// the node's end that the next one must be queued. A track whose position is not known plays.
pub fn path_track_get_status(c: &mut Cpu, track: u32) -> R<i32> {
    if track == 0 {
        return Ok(STATUS_NO_TRACK);
    }
    let set = |c: &mut Cpu, status: u32| with_track(c, track, |t| t.word100 = status);
    let start = read_track(c, track, |t| t.stop_at);
    set(c, STATUS_IDLE);
    if start != 0 {
        let waits = rd32(c, PATH_TICK) < start;
        set(c, if waits { STATUS_WAITING } else { STATUS_DUE });
    } else if read_track(c, track, |t| t.node) >= 0 {
        set(c, STATUS_PLAYING);
        let position = beat_pos(c, track)?;
        if position.beat >= 0 {
            let lead = read_track(c, track, |t| t.lead);
            let map = rd32(c, PATH_SELECTED_MAP);
            let lead = lead.wrapping_add(rd32(c, map.wrapping_add(MAP_LEAD_MS)));
            if lead >= position.remaining_ms {
                set(c, STATUS_ENDING);
            }
        }
    }
    Ok(read_track(c, track, |t| t.word100) as i32)
}

// --- PATH event broadcast and map lists. -------------------------------------------------------

/// `int PATH_BroadcastEvent(uint mask, int val)` (0x3d0ed0): when the path layer is started, no
/// map is selected and `PATH_SelectMap(-1)` succeeds, queue an event (mask, val) and add it to
/// every loaded map whose flags match `mask`; clear the selection and return 0. Returns -18 when
/// the gate fails.
pub fn path_broadcast_event(c: &mut Cpu, mask: u64, val: u64) -> R<i32> {
    if c.lbu(PATH_STARTED) == 0 {
        return Ok(-18);
    }
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return Ok(-18);
    }
    let selected = gcall_full(c, PATH_SELECT_MAP, &[u64::MAX])?;
    if selected == 0 {
        return Ok(-18);
    }
    // The event and the queue header are lent (item at `+0`, header at `+0x10`): the queue and
    // copy helpers receive their addresses.
    lend(c, 0x20, |c, frame| -> R<i32> {
        let header = frame.wrapping_add(0x10);
        ssx3_game_libc::mem::call_memset(c, header, 0, 0x10)?;
        ssx3_game_libc::mem::call_memset(c, frame, 0, 0x10)?;
        c.sb(frame.wrapping_add(9), 4);
        c.sb(frame.wrapping_add(0xe), 0xff);
        c.sh(frame.wrapping_add(0xc), val);
        c.sw(frame, mask);
        c.sb(frame.wrapping_add(8), 0xff);
        crate::path_events::call_append_event(c, header, frame)?;

        let mut i: u64 = 0;
        let mut slot: u32 = PATH_MAPS.wrapping_add(MAP_FLAGS);
        loop {
            if rd32(c, slot.wrapping_add(4)) != 0 {
                let flags = c.lw(slot);
                let high = (flags & 0xffff_ffff_f000_0000) & mask;
                if high != 0 {
                    let low = (flags & 0x0f00_0000) & mask;
                    if low != 0 {
                        let index = sx(i as u32) & 0xff;
                        let ok = crate::path_events::call_select_map(c, index as u32)?;
                        if ok != 0 {
                            let ev = gcall_full(c, PATHI_COPY_EVENT, &[sx(header)])?;
                            gcall_full(c, PATH_ADD_EVENT_TO_MAPS, &[mask, ev])?;
                        }
                    }
                }
            }
            i = sx((i as u32).wrapping_add(1));
            slot = slot.wrapping_add(PATH_MAP_SIZE);
            if i < 4 {
                if event_due(c) {
                    deliver_event_here(c, 0x003d_0f98);
                }
            } else {
                wr32(c, PATH_SELECTED_ID, 0);
                wr32(c, PATH_SELECTED_MAP, 0);
                return Ok(0);
            }
        }
    })
}

/// `int PATH_CountEvents(int mask)` (0x3d1a88): -18 unless the path layer is started, no map is
/// selected and `PATH_SelectMap(-1)` succeeds; otherwise the number of non-empty queue entries of
/// the selected player path in the first loaded map whose flags match `mask & 0x0f000000` (after
/// clearing the selection).
pub fn path_count_events(c: &mut Cpu, mask: u64) -> R<i32> {
    if c.lbu(PATH_STARTED) == 0 {
        return Ok(-18);
    }
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return Ok(-18);
    }
    if crate::path_events::call_select_map(c, u32::MAX)? == 0 {
        return Ok(-18);
    }
    let group = mask & 0x0f00_0000;
    let mut count: u64 = 0;
    let mut i: u64 = 0;
    let mut slot: u32 = PATH_MAPS.wrapping_add(MAP_FLAGS);
    loop {
        if rd32(c, slot.wrapping_add(4)) != 0 && ((rd32(c, slot) as u64) & group) != 0 {
            let selected = crate::path_events::call_select_map(c, (i as u32) & 0xff)?;
            if selected != 0 {
                let map = rd32(c, PATH_SELECTED_MAP);
                let mut p = map.wrapping_add(MAP_QUEUES);
                let mut j: u64 = 0xf;
                loop {
                    let head = rd32(c, p);
                    p = p.wrapping_add(4);
                    if head != 0 {
                        count = sx((count as u32).wrapping_add(1));
                    }
                    j = sx((j as u32).wrapping_sub(1));
                    if (j as i64) >= 0 {
                        if event_due(c) {
                            deliver_event_here(c, 0x003d_1b40);
                        }
                    } else {
                        break;
                    }
                }
                wr32(c, PATH_SELECTED_ID, 0);
                wr32(c, PATH_SELECTED_MAP, 0);
                return Ok(count as u32 as i32);
            }
        }
        i = sx((i as u32).wrapping_add(1));
        slot = slot.wrapping_add(PATH_MAP_SIZE);
        if (i as i64) < 4 {
            if event_due(c) {
                deliver_event_here(c, 0x003d_1b08);
            }
        } else {
            wr32(c, PATH_SELECTED_ID, 0);
            wr32(c, PATH_SELECTED_MAP, 0);
            return Ok(count as u32 as i32);
        }
    }
}

/// `int PATH_AddEventToMaps(int mask, PathEvent* ev)` (0x3d1f80): stamp `ev`'s `+0` and `+8`
/// words with the platform time and append it to every loaded map whose flags contain all of
/// `mask`'s top byte (the old 64-bit mask compare); returns 0 when added, -8 when no map matched,
/// -13 when a matching map's 16-slot list is full.
pub fn path_add_event_to_maps(c: &mut Cpu, mask: u64, ev: u32) -> R<i32> {
    let filtered = mask & 0xffff_ffff_ff00_0000;
    let mut result: u64 = u64::MAX - 7;
    let mut i: u64 = 0;
    let mut slot: u32 = PATH_MAPS.wrapping_add(MAP_COUNT);
    let mut offset: u32 = 0;
    loop {
        let loaded = rd32(c, slot.wrapping_sub(0x8e8));
        if loaded != 0 {
            let flags = c.lw(slot.wrapping_sub(0x8ec));
            if (flags & filtered) == filtered {
                let count = c.lw(slot);
                if (count as i64) >= 16 {
                    return Ok(-13);
                }
                result = 0;
                let now = gcall_full(c, PATH_PLAT_GET_TIME_MS, &[mask])? as u32;
                let count32 = count as u32;
                let index = count32.wrapping_shl(2);
                wr32(c, ev, now);
                let at = sx(index
                    .wrapping_add(offset)
                    .wrapping_add(PATH_MAPS.wrapping_add(MAP_QUEUES)));
                wr32(c, ev.wrapping_add(8), now);
                let next = sx(count32.wrapping_add(1));
                c.sw(at as u32, ev as u64);
                wr32(c, slot, next as u32);
            }
        }
        i = sx((i as u32).wrapping_add(1));
        slot = slot.wrapping_add(PATH_MAP_SIZE);
        offset = offset.wrapping_add(PATH_MAP_SIZE);
        if (i as i64) < 4 {
            if event_due(c) {
                deliver_event_here(c, 0x003d_1fd0);
            }
        } else {
            return Ok(result as i32);
        }
    }
}

/// `void PATH_SetEventMarkBit(PathEvent* ev, int disable)` (0x3d21c0): set or clear bit 29 of the
/// event definition word of the current map's `+0x34` definition table, indexed by the halfword
/// table at `+0x40 + (ev->+0xc byte) * 2`, to `disable & 1`.
pub fn path_set_event_mark_bit(c: &mut Cpu, ev: u32, disable: u64) {
    let map = rd32(c, PATH_SELECTED_MAP);
    let index = c.lbu(ev.wrapping_add(0xc)) as u32;
    let table = rd32(c, map.wrapping_add(MAP_TABLE));
    let base = rd32(c, map.wrapping_add(MAP_LOADED));
    let entry = table.wrapping_add(index.wrapping_shl(1));
    let offset = (c.lh(entry) as i16 as i32).wrapping_shl(2) as u32;
    let def = sx(base.wrapping_add(offset));
    let bit = disable & 1;
    if def != 0 {
        let at = (def as u32).wrapping_add(EVENT_DEF_MARK);
        let word = (c.lw(at) as u32) & !EVENT_MARK_BIT;
        c.sw(at, (word | ((bit as u32) << 29)) as u64);
    }
}

/// `void PATH_ClearEventMarkBits(u32 mask)` (0x3d2218): clear bit 29 of the definition word of
/// every event slot of the current map's `+0x34` base / `+0x40` table (the count is the byte at
/// base `+0xf`; a null definition entry is skipped).
pub fn path_clear_event_mark_bits(c: &mut Cpu, _mask: u32) {
    let map = rd32(c, PATH_SELECTED_MAP);
    let base = rd32(c, map.wrapping_add(MAP_LOADED));
    let count = c.lbu(base.wrapping_add(0xf));
    if count == 0 {
        return;
    }
    let mut table = rd32(c, map.wrapping_add(MAP_TABLE));
    let mut i: u64 = 0;
    loop {
        let base_now = rd32(c, map.wrapping_add(MAP_LOADED));
        let index = (i as u32).wrapping_shl(1);
        let offset = (c.lh(table.wrapping_add(index)) as i16 as i32).wrapping_shl(2) as u32;
        let def = sx(base_now.wrapping_add(offset));
        if def != 0 {
            let at = (def as u32).wrapping_add(EVENT_DEF_MARK);
            let word = (c.lw(at) as u32) & !EVENT_MARK_BIT;
            c.sw(at, word as u64);
        }
        let base_for_count = rd32(c, map.wrapping_add(MAP_LOADED));
        i = sx((i as u32).wrapping_add(1));
        let n = c.lbu(base_for_count.wrapping_add(0xf));
        if (i as i64) < (n as i64) {
            table = rd32(c, map.wrapping_add(MAP_TABLE));
            if event_due(c) {
                deliver_event_here(c, 0x003d_2240);
            }
        } else {
            return;
        }
    }
}

// --- PATH debug/no-op/time leaves and wrappers. ------------------------------------------------

/// `void PATH_DebugPrintf(...)` (0x3d1658): only spills its variadic arguments into a discarded
/// stack frame and returns.
pub fn path_debug_printf(_c: &mut Cpu) {}

/// `void PATH_DebugStub(...)` (0x3d1690): the same discarded variadic spill as `PATH_DebugPrintf`.
pub fn path_debug_stub(_c: &mut Cpu) {}

/// `void PATH_NopStub(void)` (0x3d16c8): returns at once.
pub fn path_nop_stub(_c: &mut Cpu) {}

/// `int PATH_GetTimeValue(void)` (0x3d16d0): the time value global at `0x44f43c`.
pub fn path_get_time_value(c: &mut Cpu) -> i32 {
    c.lw(PATH_TIME_VALUE) as i32
}

/// `void PATH_NopStub_Wrapper(void)` (0x3d2fa0): forwards its registers to `PATH_NopStub`.
pub fn path_nop_stub_wrapper(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    let _ = gcall_full(c, PATH_NOP_STUB, &[a0, a1, a2, a3])?;
    Ok(())
}

/// `int PATH_GetTimeValue_Wrapper(void)` (0x3d2fc0): forwards its registers to
/// `PATH_GetTimeValue` and returns its value.
pub fn path_get_time_value_wrapper(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    let _ = gcall_full(c, PATH_GET_TIME_VALUE, &[a0, a1, a2, a3])?;
    Ok(())
}

/// `void PATH_Shutdown(void)` (0x3d2fe0): stop every track (`PATH_StopTracks(-1)`), clear the
/// started flag and the selected map id; leaves 0 in `v0`.
pub fn path_shutdown(c: &mut Cpu) -> R<()> {
    crate::bankmonitor_13::call_path_stop_tracks(c, u32::MAX)?;
    c.sb(PATH_STARTED, 0);
    wr32(c, PATH_SELECTED_ID, 0);
    Ok(())
}

/// `void PATH_TrackCallStream(int track, int a1, int a2)` (0x3d30a8): when started with no map
/// selected and `PATH_SelectMap(-1)` succeeds, find the track and hand its stream (`+0x54`, or
/// -8 when the track is missing) and `a1`, `a2` to `PATH_PlatSetTrackFile`, then clear the
/// selection.
pub fn path_track_call_stream(c: &mut Cpu, track: u64, a1: u64, a2: u64) -> R<()> {
    if c.lbu(PATH_STARTED) == 0 {
        return Ok(());
    }
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return Ok(());
    }
    if gcall_full(c, PATH_SELECT_MAP, &[u64::MAX])? == 0 {
        return Ok(());
    }
    let found = gcall_full(c, PATH_FIND_TRACK, &[track])?;
    let stream = if found == 0 {
        sx(0xffff_fff8)
    } else {
        c.lw((found as u32).wrapping_add(0x54))
    };
    gcall_full(c, PATH_PLAT_SET_TRACK_FILE, &[stream, a1, a2])?;
    wr32(c, PATH_SELECTED_ID, 0);
    wr32(c, PATH_SELECTED_MAP, 0);
    Ok(())
}

/// `int PATH_TrackUnloadBank(int track, int bank)` (0x3d3140): when started with no map selected
/// and `PATH_SelectMap(-1)` succeeds, find the track and unload its stream's bank with
/// `PATH_PlatRemoveBank(stream, bank)` (0 when the track is missing); clear the selection.
/// Returns -18 when the gate fails.
pub fn path_track_unload_bank(c: &mut Cpu, track: u64, bank: u64) -> R<i32> {
    if c.lbu(PATH_STARTED) == 0 {
        return Ok(-18);
    }
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return Ok(-18);
    }
    if gcall_full(c, PATH_SELECT_MAP, &[u64::MAX])? == 0 {
        return Ok(-18);
    }
    let found = gcall_full(c, PATH_FIND_TRACK, &[track])?;
    let mut result: u64 = 0;
    if found != 0 {
        let stream = c.lw((found as u32).wrapping_add(0x54));
        result = gcall_full(c, PATH_PLAT_REMOVE_BANK, &[stream, bank])?;
    }
    wr32(c, PATH_SELECTED_ID, 0);
    wr32(c, PATH_SELECTED_MAP, 0);
    Ok(result as i32)
}

/// `void PATH_SetMapCallbacks(int mask, int a1, int a2)` (0x3d31e8): when started with no map
/// selected and `PATH_SelectMap(-1)` succeeds, give every loaded map whose flags match `mask`'s
/// group nibble the two callback words (`+0x0c = a1`, `+0x10 = a2`), then clear the selection.
pub fn path_set_map_callbacks(c: &mut Cpu, mask: u32, a1: u32, a2: u32) -> R<()> {
    if c.lbu(PATH_STARTED) == 0 {
        return Ok(());
    }
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return Ok(());
    }
    if gcall_full(c, PATH_SELECT_MAP, &[u64::MAX])? == 0 {
        return Ok(());
    }
    let group = mask & 0x0f00_0000;
    let mut p: u32 = PATH_MAPS.wrapping_add(0x10);
    let mut n: i64 = 3;
    loop {
        let loaded = rd32(c, p.wrapping_add(0x24));
        n = ((n as u32).wrapping_sub(1)) as i32 as i64;
        if loaded != 0 {
            let flags = rd32(c, p.wrapping_add(0x20));
            if (flags & group) != 0 {
                wr32(c, p.wrapping_sub(4), a1);
                wr32(c, p, a2);
            }
        }
        if n >= 0 {
            p = p.wrapping_add(PATH_MAP_SIZE);
            if event_due(c) {
                deliver_event_here(c, 0x003d_3250);
            }
        } else {
            wr32(c, PATH_SELECTED_ID, 0);
            wr32(c, PATH_SELECTED_MAP, 0);
            return Ok(());
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_value(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_music_player_loop_bank_idle_callback(c: &mut Cpu) {
    adapt(c, e_music_player_loop_bank_idle_callback)
}

fn e_music_player_loop_bank_idle_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_loop_bank_idle_callback(c, a.w(0))?))
}

fn a_music_player_get_sed_value(c: &mut Cpu) {
    adapt(c, e_music_player_get_sed_value)
}

fn e_music_player_get_sed_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_get_sed_value(c, a.w(0))? as u32))
}

fn a_path_plat_stop_track_sound(c: &mut Cpu) {
    adapt(c, e_path_plat_stop_track_sound)
}

fn e_path_plat_stop_track_sound(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_plat_stop_track_sound(c, a.w(0))? as u32))
}

fn a_path_skip_cond_block(c: &mut Cpu) {
    adapt(c, e_path_skip_cond_block)
}

fn e_path_skip_cond_block(c: &mut Cpu, a: &Args) -> Done {
    path_skip_cond_block(c, a.d(0), a.d(1), a.d(2));
    Ok(Out::VOID)
}

fn a_path_get_track_status(c: &mut Cpu) {
    adapt(c, e_path_get_track_status)
}

fn e_path_get_track_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_get_track_status(c, a.d(0))? as u32))
}

fn a_path_track_get_status(c: &mut Cpu) {
    adapt(c, e_path_track_get_status)
}

fn e_path_track_get_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_track_get_status(c, a.w(0))? as u32))
}

fn a_path_broadcast_event(c: &mut Cpu) {
    adapt(c, e_path_broadcast_event)
}

fn e_path_broadcast_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_broadcast_event(c, a.d(0), a.d(1))? as u32))
}

fn a_path_debug_printf(c: &mut Cpu) {
    adapt(c, e_path_debug_printf)
}

fn e_path_debug_printf(c: &mut Cpu, _: &Args) -> Done {
    path_debug_printf(c);
    Ok(Out::VOID)
}

fn a_path_debug_stub(c: &mut Cpu) {
    adapt(c, e_path_debug_stub)
}

fn e_path_debug_stub(c: &mut Cpu, _: &Args) -> Done {
    path_debug_stub(c);
    Ok(Out::VOID)
}

fn a_path_nop_stub(c: &mut Cpu) {
    adapt(c, e_path_nop_stub)
}

fn e_path_nop_stub(c: &mut Cpu, _: &Args) -> Done {
    path_nop_stub(c);
    Ok(Out::VOID)
}

fn a_path_get_time_value(c: &mut Cpu) {
    adapt(c, e_path_get_time_value)
}

fn e_path_get_time_value(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(path_get_time_value(c) as u32))
}

fn a_path_count_events(c: &mut Cpu) {
    adapt(c, e_path_count_events)
}

fn e_path_count_events(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_count_events(c, a.d(0))? as u32))
}

fn a_path_add_event_to_maps(c: &mut Cpu) {
    adapt(c, e_path_add_event_to_maps)
}

fn e_path_add_event_to_maps(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_add_event_to_maps(c, a.d(0), a.w(1))? as u32))
}

fn a_path_set_event_mark_bit(c: &mut Cpu) {
    adapt(c, e_path_set_event_mark_bit)
}

fn e_path_set_event_mark_bit(c: &mut Cpu, a: &Args) -> Done {
    path_set_event_mark_bit(c, a.w(0), a.d(1));
    Ok(Out::VOID)
}

fn a_path_clear_event_mark_bits(c: &mut Cpu) {
    adapt(c, e_path_clear_event_mark_bits)
}

fn e_path_clear_event_mark_bits(c: &mut Cpu, a: &Args) -> Done {
    path_clear_event_mark_bits(c, a.w(0));
    Ok(Out::VOID)
}

fn a_path_nop_stub_wrapper(c: &mut Cpu) {
    adapt(c, e_path_nop_stub_wrapper)
}

fn e_path_nop_stub_wrapper(c: &mut Cpu, a: &Args) -> Done {
    path_nop_stub_wrapper(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_path_get_time_value_wrapper(c: &mut Cpu) {
    adapt(c, e_path_get_time_value_wrapper)
}

fn e_path_get_time_value_wrapper(c: &mut Cpu, a: &Args) -> Done {
    path_get_time_value_wrapper(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_path_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if path_shutdown(c).is_ok() {
        set_ret(c, 0);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_path_track_call_stream(c: &mut Cpu) {
    adapt(c, e_path_track_call_stream)
}

fn e_path_track_call_stream(c: &mut Cpu, a: &Args) -> Done {
    path_track_call_stream(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_path_track_unload_bank(c: &mut Cpu) {
    adapt(c, e_path_track_unload_bank)
}

fn e_path_track_unload_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_track_unload_bank(c, a.d(0), a.d(1))? as u32))
}

fn a_path_set_map_callbacks(c: &mut Cpu) {
    adapt(c, e_path_set_map_callbacks)
}

fn e_path_set_map_callbacks(c: &mut Cpu, a: &Args) -> Done {
    path_set_map_callbacks(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// PATH_PlatStopTrackSound called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_stop_track_sound(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002af838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_stop_track_sound)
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
        let r = path_plat_stop_track_sound(c, x0);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_SkipCondBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_skip_cond_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d0b78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_skip_cond_block)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        path_skip_cond_block(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackGetStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_get_status(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d0cc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_get_status)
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
        let r = path_track_get_status(c, x0);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_AddEventToMaps called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_add_event_to_maps(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d1f80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_add_event_to_maps)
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
        let r = path_add_event_to_maps(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_SetEventMarkBit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_set_event_mark_bit(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d21c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_set_event_mark_bit)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        path_set_event_mark_bit(c, x0, ssx3_ee_rt::cpu::sx(x1));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_ClearEventMarkBits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_clear_event_mark_bits(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d2218;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_clear_event_mark_bits)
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
        path_clear_event_mark_bits(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_DebugPrintf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_debug_printf(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d1658;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_debug_printf)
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
        path_debug_printf(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackUnloadBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_unload_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d3140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_unload_bank)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let r = path_track_unload_bank(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_47c0,
        a_music_player_loop_bank_idle_callback,
        "MusicPlayer_LoopBankIdleCallback",
    ),
    (
        0x002b_48c8,
        a_music_player_get_sed_value,
        "MusicPlayer_GetSedValue",
    ),
    (
        0x002a_f838,
        a_path_plat_stop_track_sound,
        "PATH_PlatStopTrackSound",
    ),
    (0x003d_0b78, a_path_skip_cond_block, "PATH_SkipCondBlock"),
    (0x003d_0cc8, a_path_track_get_status, "PATH_TrackGetStatus"),
    (0x003d_0ca0, a_path_get_track_status, "PATH_GetTrackStatus"),
    (0x003d_0ed0, a_path_broadcast_event, "PATH_BroadcastEvent"),
    (0x003d_1658, a_path_debug_printf, "PATH_DebugPrintf"),
    (0x003d_1690, a_path_debug_stub, "PATH_DebugStub"),
    (0x003d_16c8, a_path_nop_stub, "PATH_NopStub"),
    (0x003d_16d0, a_path_get_time_value, "PATH_GetTimeValue"),
    (0x003d_1a88, a_path_count_events, "PATH_CountEvents"),
    (0x003d_1f80, a_path_add_event_to_maps, "PATH_AddEventToMaps"),
    (
        0x003d_21c0,
        a_path_set_event_mark_bit,
        "PATH_SetEventMarkBit",
    ),
    (
        0x003d_2218,
        a_path_clear_event_mark_bits,
        "PATH_ClearEventMarkBits",
    ),
    (0x003d_2fa0, a_path_nop_stub_wrapper, "PATH_NopStub_Wrapper"),
    (
        0x003d_2fc0,
        a_path_get_time_value_wrapper,
        "PATH_GetTimeValue_Wrapper",
    ),
    (0x003d_2fe0, a_path_shutdown, "PATH_Shutdown"),
    (
        0x003d_30a8,
        a_path_track_call_stream,
        "PATH_TrackCallStream",
    ),
    (
        0x003d_3140,
        a_path_track_unload_bank,
        "PATH_TrackUnloadBank",
    ),
    (
        0x003d_31e8,
        a_path_set_map_callbacks,
        "PATH_SetMapCallbacks",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use crate::driver_fakes::{self, LOCK, Row, Script, UNLOCK};
    use crate::path_fakes::{self, TRACK};
    use ssx3_ee_rt::cpu::reg::{A0, V0};

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv`).
    const GATE: u32 = DATA + 0x2280;
    const MAGIC: u32 = 0x5e20_0019;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;

    // Script words for the gated fakes.
    const F_SEL_NEG: u32 = CFG + 0x00;
    const F_SEL_MAPS: u32 = CFG + 0x10;
    const F_SEL_MAP_PTR: u32 = CFG + 0x20;
    const F_FIND_TRACK: u32 = CFG + 0x30;
    const F_GET_STATUS: u32 = CFG + 0x34;
    const F_SED: u32 = CFG + 0x38;
    const F_HANDLE: u32 = CFG + 0x3c;
    const F_INUSE: u32 = CFG + 0x40;
    const F_EV_COPY: u32 = CFG + 0x44;
    const F_TIME: u32 = CFG + 0x48;
    const F_REMOVE_BANK: u32 = CFG + 0x4c;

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

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! answer_fake {
        ($name:ident, $shard:ident, $gen:ident, $word:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let v = c.bus.read32($word);
                answer(c, v);
            }
        };
    }

    macro_rules! nil_fake {
        ($name:ident, $shard:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                answer(c, 0);
            }
        };
    }

    answer_fake!(fake_002b48b8, s08, f_002b48b8__generated, F_SED);
    answer_fake!(fake_002b9f88, s08, f_002b9f88__generated, F_HANDLE);
    answer_fake!(fake_003b65d0, s13, f_003b65d0__generated, F_INUSE);
    answer_fake!(fake_003d5290, s14, f_003d5290__generated, F_FIND_TRACK);
    answer_fake!(fake_003d0cc8, s14, f_003d0cc8__generated, F_GET_STATUS);
    answer_fake!(fake_003d2068, s14, f_003d2068__generated, F_EV_COPY);
    answer_fake!(fake_002af370, s08, f_002af370__generated, F_TIME);
    answer_fake!(fake_002ae328, s08, f_002ae328__generated, F_REMOVE_BANK);

    nil_fake!(fake_003b58a0, s13, f_003b58a0__generated);
    nil_fake!(fake_003b58d8, s13, f_003b58d8__generated);
    nil_fake!(fake_003b89e0, s13, f_003b89e0__generated);
    nil_fake!(fake_003b78f8, s13, f_003b78f8__generated);
    nil_fake!(fake_003d0b18, s14, f_003d0b18__generated);
    nil_fake!(fake_003d1f80, s14, f_003d1f80__generated);
    nil_fake!(fake_002ae768, s08, f_002ae768__generated);

    fn fake_003d5450(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0] as u32;
        let ans = if a0 == 0xffff_ffff {
            c.bus.read32(F_SEL_NEG)
        } else if a0 < 4 {
            let v = c.bus.read32(F_SEL_MAPS + 4 * a0);
            if v != 0 {
                let ptr = c.bus.read32(F_SEL_MAP_PTR + 4 * a0);
                c.bus.write32(PATH_SELECTED_MAP, ptr);
            }
            v
        } else {
            0xffff_ffff
        };
        answer(c, ans);
    }

    fn fake_00416210(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let dst = c.g[A0][0] as u32;
        let n = c.g[A2][0] as u32;
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), 0);
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_003d2a68(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        // Mutate the state after the call so the caller's clears must happen afterwards.
        c.bus.write8(PATH_STARTED, 1);
        c.bus.write32(PATH_SELECTED_ID, 1);
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002b_48b8, fake_002b48b8);
            hook(0x002b_9f88, fake_002b9f88);
            hook(0x003b_65d0, fake_003b65d0);
            hook(0x003d_5290, fake_003d5290);
            hook(0x003d_0cc8, fake_003d0cc8);
            hook(0x003d_2068, fake_003d2068);
            hook(0x002a_f370, fake_002af370);
            hook(0x002a_e328, fake_002ae328);
            hook(0x003b_58a0, fake_003b58a0);
            hook(0x003b_58d8, fake_003b58d8);
            hook(0x003b_89e0, fake_003b89e0);
            hook(0x003b_78f8, fake_003b78f8);
            hook(0x003d_0b18, fake_003d0b18);
            hook(0x003d_1f80, fake_003d1f80);
            hook(0x002a_e768, fake_002ae768);
            hook(0x003d_5450, fake_003d5450);
            hook(0x0041_6210, fake_00416210);
            hook(0x003d_2a68, fake_003d2a68);
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Harness helpers. ----------------------------------------------------------------------

    fn run_leaf(typed: fn(&mut Cpu), seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                put64(c, RESULT, 0);
                for i in 0..64u32 {
                    put32(c, CFG + 4 * i, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The comparison with every call coming back.
    fn run_whole(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| prepare(c, seed, entry, fix));
    }

    /// [`run_whole`], and again with one of the first seven faked calls not coming back.
    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run_whole(typed, entry, seeds, fix);
        let setup = |c: &mut Cpu, seed: u32| prepare(c, seed, entry, fix);
        let all = |_: &mut Cpu, _: &[u64; 7]| fakes::Map::Keep;
        fakes::boundary_mapped_unwinding(typed, 3 * seeds, 7, &setup, all, &[]);
    }

    /// A scrambled machine at `entry` with the fakes armed, then `fix`.
    fn prepare(c: &mut Cpu, seed: u32, entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        put64(c, RESULT, 0);
        for i in 0..64u32 {
            put32(c, CFG + 4 * i, 0);
        }
        fix(c, &mut r, seed);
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

    fn set_map(c: &mut Cpu, i: u32, loaded: bool, flags: u32) {
        let base = PATH_MAPS.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
        put32(c, base.wrapping_add(MAP_LOADED), if loaded { 1 } else { 0 });
        put32(c, base.wrapping_add(MAP_FLAGS), flags);
    }

    // --- 1. MusicPlayer_LoopBankIdleCallback. --------------------------------------------------
    // Branches: bank state word != 1 (not idle, clears loops); state 1 with the bank in use
    // (idle, keeps loops); state 1 with the bank not in use (clears loops). Result v0 0/1.

    v0_pair!(new_loop_bank_idle, a_music_player_loop_bank_idle_callback);

    #[test]
    fn music_player_loop_bank_idle_callback_boundary() {
        run_calls(new_loop_bank_idle, 0x002b_47c0, 100, &|c, r, seed| {
            let music = FIX + 0x1000;
            let holder = FIX + 0x1500;
            let bman = FIX + 0x1800;
            let song = FIX + 0x2400;
            let table = FIX + 0x3000;
            fill(c, r, music, 0x420 / 4);
            fill(c, r, song, 0x80 / 4);
            fill(c, r, bman, 0xad0 / 4);
            fill(c, r, table, 4 * BANK_RECORD_SIZE / 4);
            put32(c, music, holder);
            put32(c, holder, bman);
            put32(c, bman + BANK_TABLE, table);
            put32(c, music + MP_SONG, song);
            let index = pick(r, &[0, 1, 2, 3]);
            put32(c, song + SONG_LOOP_INDEX, index);
            let mode = seed % 5;
            let state = if mode == 0 {
                pick(r, &[0, 2, 3, 0x8000_0001])
            } else {
                1
            };
            put32(c, table + index * BANK_RECORD_SIZE, state);
            put32(c, F_HANDLE, r.next_u32());
            put32(
                c,
                F_INUSE,
                match mode {
                    1 | 2 => 1,
                    3 => pick(r, &[0, 2, 0xffff_ffff]),
                    _ => r.next_u32() & !1,
                },
            );
            c.g[A0][0] = sx(music);
        });
    }

    // --- 2. MusicPlayer_GetSedValue. -----------------------------------------------------------
    // Branches: inactive (-1); active without song (-1); active with song (callee's sed value).

    v0_pair!(new_get_sed, a_music_player_get_sed_value);

    #[test]
    fn music_player_get_sed_value_boundary() {
        run_calls(new_get_sed, 0x002b_48c8, 80, &|c, r, seed| {
            let music = FIX + 0x1000;
            let song = FIX + 0x1400;
            fill(c, r, music, 0x420 / 4);
            put32(c, music + MP_ACTIVE, if seed % 3 == 0 { 0 } else { 1 });
            put32(c, music + MP_SONG, if seed % 3 == 1 { 0 } else { song });
            put32(c, F_SED, r.next_u32());
            c.g[A0][0] = sx(music);
        });
    }

    // --- 3. PATH_PlatStopTrackSound. -----------------------------------------------------------
    // Branches: track sound flag set (SND_Stop on sound+4); clear (SNDSTRM_Stop on track+0);
    // slot index 0..3; always marks +0x65 = 1 and returns 0.

    v0_pair!(new_stop_track, a_path_plat_stop_track_sound);

    #[test]
    fn path_plat_stop_track_sound_boundary() {
        run_calls(new_stop_track, 0x002a_f838, 80, &|c, r, seed| {
            let track = FIX + 0x1000;
            let sound = FIX + 0x1400;
            fill(c, r, track, 0x80 / 4);
            fill(c, r, sound, 0x10 / 4);
            put8(c, track + TRACK_SOUND_FLAG, (seed % 2) as u8);
            put32(c, track + TRACK_STREAM, r.next_u32());
            put32(c, track + TRACK_SOUND, sound);
            put32(c, sound + 4, r.next_u32());
            let index = (seed % 4) as u32;
            put32(c, PLAT_TRACKS + 4 * index, track);
            put8(c, track + TRACK_STOPPED, (r.next_u32() & 0x7f) as u8);
            c.g[A0][0] = sx(index);
        });
    }

    // --- 4. PATH_SkipCondBlock. ----------------------------------------------------------------
    // Branches: end < a+0x10 early return; n < 0 early return; records with type != 1; type 1 with
    // flags&0x300000 enter/0/0x200000/0x300000; pop with a3 <= 0 (decrements n) and a3 > 0; back
    // edge n > 0 (no done bit) and n <= 0 (sets done bit); loop exit via end < a0 and via n < 0.

    #[test]
    fn path_skip_cond_block_boundary() {
        let new = a_path_skip_cond_block;
        run_leaf(new, 120, &|c, r, seed| {
            c.pc = 0x003d_0b78;
            let rec = FIX + 0x1000;
            fill(c, r, rec, 0x400 / 4);
            let mode = seed % 8;
            match mode {
                0 => {
                    // end < a+0x10
                    c.g[A0][0] = sx(rec);
                    c.g[A1][0] = sx(5);
                    c.g[A2][0] = sx(rec);
                }
                1 => {
                    // n < 0
                    let n = if seed % 2 == 0 {
                        0xffff_ffff_ffff_ffffu64
                    } else {
                        0xffff_ffff_ffff_fffbu64
                    };
                    c.g[A0][0] = sx(rec);
                    c.g[A1][0] = n;
                    c.g[A2][0] = sx(rec + 0x200);
                }
                _ => {
                    let stop_by_n = seed % 11 == 0;
                    let m = if stop_by_n { 3 } else { 5u32 };
                    let n_init: u64 = if stop_by_n {
                        1
                    } else {
                        match seed % 4 {
                            0 => 2,
                            1 => 1,
                            2 => 0,
                            _ => 5,
                        }
                    };
                    // Record 1..m (record k at rec + 0x10*k); end = rec + 0x10*m.
                    for k in 1..=m {
                        let at = rec + 0x10 * k;
                        let (ty, bits) = if stop_by_n {
                            (1u8, 0x20_0000u32)
                        } else {
                            match (k + seed / 8) % 6 {
                                0 => (1u8, 0x10_0000u32),
                                1 => (1, 0x20_0000),
                                2 => (1, 0x30_0000),
                                3 => (1, 0x00_0000),
                                4 => (2u8, 0x10_0000),
                                _ => (0u8, 0x20_0000),
                            }
                        };
                        let low = r.next_u32() & 0x0000_00ff;
                        let high_mid = r.next_u32() & 0x00c0_0000;
                        let high_top = r.next_u32() & 0xfc00_0000;
                        let word = bits | ((ty as u32) << 8) | low | high_mid | high_top;
                        put32(c, at + 8, word);
                    }
                    if stop_by_n {
                        // Noncanonical end high word: unsigned A2 < A0 stays false, so the
                        // loop leaves through the bottom n < 0 check after the pops.
                        c.g[A1][0] = n_init;
                        c.g[A2][0] = 0x0000_0001_0000_0000u64 | sx(rec + 0x10 * m) as u32 as u64;
                    } else {
                        c.g[A1][0] = n_init;
                        c.g[A2][0] = sx(rec + 0x10 * m);
                    }
                    c.g[A0][0] = sx(rec);
                }
            }
        });
    }

    // --- 5. PATH_GetTrackStatus. ---------------------------------------------------------------
    // Branches: PATH_FindTrack returns 0 or a track pointer; PATH_TrackGetStatus's scripted
    // signed result; id forwarded in all 64 bits (including a noncanonical high word).

    v0_pair!(new_get_track_status, a_path_get_track_status);

    #[test]
    fn path_get_track_status_boundary() {
        run_calls(new_get_track_status, 0x003d_0ca0, 80, &|c, r, seed| {
            let track = FIX + 0x1000;
            put32(c, F_FIND_TRACK, if seed % 3 == 0 { 0 } else { track });
            put32(c, F_GET_STATUS, pick(r, &[0, 1, 2, 5, 7, 0xffff_ffff]));
            let id: u64 = if seed % 4 == 0 {
                (r.next_u32() as u64) << 32 | (r.next_u32() | 1) as u64
            } else {
                sx(r.next_u32())
            };
            c.g[A0][0] = id;
        });
    }

    // --- 7. PATH_BroadcastEvent. ---------------------------------------------------------------
    // Branches: started flag clear; selected id non-zero; PATH_SelectMap(-1) fails; success queue
    // construction; per-map loaded zero, high-mask mismatch, low-mask mismatch, SelectMap fail,
    // SelectMap success with copyevent+AddEventToMaps; negative map flags with a high-word mask
    // bit; final selection clear. Returns -18 or 0.

    v0_pair!(new_broadcast, a_path_broadcast_event);

    #[test]
    fn path_broadcast_event_boundary() {
        run_calls(new_broadcast, 0x003d_0ed0, 160, &|c, r, seed| {
            let mode = seed % 8;
            put8(c, PATH_STARTED, if mode == 0 { 0 } else { 1 });
            put32(
                c,
                PATH_SELECTED_ID,
                if mode == 1 { r.next_u32() | 1 } else { 0 },
            );
            put32(c, PATH_SELECTED_MAP, r.next_u32());
            put32(c, F_SEL_NEG, if mode == 2 { 0 } else { 1 });
            let masks = [
                0x0000_0000_1100_0000u64,
                0x0000_0000_9100_0000,
                0x0000_0001_1100_0000,
                0x0000_0001_f100_0000,
                0xffff_ffff_1100_0000,
            ];
            let mask = masks[(seed / 8) as usize % masks.len()];
            let val: u64 = if seed % 5 == 0 {
                0x0000_0001_0000_0000u64 | r.next_u32() as u64
            } else {
                r.next_u32() as u64
            };
            let m32 = mask as u32;
            let hi = m32 & 0xf000_0000;
            let lo = m32 & 0x0f00_0000;
            let base = (seed / 8) % 5;
            for i in 0..4u32 {
                let cat = (base + i) % 5;
                let (loaded, flags) = match cat {
                    0 => (false, r.next_u32()),
                    1 => (true, lo), // top-nibble check fails
                    2 => (true, hi), // second-nibble check fails
                    3 => (true, hi | lo | (r.next_u32() & 0x0000_ffff)),
                    _ => (true, 0xff10_0000), // both nibbles match, negative sign
                };
                set_map(c, i, loaded, flags);
                put32(
                    c,
                    F_SEL_MAPS + 4 * i,
                    if (seed / 3 + i) % 2 == 0 { 1 } else { 0 },
                );
                put32(c, F_SEL_MAP_PTR + 4 * i, 0);
            }
            put32(c, F_EV_COPY, FIX + 0x5000 + 4 * (r.next_u32() & 0xf));
            c.g[A0][0] = mask;
            c.g[A1][0] = val;
        });
    }

    // --- 8/9. PATH_DebugPrintf and PATH_DebugStub. ---------------------------------------------
    // Leaf no-ops outside their discarded argument-spill frame (all branches: none).

    #[test]
    fn path_debug_printf_boundary() {
        run_leaf(a_path_debug_printf, 40, &|c, _r, _seed| c.pc = 0x003d_1658);
    }

    #[test]
    fn path_debug_stub_boundary() {
        run_leaf(a_path_debug_stub, 40, &|c, _r, _seed| c.pc = 0x003d_1690);
    }

    // --- 10. PATH_NopStub. ---------------------------------------------------------------------
    // Leaf no-op (all branches: none).

    #[test]
    fn path_nop_stub_boundary() {
        run_leaf(a_path_nop_stub, 40, &|c, _r, _seed| c.pc = 0x003d_16c8);
    }

    // --- 11. PATH_GetTimeValue. ----------------------------------------------------------------
    // One branch: returns the signed word at 0x44f43c.

    v0_pair!(new_get_time, a_path_get_time_value);

    #[test]
    fn path_get_time_value_boundary() {
        run_leaf(new_get_time, 40, &|c, r, seed| {
            c.pc = 0x003d_16d0;
            let at = 0x0044_f43c;
            let mut v = r.next_u32();
            if seed % 3 == 0 {
                v = 0;
            } else if seed % 3 == 1 {
                v |= 0x8000_0000;
            }
            put32(c, at, v);
        });
    }

    // --- 12. PATH_CountEvents. -----------------------------------------------------------------
    // Branches: started flag clear; selected id non-zero; SelectMap(-1) fails; per-map loaded 0,
    // group mismatch, SelectMap(i) fails, queue 16 slots zero/non-zero, selected map read, loop
    // exhaustion; clears selected id and map. Returns -18 or the count.

    v0_pair!(new_count_events, a_path_count_events);

    #[test]
    fn path_count_events_boundary() {
        run_calls(new_count_events, 0x003d_1a88, 160, &|c, r, seed| {
            let mode = seed % 8;
            let selected_map = FIX + 0x8000;
            put8(c, PATH_STARTED, if mode == 0 { 0 } else { 1 });
            put32(
                c,
                PATH_SELECTED_ID,
                if mode == 1 { r.next_u32() | 1 } else { 0 },
            );
            put32(c, PATH_SELECTED_MAP, r.next_u32());
            put32(c, F_SEL_NEG, if mode == 2 { 0 } else { 1 });
            let low = [0x0f00_0000u32, 0x0100_0000, 0x0500_0000, 0x0200_0000][(seed % 4) as usize];
            let mask: u64 = ((r.next_u32() as u64) << 32) | low as u64;
            fill(c, r, selected_map, 0x100 / 4);
            for i in 0..16u32 {
                let pattern = match (seed / 8 + i) % 6 {
                    0 => 0,
                    _ => 1 + r.next_u32(),
                };
                put32(c, selected_map + MAP_QUEUES + 4 * i, pattern);
            }
            let group = low & 0x0f00_0000;
            let cat = (seed / 8) % 5;
            for i in 0..4u32 {
                let c_i = (cat + i) % 5;
                match c_i {
                    0 => set_map(c, i, false, group),
                    1 => set_map(c, i, true, 0),
                    2 => {
                        set_map(c, i, true, group);
                        put32(c, F_SEL_MAPS + 4 * i, 0);
                    }
                    3 => {
                        set_map(c, i, true, group);
                        put32(c, F_SEL_MAPS + 4 * i, 1);
                        put32(c, F_SEL_MAP_PTR + 4 * i, selected_map);
                    }
                    _ => set_map(c, i, true, 0xffff_ffff),
                }
            }
            c.g[A0][0] = mask;
        });
    }

    // --- 13. PATH_AddEventToMaps. --------------------------------------------------------------
    // Branches: per-map loaded 0; flag/mask mismatch; count >= 16 (-13); count < 16 appends
    // (stamps event+0/+8, writes slot pointer, increments count, calls PATH_PlatGetTimeMs with the
    // full mask); no match (-8); negative count appends at wrapped offset; 64-bit mask compares.

    v0_pair!(new_add_event, a_path_add_event_to_maps);

    #[test]
    fn path_add_event_to_maps_boundary() {
        run_calls(new_add_event, 0x003d_1f80, 140, &|c, r, seed| {
            let ev = FIX + 0x3000;
            fill(c, r, ev, 0x20 / 4);
            let masks = [
                0x0000_0000_ff00_0000u64,
                0xffff_ffff_ff00_0000,
                0x0000_0001_ff00_0000,
                0x0000_0000_7f00_0000,
                0x0000_0000_ff12_3456,
            ];
            let mask = masks[(seed / 6) as usize % masks.len()];
            let filtered = mask & 0xffff_ffff_ff00_0000;
            put32(c, F_TIME, r.next_u32());
            let no_match = seed % 11 == 0;
            // Map 0 always matches and appends (unless no_match).
            for i in 0..4u32 {
                let base = PATH_MAPS.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
                let (loaded, flags, count): (bool, u32, u32) = if no_match {
                    if i % 2 == 0 {
                        (false, filtered as u32, 0)
                    } else {
                        (true, 0, 0)
                    }
                } else if i == 0 {
                    (true, filtered as u32, (seed % 16) as u32)
                } else {
                    match ((seed / 6) + i) % 5 {
                        0 => (false, filtered as u32, 0),
                        1 => (true, 0, 0),
                        2 => (true, filtered as u32, 16 + (r.next_u32() % 3)),
                        3 => (true, filtered as u32, r.next_u32() % 16),
                        _ => (true, filtered as u32, 0xffff_ffff - (r.next_u32() % 3)),
                    }
                };
                put32(c, base + MAP_FLAGS, flags);
                put32(c, base + MAP_LOADED, if loaded { 1 } else { 0 });
                put32(c, base + MAP_COUNT, count);
            }
            c.g[A0][0] = mask;
            let ev_arg: u64 = ((r.next_u32() as u64) << 32) | (ev as u64);
            c.g[A1][0] = ev_arg;
        });
    }

    // --- 14. PATH_SetEventMarkBit. -------------------------------------------------------------
    // Branches: definition pointer zero (no write); non-zero with disable bit 0/1 (other bits
    // ignored), definition word with bit 29 set/clear and sign bit; index byte selects the table
    // halfword (including sign-extended negative offsets).

    #[test]
    fn path_set_event_mark_bit_boundary() {
        let new = a_path_set_event_mark_bit;
        run_leaf(new, 100, &|c, r, seed| {
            c.pc = 0x003d_21c0;
            let ev = FIX + 0x2000;
            let map = FIX + 0x3000;
            let table = FIX + 0x3400;
            let base = FIX + 0x4080;
            fill(c, r, ev, 0x20 / 4);
            fill(c, r, map, 0x80 / 4);
            fill(c, r, table, 0x200 / 4);
            fill(c, r, base - 0x80, 0x200 / 4);
            put32(c, PATH_SELECTED_MAP, map);
            put32(c, map + MAP_TABLE, table);
            put32(c, map + MAP_LOADED, base);
            let index: u8 = if seed % 13 == 0 {
                0xff
            } else {
                (seed % 8) as u8
            };
            put8(c, ev + 0xc, index);
            let entry = table.wrapping_add(2 * (index as u32));
            if seed % 5 == 0 {
                // base 4 + offset -4 => zero definition pointer.
                put32(c, map + MAP_LOADED, 4);
                put16(c, entry, (-1i16) as u16);
            } else {
                let k: i16 = pick(r, &[0xffff_fffeu32, 0xffff_ffff, 0, 1, 2, 3, 4]) as i16;
                put16(c, entry, k as u16);
                let def = base.wrapping_add((k as i32).wrapping_shl(2) as u32);
                let mut word = r.next_u32();
                if seed % 3 == 0 {
                    word |= EVENT_MARK_BIT;
                } else {
                    word &= !EVENT_MARK_BIT;
                }
                if seed % 4 == 0 {
                    word |= 0x8000_0000;
                } else {
                    word &= 0x7fff_ffff;
                }
                put32(c, def.wrapping_add(EVENT_DEF_MARK), word);
            }
            let disable: u64 = if seed % 7 == 0 {
                0x0000_0001_0000_0000u64 | ((r.next_u32() & 1) as u64)
            } else {
                r.next_u32() as u64
            };
            c.g[A0][0] = sx(ev);
            c.g[A1][0] = disable;
        });
    }

    // --- 15. PATH_ClearEventMarkBits. ----------------------------------------------------------
    // Branches: count byte 0 (early return); count 1..8 with definition words bit 29 set/clear
    // and sign bit; table pointer/base re-read each iteration. (The null definition-entry branch
    // is not reachable with the base pointer inside the allowed fixture range: the signed i16
    // offset scaled by 4 can cancel only a base near address 0.)

    #[test]
    fn path_clear_event_mark_bits_boundary() {
        let new = a_path_clear_event_mark_bits;
        run_leaf(new, 100, &|c, r, seed| {
            c.pc = 0x003d_2218;
            let map = FIX + 0x3000;
            let table = FIX + 0x4400;
            let base = FIX + 0x4000;
            fill(c, r, map, 0x80 / 4);
            fill(c, r, base, 0x400 / 4);
            fill(c, r, table, 0x200 / 4);
            put32(c, PATH_SELECTED_MAP, map);
            put32(c, map + MAP_TABLE, table);
            put32(c, map + MAP_LOADED, base);
            let count = if seed % 5 == 0 {
                0u8
            } else {
                (1 + (seed % 8)) as u8
            };
            put8(c, base + 0xf, count);
            for i in 0..count as u32 {
                let k: i16 = (64 + i * 2) as i16;
                put16(c, table + 2 * i, k as u16);
                let def = base.wrapping_add((k as i32).wrapping_shl(2) as u32);
                let mut word = r.next_u32();
                if (seed + i) % 2 == 0 {
                    word |= EVENT_MARK_BIT;
                } else {
                    word &= !EVENT_MARK_BIT;
                }
                if (seed / 2 + i) % 3 == 0 {
                    word |= 0x8000_0000;
                }
                put32(c, def.wrapping_add(EVENT_DEF_MARK), word);
            }
            c.g[A0][0] = r.next_u32() as u64;
        });
    }

    // --- 16. PATH_NopStub_Wrapper. -------------------------------------------------------------
    // One branch: forwards all four argument lanes (including noncanonical high words) to
    // PATH_NopStub and passes its v0 through; forward passes f12/f13 untouched too.

    v0_pair!(new_nop_wrapper, a_path_nop_stub_wrapper);

    #[test]
    fn path_nop_stub_wrapper_boundary() {
        run_whole(new_nop_wrapper, 0x003d_2fa0, 48, &|c, r, _seed| {
            c.g[A0][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A2][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A3][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        });
    }

    // --- 17. PATH_GetTimeValue_Wrapper. --------------------------------------------------------
    // One branch: forwards all four argument lanes to PATH_GetTimeValue and returns its value.

    v0_pair!(new_time_wrapper, a_path_get_time_value_wrapper);

    #[test]
    fn path_get_time_value_wrapper_boundary() {
        run_whole(new_time_wrapper, 0x003d_2fc0, 48, &|c, r, seed| {
            put32(
                c,
                PATH_TIME_VALUE,
                r.next_u32() | (seed as u32 & 0x8000_0000),
            );
            c.g[A0][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A2][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A3][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        });
    }

    // --- 18. PATH_Shutdown. --------------------------------------------------------------------
    // One branch: PATH_StopTracks(-1) (whose fake mutates the globals so the clears must be
    // after the call), clear started flag and selected id, return v0 = 0.

    v0_pair!(new_shutdown, a_path_shutdown);

    #[test]
    fn path_shutdown_boundary() {
        run_calls(new_shutdown, 0x003d_2fe0, 48, &|c, r, _seed| {
            put8(c, PATH_STARTED, (r.next_u32() & 1) as u8);
            put32(c, PATH_SELECTED_ID, r.next_u32());
        });
    }

    // --- 19. PATH_TrackCallStream. -------------------------------------------------------------
    // Branches: started flag clear; selected id non-zero; SelectMap(-1) fails; FindTrack null
    // (stream -8) or found (track+0x54); full 64-bit track/a1/a2 forwarded; clears selection.

    #[test]
    fn path_track_call_stream_boundary() {
        let new = a_path_track_call_stream;
        run_calls(new, 0x003d_30a8, 140, &|c, r, seed| {
            let track = FIX + 0x3000;
            fill(c, r, track, 0x80 / 4);
            put32(c, track + 0x54, r.next_u32());
            let mode = seed % 5;
            put8(c, PATH_STARTED, if mode == 0 { 0 } else { 1 });
            put32(
                c,
                PATH_SELECTED_ID,
                if mode == 1 { r.next_u32() | 1 } else { 0 },
            );
            put32(c, PATH_SELECTED_MAP, r.next_u32());
            put32(c, F_SEL_NEG, if mode == 2 { 0 } else { 1 });
            put32(c, F_FIND_TRACK, if mode == 3 { 0 } else { track });
            c.g[A0][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A2][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        });
    }

    // --- 20. PATH_TrackUnloadBank. -------------------------------------------------------------
    // Branches: started flag clear (-18); selected id non-zero (-18); SelectMap(-1) fails (-18);
    // FindTrack null (returns 0); found (PATH_PlatRemoveBank result, signed); clears selection.

    v0_pair!(new_unload_bank, a_path_track_unload_bank);

    #[test]
    fn path_track_unload_bank_boundary() {
        run_calls(new_unload_bank, 0x003d_3140, 140, &|c, r, seed| {
            let track = FIX + 0x3000;
            fill(c, r, track, 0x80 / 4);
            put32(c, track + 0x54, r.next_u32());
            let mode = seed % 5;
            put8(c, PATH_STARTED, if mode == 0 { 0 } else { 1 });
            put32(
                c,
                PATH_SELECTED_ID,
                if mode == 1 { r.next_u32() | 1 } else { 0 },
            );
            put32(c, PATH_SELECTED_MAP, r.next_u32());
            put32(c, F_SEL_NEG, if mode == 2 { 0 } else { 1 });
            put32(c, F_FIND_TRACK, if mode == 3 { 0 } else { track });
            let rb = if seed % 5 == 0 {
                r.next_u32()
            } else {
                pick(r, &[0, 1, 2, 0xffff_ffff])
            };
            put32(c, F_REMOVE_BANK, rb);
            c.g[A0][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        });
    }

    // --- 21. PATH_SetMapCallbacks. -------------------------------------------------------------
    // Branches: started flag clear; selected id non-zero; SelectMap(-1) fails; per-map loaded 0,
    // mask mismatch, match writing +0x0c = a1 and +0x10 = a2; final selection clear.

    #[test]
    fn path_set_map_callbacks_boundary() {
        let new = a_path_set_map_callbacks;
        run_calls(new, 0x003d_31e8, 160, &|c, r, seed| {
            let mode = seed % 4;
            put8(c, PATH_STARTED, if mode == 0 { 0 } else { 1 });
            put32(
                c,
                PATH_SELECTED_ID,
                if mode == 1 { r.next_u32() | 1 } else { 0 },
            );
            put32(c, PATH_SELECTED_MAP, r.next_u32());
            put32(c, F_SEL_NEG, if mode == 2 { 0 } else { 1 });
            let mask = match seed % 3 {
                0 => 0x0f00_0000u32,
                1 => 0x0100_0000,
                _ => 0x0500_0000,
            };
            let group = mask & 0x0f00_0000;
            let cat = (seed / 4) % 5;
            for i in 0..4u32 {
                let base = PATH_MAPS.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
                fill(c, r, base, 0x40 / 4);
                let c_i = (cat + i) % 5;
                let (loaded, flags) = match c_i {
                    0 => (false, group),
                    1 => (true, 0),
                    2 => (true, group),
                    3 => (true, 0xffff_ffff),
                    _ => (true, 0),
                };
                put32(c, base + MAP_LOADED, if loaded { 1 } else { 0 });
                put32(c, base + MAP_FLAGS, flags);
            }
            let mask_arg: u64 = ((r.next_u32() as u64) << 32) | (mask as u64);
            c.g[A0][0] = mask_arg;
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
        });
    }

    // --- PATH_TrackGetStatus. ------------------------------------------------------------------

    /// No track; one that waits for its start tick or is due, in none or in a node, with leads
    /// around the time its position has left.
    fn track_status_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        path_fakes::map(c, r);
        path_fakes::player(c, r, s, 5, seed % path_fakes::PLAYER_SHAPES);
        path_fakes::track(c, r, TRACK, 5);
        let tick = r.next_u32();
        put32(c, PATH_TICK, tick);
        let start = pick(
            r,
            &[0, 0, 0, 0, tick, tick.wrapping_add(1), tick.wrapping_sub(1)],
        );
        put32(c, TRACK + PT_START_TICK, start);
        if r.next_u32() % 8 == 0 {
            c.bus.write16(TRACK + PT_NODE, -2i16 as u16);
        }
        let random = r.next_u32() % 0x4000;
        put32(c, TRACK + PT_LEAD_MS, pick(r, &[0, 100, random, u32::MAX]));
        put32(c, path_fakes::MAP + MAP_LEAD_MS, pick(r, &[0, 1, 2000]));
        c.g[A0][0] = if seed % 16 == 0 {
            0
        } else {
            driver_fakes::pointer(r, TRACK)
        };
    }

    #[test]
    fn path_track_get_status_boundary() {
        driver_fakes::check(Row {
            entry: 0x003d_0cc8,
            table: TYPED,
            seeds: 2700,
            unwind_seeds: 45,
            fixture: track_status_fixture,
            exits: &[
                (&[], Some(1)),
                (&[], Some(2)),
                (&[], Some(3)),
                (&[], Some(4)),
                (&[], Some(5)),
                (&[], Some(7)),
                (&[LOCK, 0x003b_7f18, UNLOCK], Some(5)),
                (&[LOCK, 0x003b_7f18, UNLOCK], Some(7)),
            ],
            kept: &[],
            watch: &[path_fakes::PLAYERS, path_fakes::GLOBALS],
        });
    }
}
