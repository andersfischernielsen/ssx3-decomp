//! `bankmonitor_17` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-17`): the PATH
//! beat-position / node-repeat calculations, the track-info lookup, the map fade setters, the
//! track fade helpers and the remaining-action skipper.
//!
//! Game state (the selected path map at `0x44f420`, the path-enabled flag / current map id /
//! tick at `0x44f42c..0x44f438`, the map table at `0x517610`, the track records at `0x517644`)
//! stays in guest RAM at its address and layout because other areas are still register-level and
//! read it; fields are accessed through the named offsets below. Calls to every other function
//! stay `gcall`/`call_ptr` by address so the call logs match the old bodies.
//!
//! `PATH_TrackGetBeat` (0x003d4900) and `PATH_FindPlayingTrackId` (0x003d53b8), which no code
//! calls, are native too: the beat record and the status record are the Rust values of
//! [`beat_pos`] and `bankmonitor_20::path_track_status`, not stack records a callee fills. Where
//! `PATH_status` writes no record (PATH off or busy) the old body reads a stale stack word; the
//! native body takes that as "not playing".
//!
//! `PATH_PostNodeEvents` builds an event and the header of a queue for it on the stack and lends
//! them to `PATH_QueueAppend` and `PATHI_copyevent`, as `PATH_BroadcastEvent` does.
//! `PATH_TrackGetBeatPos` and `PATH_CalcNodeRepeatCount` have value forms, [`beat_pos`] and
//! [`repeat_count`], for typed callers.
//!
//! Floats: `PATH_TrackGetBeatPos` keeps the game's order of single-precision operations; its
//! unsigned words go through [`float_from_u32`]. `PATH_TrackStartVolumeFade` converts its platform
//! volume and target through `FpuF32::from_i32` / `FpuF32::to_i32`; nothing else does floating
//! point. Not reproduced on purpose: cycle charges, guest stack frames and register saves,
//! stale argument registers for callees that ignore them, and the `v0` leftovers of void functions
//! (except where the twin returns a value). Kernel services: none.

use crate::abi::{arg64, div as abi_div, divu as abi_divu, mult as abi_mult, ret, set_ret};
use crate::bankmonitor_14::{float_from_u32, track_position};
use crate::bankmonitor_20::path_track_status;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::guest_call;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::pathfinder::{PathTrack, read_track, with_track};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

#[cfg(test)]
const MEMSET: u32 = 0x0041_6210;
#[cfg(test)]
const PATH_QUEUE_APPEND: u32 = 0x003d_0b18;
const PATH_COPY_EVENT: u32 = 0x003d_2068;
const PATH_ADD_EVENT_TO_MAPS: u32 = 0x003d_1f80;
const PATH_PLAT_FADE_VOLUME: u32 = 0x002a_f608;
const PATH_PLAT_GET_AUX_SEND: u32 = 0x002a_f4b0;
const PATH_PLAT_GET_TRACK_HANDLE: u32 = 0x002a_f480;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The current path map pointer, the enabled byte, the selected map id and the current tick
/// (`0x450000 - 0xbe0`, `-0xbd4`, `-0xbd0`, `-0xbc8`).
const PATH_CURRENT_MAP: u32 = 0x0044_f420;
const PATH_ENABLED: u32 = 0x0044_f42c;
const PATH_CURRENT_ID: u32 = 0x0044_f430;
const PATH_TICK_NOW: u32 = 0x0044_f438;

/// The four map records (`0x928` bytes each): player mask (`+0x30`), loaded word (`+0x34`),
/// fade time (`+0x14`), fade curve (`+0x18`).
const PATH_MAPS: u32 = 0x0051_7610;
const PATH_MAP_SIZE: u32 = 0x928;
const PATH_MAP_MASK: u32 = 0x30;
const PATH_MAP_LOADED: u32 = 0x34;
const PATH_MAP_FADE_TIME: u32 = 0x14;
const PATH_MAP_FADE_CURVE: u32 = 0x18;
const PATH_MAP_ROW_LOADED_DELTA: u32 = PATH_MAP_LOADED - PATH_MAP_MASK;
const PATH_FADE_LOOP_LIMIT: i64 = 4;

/// A path map's node tables: entry table (`+0x34`), u16 index table (`+0x38`), pattern table
/// (`+0x50`).
const MAP_NODE_TABLE: u32 = 0x34;
const MAP_INDEX_TABLE: u32 = 0x38;
const MAP_PATTERN_TABLE: u32 = 0x50;
/// The index of the master track, negative without one.
const MAP_MASTER: u32 = 0;
const MAP_TRACKS: u32 = 0x58;

/// A path node: word 1 (`+4`), selector word (`+8`, index bits shifted down by 20).
const NODE_WORD1: u32 = 4;
/// Two bytes of which `BeatPos` keeps the low and the high half.
const NODE_BEATS: u32 = 7;
const NODE_BEAT_UNIT: u32 = 8;
const NODE_FLAGS: u32 = 0xc;
/// The track plays the node once per beat of the grid, not once in all.
const NODE_PLAYED_BY_BEAT: u32 = 2;
const NODE_SELECT_WORD: u32 = 8;
const NODE_SELECT_SHIFT: u32 = 20;

/// A node record: beat-timestamp flag word at `+8` (mode in bits 8..9).
const RECORD_MODE_WORD: u32 = 8;
const RECORD_MODE_MASK: u32 = 0x300;
const MODE_BEAT_COUNT: u32 = 0x100;
const MODE_BEAT_FRACTION: u32 = 0x200;
const MODE_FIXED_ONE: u32 = 0x300;

/// `BeatPos` fields written by `PATH_TrackGetBeatPos`: word 0 (low nibble is the beat count),
/// word 1 (beats per bar), word 6 (`+0x18`, beats per loop).
const BEATPOS_WORD0: u32 = 0;
const BEATPOS_WORD1: u32 = 4;
const BEATPOS_WORD6: u32 = 0x18;

/// A path track's current node record (`PathTrack::header`), for the fixtures.
#[cfg(test)]
const TRACK_PRESENCE: u32 = 0x30;
const PATH_SKIP_FLAG: u32 = 0x0400_0000;

/// `PATH_FindTrackInfo`: the four 0x928-byte path track records start at `0x517644`; the mask is
/// at `-4`, the loaded word at `+0`, and the table pointer at `+0x8f0` (also the base the old body
/// keeps in `t0`).
const PATH_INFO_BASE: u32 = 0x0051_7644;
const PATH_INFO_STRIDE: u32 = 0x928;
const PATH_INFO_TABLE_OFFSET: u32 = 0x8f0;
const PATH_INFO_COUNT: u32 = 4;
const KEY_MASK_HIGH: u64 = 0xffff_ffff_f000_0000;
const KEY_MASK_MID: u64 = 0x0f00_0000;
const KEY_MASK_LOW: u64 = 0x00ff_ffff;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `f` with full 64-bit `a0`..`a3` lanes (no sign-extension or zeroing of the pass-through
/// registers), return the low word of `v0`.
fn call_full(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u32> {
    Ok(icall(c, f, &Args::whole(&a))?.word())
}

// --- PATH_TrackGetBeatPos. ---------------------------------------------------------------------

/// The game's `BeatPos` record.
const BEATPOS_BEAT_MS: u32 = 4;
const BEATPOS_BAR_MS: u32 = 8;
const BEATPOS_LENGTH_MS: u32 = 0xc;
const BEATPOS_TO_BEAT_MS: u32 = 0x10;
const BEATPOS_TO_BAR_MS: u32 = 0x14;
const BEATPOS_REMAINING_MS: u32 = 0x18;

/// Where a track is in its node, by the node's grid of rows and beats. Times are in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BeatPos {
    /// The beat the track is in, from 0. The game returns it, and its callers take a negative one
    /// for a failure.
    pub beat: i32,
    /// Bits 0 to 3 and 4 to 7 of the record's first word. The game leaves the word's upper half
    /// as it was; nobody reads that.
    pub beats: u8,
    pub beat_unit: u8,
    pub beat_ms: u32,
    pub bar_ms: u32,
    pub length_ms: u32,
    pub to_beat_ms: u32,
    pub to_bar_ms: u32,
    pub remaining_ms: u32,
}

/// `int PATH_TrackGetBeatPos(PATHTrack* track, BeatPos* out)` (0x3d32b8): the beat `track` is in;
/// the rest goes to `out` unless that is null.
pub fn path_track_get_beat_pos(c: &mut Cpu, track: u32, out: u32) -> R<i32> {
    let pos = beat_pos(c, track)?;
    if out != 0 {
        let old = rd32(c, out);
        let grid = u32::from(pos.beats) | u32::from(pos.beat_unit) << 4;
        wr32(c, out, old & !0xff | grid);
        for (at, ms) in [
            (BEATPOS_REMAINING_MS, pos.remaining_ms),
            (BEATPOS_LENGTH_MS, pos.length_ms),
            (BEATPOS_BEAT_MS, pos.beat_ms),
            (BEATPOS_BAR_MS, pos.bar_ms),
            (BEATPOS_TO_BAR_MS, pos.to_bar_ms),
            (BEATPOS_TO_BEAT_MS, pos.to_beat_ms),
        ] {
            wr32(c, out.wrapping_add(at), ms);
        }
        c.sb(out.wrapping_add(1), pos.beat as u64);
    }
    Ok(pos.beat)
}

/// Bits 20 to 23 and 24 to 27 of a node's `NODE_WORD1`: the rows of its grid and the beats in one.
fn node_grid(word: u32) -> (u32, u32) {
    (word >> 20 & 0xf, word >> 24 & 0xf)
}

/// [`path_track_get_beat_pos`] for typed callers.
pub(crate) fn beat_pos(c: &mut Cpu, track: u32) -> R<BeatPos> {
    let map = rd32(c, PATH_CURRENT_MAP);
    let node = read_track(c, track, |t| t.node) as i32 as u32;
    let index_table = rd32(c, map.wrapping_add(MAP_INDEX_TABLE));
    let record = c.lh(index_table.wrapping_add(node.wrapping_shl(1))) as u32;
    let record = rd32(c, map.wrapping_add(MAP_NODE_TABLE)).wrapping_add(record.wrapping_shl(2));
    let pattern = c.lh(record) as u32;
    let patterns = rd32(c, map.wrapping_add(MAP_PATTERN_TABLE));
    let pattern_end = patterns.wrapping_add(pattern.wrapping_shl(3));
    let pattern = Addr(pattern_end.wrapping_sub(8)).read_u64_unaligned(c);
    let length_ms = (pattern >> 32) as u32;

    let length = float_from_u32(length_ms);
    let word = rd32(c, record.wrapping_add(NODE_WORD1));
    let (rows, columns) = node_grid(word);
    let beat_length = if columns == 0 {
        length
    } else {
        length.div(FpuF32::from_i32((rows * columns) as i32))
    };
    let bar_length = length.div(FpuF32::from_i32(rows as i32));

    let handle = read_track(c, track, |t| t.handle);
    let position = track_position(c, handle)?;

    let plays = (read_track(c, track, |t| t.flags) << 23) as i32 >> 27;
    let by_beat = plays > 0 && rd32(c, record.wrapping_add(NODE_FLAGS)) & NODE_PLAYED_BY_BEAT != 0;
    let mut remaining = float_from_u32(position.remaining_ms);
    let elapsed = if by_beat {
        let repeat_ms = float_from_u32(read_track(c, track, |t| t.play_ms));
        let (rows, columns) = node_grid(rd32(c, record.wrapping_add(NODE_WORD1)));
        let plays_left = (rows * columns + 1).wrapping_sub(plays as u32);
        remaining = remaining + repeat_ms * float_from_u32(plays_left);
        length - remaining
    } else {
        float_from_u32(position.elapsed_ms)
    };

    let beats = elapsed.div(beat_length);
    let beat = beats.to_i32();
    let elapsed = beats * beat_length;
    let next_beat = FpuF32::from_i32(beat.wrapping_add(1)) * beat_length;
    Ok(BeatPos {
        beat,
        beats: c.lbu(record.wrapping_add(NODE_BEATS)) as u8 & 0xf,
        beat_unit: c.lbu(record.wrapping_add(NODE_BEAT_UNIT)) as u8 >> 4,
        beat_ms: beat_length.to_i32() as u32,
        bar_ms: bar_length.to_i32() as u32,
        length_ms,
        to_beat_ms: (next_beat - elapsed).to_i32() as u32,
        to_bar_ms: (bar_length - elapsed).to_i32() as u32,
        remaining_ms: remaining.to_i32() as u32,
    })
}

// --- PATH_PostNodeEvents. ----------------------------------------------------------------------

/// A PATH event: whom it is for, its kind and arguments.
const EVENT_SIZE: u32 = 0x10;
const EVENT_MASK: u32 = 0;
const EVENT_PART: u32 = 8;
const EVENT_ACTION: u32 = 9;
const EVENT_VALUE: u32 = 0xc;
const EVENT_NODE_PART: u32 = 0xe;
const ACTION_WAIT: u64 = 2;
const ACTION_GO_TO_NODE: u64 = 4;
/// The events are for the first map's tracks.
const FIRST_MAP_IDS: u32 = 0x1100_0000;
/// How long before the end of the master's node the next one is due.
const NODE_LEAD_MS: u32 = 10;

/// `PATHEvent* PATH_PostNodeEvents(int node)` (0x3d4050): tells the track that plays `node` to go
/// there, after the master track has finished its node if there is a master. Returns the event it
/// adds to the maps, or 0 if there is no such node or track.
pub fn path_post_node_events(c: &mut Cpu, node: u64) -> R<u64> {
    // The event, the queue header and the queue's first two slots, as in the game's frame:
    // `PATH_QueueAppend` and `PATHI_copyevent` get their addresses, and the append writes each
    // event into the slot after the header.
    lend(c, 4 * EVENT_SIZE, |c, event| {
        let queue = event.wrapping_add(EVENT_SIZE);
        let map = rd32(c, PATH_CURRENT_MAP);
        let index_table = rd32(c, map.wrapping_add(MAP_INDEX_TABLE));
        let nodes = rd32(c, map.wrapping_add(MAP_NODE_TABLE));
        let offset = c.lh(index_table.wrapping_add((node as u32).wrapping_shl(1))) as u32;
        let record = nodes.wrapping_add(offset.wrapping_shl(2));
        if record == 0 {
            return Ok(0);
        }
        let track = c.lhu(record.wrapping_add(2)) as u32 & 0x1f;
        if rd32(c, map.wrapping_add(MAP_TRACKS + 4 * track)) == 0 {
            return Ok(0);
        }
        let id = 1 << track | FIRST_MAP_IDS;
        ssx3_game_libc::mem::call_memset(c, queue, 0, EVENT_SIZE)?;
        ssx3_game_libc::mem::call_memset(c, event, 0, EVENT_SIZE)?;

        let map = rd32(c, PATH_CURRENT_MAP);
        let master = rd32(c, map.wrapping_add(MAP_MASTER));
        if master as i32 >= 0 {
            let tracks = map.wrapping_add(MAP_TRACKS);
            let master = rd32(c, tracks.wrapping_add(master.wrapping_shl(2)));
            // As in the game, a position that is not known counts.
            let position = beat_pos(c, master)?;
            let wait_ms = position.remaining_ms.wrapping_sub(NODE_LEAD_MS);
            c.sb(event.wrapping_add(EVENT_ACTION), ACTION_WAIT);
            wr32(c, event.wrapping_add(EVENT_MASK), id);
            wr32(c, event.wrapping_add(EVENT_VALUE), wait_ms);
            crate::path_events::call_append_event(c, queue, event)?;
        }
        wr32(c, event.wrapping_add(EVENT_MASK), id);
        c.sb(event.wrapping_add(EVENT_ACTION), ACTION_GO_TO_NODE);
        c.sh(event.wrapping_add(EVENT_VALUE), node);
        c.sb(event.wrapping_add(EVENT_NODE_PART), 0xff);
        let part = rd32(c, record) >> 21 & 0x3f;
        c.sb(event.wrapping_add(EVENT_PART), part.into());
        crate::path_events::call_append_event(c, queue, event)?;
        let copy = guest_call::call_words(c, PATH_COPY_EVENT, &[sx(queue)])?;
        guest_call::call_words(c, PATH_ADD_EVENT_TO_MAPS, &[sx(id), copy])?;
        Ok(copy)
    })
}

// --- PATH_CalcNodeRepeatCount. -----------------------------------------------------------------

/// `int PATH_CalcNodeRepeatCount(node, track, count)` (0x3d3658): how often the node that `node`
/// leads to is played. The position of `track` goes to `count`, unless there is no track or it
/// plays nothing.
pub fn path_calc_node_repeat_count(c: &mut Cpu, node: u32, track: u32, count: u32) -> R<u32> {
    let (plays, _) = node_repeat_count(c, node, track, |c| {
        let beat = call_path_track_get_beat_pos(c, track, count)?;
        let words = BeatCount {
            beat,
            beats: rd32(c, count.wrapping_add(BEATPOS_WORD0)) & 0xf,
            beat_ms: rd32(c, count.wrapping_add(BEATPOS_WORD1)),
            remaining_ms: rd32(c, count.wrapping_add(BEATPOS_WORD6)),
        };
        Ok((words, ()))
    })?;
    Ok(plays)
}

/// [`path_calc_node_repeat_count`] for typed callers: the count, and the position if it was asked
/// for.
pub(crate) fn repeat_count(c: &mut Cpu, node: u32, track: u32) -> R<(u32, Option<BeatPos>)> {
    node_repeat_count(c, node, track, |c| {
        let pos = beat_pos(c, track)?;
        let words = BeatCount {
            beat: pos.beat as u32,
            beats: pos.beats.into(),
            beat_ms: pos.beat_ms,
            remaining_ms: pos.remaining_ms,
        };
        Ok((words, pos))
    })
}

/// What the repeat count needs of a position.
struct BeatCount {
    beat: u32,
    beats: u32,
    beat_ms: u32,
    remaining_ms: u32,
}

/// No track (or one that plays nothing) gives 1 when the mode is 0, else 0. With the position
/// that `ask` gets: `(beat + 1) % beats + 1` in mode 0x100, `rows * columns - remaining / beat
/// length + 1` in mode 0x200, 1 in mode 0x300 and 0 otherwise.
fn node_repeat_count<P>(
    c: &mut Cpu,
    node: u32,
    track: u32,
    ask: impl FnOnce(&mut Cpu) -> R<(BeatCount, P)>,
) -> R<(u32, Option<P>)> {
    let map = rd32(c, PATH_CURRENT_MAP);
    let selector = rd32(c, node.wrapping_add(NODE_SELECT_WORD)).wrapping_shr(NODE_SELECT_SHIFT);
    let index_table = rd32(c, map.wrapping_add(MAP_INDEX_TABLE));
    let record_entry = c.lh(index_table.wrapping_add(selector.wrapping_shl(1))) as u32;
    let record =
        rd32(c, map.wrapping_add(MAP_NODE_TABLE)).wrapping_add(record_entry.wrapping_shl(2));

    let track_present = track != 0 && read_track(c, track, |t| t.header) != 0;
    if !track_present {
        let mode = rd32(c, record.wrapping_add(RECORD_MODE_WORD)) & RECORD_MODE_MASK;
        return Ok(((mode == 0) as u32, None));
    }

    let (count, position) = ask(c)?;
    let mode = rd32(c, record.wrapping_add(RECORD_MODE_WORD)) & RECORD_MODE_MASK;
    let plays = match mode {
        MODE_BEAT_FRACTION => {
            let (rows, columns) = node_grid(rd32(c, node.wrapping_add(NODE_WORD1)));
            let beats_left = abi_divu(c, count.remaining_ms, count.beat_ms).0;
            (rows * columns).wrapping_sub(beats_left).wrapping_add(1)
        }
        MODE_BEAT_COUNT => {
            let (_, beat) = abi_divu(c, count.beat.wrapping_add(1), count.beats);
            match beat.wrapping_add(1) {
                0 => count.beats,
                plays => plays,
            }
        }
        mode => (mode == MODE_FIXED_ONE).into(),
    };
    Ok((plays, Some(position)))
}

// --- PATH_FindTrackInfo. -----------------------------------------------------------------------

/// `PATHTrack* PATH_FindTrackInfo(u64 key)` (0x3d4a50): finds the first of the four path track
/// records whose mask shares `key`'s high part (`bits 28..63`) and middle nibble (`bits 24..27`)
/// and whose loaded word and table pointer are nonzero, then returns the table entry of the lowest
/// set bit among `key`'s low 24 bits (0 when no record/bit matches).
pub fn path_find_track_info(c: &mut Cpu, key: u64) -> u32 {
    let high = key & KEY_MASK_HIGH;
    let mid = key & KEY_MASK_MID;
    let low = (key & KEY_MASK_LOW) as u32;
    let mut record = PATH_INFO_BASE;
    let mut table_slot = PATH_INFO_BASE.wrapping_add(PATH_INFO_TABLE_OFFSET);
    let mut i: u32 = 0;
    loop {
        let table = c.lw(record.wrapping_add(PATH_INFO_TABLE_OFFSET));
        if table != 0 && c.lw(record) != 0 {
            let mask = c.lw(record.wrapping_sub(4));
            if (mask & high) != 0 && (mask & mid) != 0 {
                let mut bit: u32 = 0;
                loop {
                    if ((low >> (bit & 31)) & 1) != 0 {
                        let base = rd32(c, table_slot);
                        let at = base.wrapping_add(bit.wrapping_shl(2));
                        return rd32(c, at);
                    }
                    bit = bit.wrapping_add(1);
                    if bit < 24 {
                        if event_due(c) {
                            deliver_event_here(c, 0x003d_4ab8);
                        }
                        continue;
                    }
                    break;
                }
            }
        }
        record = record.wrapping_add(PATH_INFO_STRIDE);
        i = i.wrapping_add(1);
        let more = i < PATH_INFO_COUNT;
        table_slot = table_slot.wrapping_add(PATH_INFO_STRIDE);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x003d_4a80);
            }
            continue;
        }
        return 0;
    }
}

// --- PATH_SetFadeTime / PATH_SetFadeCurve. -----------------------------------------------------

/// The shared map loop of `PATH_SetFadeTime` (field 0x14, loop head `0x3d6178`) and
/// `PATH_SetFadeCurve` (field 0x18, loop head `0x3d6258`): when the path system is enabled and
/// no map is selected, `PATH_SelectMap(-1)` picks the first map; then every loaded row whose mask
/// meets `mask` in the 0x0f000000 nibble is selected and, when that succeeds, its field is set to
/// `value`; finally the selected id and map pointer are cleared.
fn set_map_fades(c: &mut Cpu, mask: u64, value: u32, field: u32, head: u32) -> R<()> {
    if c.lbu(PATH_ENABLED) == 0 {
        return Ok(());
    }
    if c.lw(PATH_CURRENT_ID) != 0 {
        return Ok(());
    }
    if crate::path_events::call_select_map(c, u32::MAX)? == 0 {
        return Ok(());
    }
    let mask_bits = mask & 0x0f00_0000;
    let mut row = PATH_MAPS.wrapping_add(PATH_MAP_MASK);
    let mut index: u32 = 0;
    loop {
        let loaded = c.lw(row.wrapping_add(PATH_MAP_ROW_LOADED_DELTA));
        if loaded != 0 && (c.lw(row) & mask_bits) != 0 {
            let chosen = crate::path_events::call_select_map(c, index & 0xff)?;
            let map = rd32(c, PATH_CURRENT_MAP);
            if chosen != 0 {
                wr32(c, map.wrapping_add(field), value);
            }
        }
        index = index.wrapping_add(1);
        if (index as i32 as i64) < PATH_FADE_LOOP_LIMIT {
            row = row.wrapping_add(PATH_MAP_SIZE);
            if event_due(c) {
                deliver_event_here(c, head);
            }
            continue;
        }
        wr32(c, PATH_CURRENT_ID, 0);
        wr32(c, PATH_CURRENT_MAP, 0);
        return Ok(());
    }
}

/// `void PATH_SetFadeTime(uint mask, int time)` (0x3d6108).
pub fn path_set_fade_time(c: &mut Cpu, mask: u64, value: u32) -> R<()> {
    set_map_fades(c, mask, value, PATH_MAP_FADE_TIME, 0x003d_6178)
}

/// `void PATH_SetFadeCurve(uint mask, int curve)` (0x3d61e8).
pub fn path_set_fade_curve(c: &mut Cpu, mask: u64, value: u32) -> R<()> {
    set_map_fades(c, mask, value, PATH_MAP_FADE_CURVE, 0x003d_6258)
}

// --- Track fade helpers. -----------------------------------------------------------------------

/// `void PATH_TrackFadeVolume(PathTrack* self, int level, int w)` (0x3d6318): stores the level
/// byte, clears the ramp byte, and calls `PATH_PlatFadeVolume(handle, level * self->level / 100,
/// w, 1)` with the signed products/quotient as the generated body computes them.
pub fn path_track_fade_volume(c: &mut Cpu, this: u32, level: u32, w: u64) -> R<()> {
    let self_level = with_track(c, this, |t| {
        t.level[2] = level as u8;
        let self_level = t.volume as i8 as i32;
        t.level[1] = 0;
        self_level
    });
    let prod = abi_mult(c, level, self_level as u32);
    let (q, _) = abi_div(c, prod, 100);
    let handle = read_track(c, this, |t| t.handle);
    call_full(c, PATH_PLAT_FADE_VOLUME, [sx(handle), sx(q), w, 1])?;
    Ok(())
}

/// `void PATH_TrackSetAuxSendFade(PathTrack* ch, int target, int ramp)` (0x3d6360): stores the
/// target byte at `+0x16` and, when the full 64-bit `a3` ramp is non-negative, its low byte at
/// `+0x15`.
pub fn path_track_set_aux_send_fade(c: &mut Cpu, channel: u32, target: u32, ramp: u64) {
    with_track(c, channel, |t| {
        t.dry[2] = target as u8;
        if (ramp as i64) >= 0 {
            t.dry[1] = ramp as u8;
        }
    });
}

/// `void PATH_TrackStartVolumeFade(PathTrack* self, int target, int ramp)` (0x3d6378): stamps
/// the tick, sets the ramp byte, queries the platform volume with the handle, then stores the
/// target byte and the truncated float->int conversions of the old volume (at `+0xc`) and target
/// (at `+0x34`).
pub fn path_track_start_volume_fade(c: &mut Cpu, this: u32, target: u32, ramp: u32) -> R<()> {
    let tick = rd32(c, PATH_TICK_NOW);
    let handle = read_track(c, this, |t| t.handle);
    with_track(c, this, |t| {
        t.level_tick = tick;
        t.level[1] = ramp as u8;
    });
    let volume = crate::bankmonitor_2::call_path_plat_get_track_volume(c, handle)?;
    let old_f = FpuF32::from_i32(volume as i32);
    let target_f = FpuF32::from_i32(target as i32);
    let old_int = old_f.to_i32();
    let target_int = target_f.to_i32();
    with_track(c, this, |t| {
        t.level[2] = target as u8;
        t.level[0] = old_int as u8;
        t.scale = target_int as i8;
    });
    Ok(())
}

/// A track's ramp: its start tick and its current, spare (the ramp) and target bytes.
type RampOf = fn(&mut PathTrack) -> (&mut u32, &mut [u8; 3]);

/// The effect-send ramp (`+0x10`, `+0x14..+0x17`).
fn dry_ramp(t: &mut PathTrack) -> (&mut u32, &mut [u8; 3]) {
    (&mut t.dry_tick, &mut t.dry)
}

/// The dry-level ramp (`+0x18`, `+0x1c..+0x1f`).
fn send_ramp(t: &mut PathTrack) -> (&mut u32, &mut [u8; 3]) {
    (&mut t.send_tick, &mut t.send)
}

/// The shared body of `PATH_TrackStartAuxSendFade` ([`dry_ramp`], query 0x2af4b0) and
/// `PATH_TrackStartFade3` ([`send_ramp`], query 0x2af480): stamp the tick and the ramp byte,
/// query the current level, then store the target and current bytes.
fn track_start_fade(
    c: &mut Cpu,
    this: u32,
    target: u32,
    ramp: u32,
    ramp_of: RampOf,
    query: u32,
) -> R<()> {
    let tick = rd32(c, PATH_TICK_NOW);
    let handle = read_track(c, this, |t| t.handle);
    with_track(c, this, |t| {
        let (start, bytes) = ramp_of(t);
        *start = tick;
        bytes[1] = ramp as u8;
    });
    let current = gcall(c, query, [handle])?;
    with_track(c, this, |t| {
        let (_, bytes) = ramp_of(t);
        bytes[2] = target as u8;
        bytes[0] = current as u8;
    });
    Ok(())
}

/// `void PATH_TrackStartAuxSendFade(PathTrack* ch, int target, int ramp)` (0x3d63f8).
pub fn path_track_start_aux_send_fade(c: &mut Cpu, this: u32, target: u32, ramp: u32) -> R<()> {
    track_start_fade(c, this, target, ramp, dry_ramp, PATH_PLAT_GET_AUX_SEND)
}

/// `void PATH_TrackStartFade3(PathTrack* ch, int target, int ramp)` (0x3d6448).
pub fn path_track_start_fade3(c: &mut Cpu, this: u32, target: u32, ramp: u32) -> R<()> {
    track_start_fade(c, this, target, ramp, send_ramp, PATH_PLAT_GET_TRACK_HANDLE)
}

// --- PATH_TrackGetBeat. ------------------------------------------------------------------------

/// `int PATH_TrackGetBeat(PATHTrack* track, int* out)` (0x3d4900, `PATHI_getTimeToSegmentEnd`):
/// the time to the track's next beat, and the beat's length to `out` unless that is null. A track
/// that is in no beat (a negative [`beat_pos`]) has length 0 and -1 to go.
pub fn path_track_get_beat(c: &mut Cpu, track: u32, out: u32) -> R<u32> {
    let pos = beat_pos(c, track)?;
    let (beat_ms, to_beat_ms) = if pos.beat < 0 {
        (0, u32::MAX)
    } else {
        (pos.beat_ms, pos.to_beat_ms)
    };
    if out != 0 {
        wr32(c, out, beat_ms);
    }
    Ok(to_beat_ms)
}

// --- PATH_FindPlayingTrackId. ------------------------------------------------------------------

/// `int PATH_FindPlayingTrackId(int group, int channel)` (0x3d53b8, `PATH_getPlayingVoiceId`): the
/// id `(0x10000000 << k | 0x1000000 << group) + (1 << channel)` of the first track, for k = 1
/// and 0, that has a stream and a status with a node played; 0 if none.
pub fn path_find_playing_track_id(c: &mut Cpu, group: u32, channel: u32) -> R<u32> {
    let mut k = 1u32;
    loop {
        let id = (0x1000_0000u32.wrapping_shl(k) | 0x0100_0000u32.wrapping_shl(group))
            .wrapping_add(1u32.wrapping_shl(channel));
        // By address, so the call log matches the old body's `PATH_GetTrackStream` calls.
        if (crate::path_platform::call_path_get_track_stream(c, id)? as i32) >= 0
            && let Some(status) = path_track_status(c, sx(id))?
            && status.played_node >= 0
        {
            return Ok(id);
        }
        if k == 0 {
            return Ok(0);
        }
        k -= 1;
        if event_due(c) {
            deliver_event_here(c, 0x003d_53f0);
        }
    }
}

// --- PATH_SkipRemainingActions. ----------------------------------------------------------------

/// `void PATH_SkipRemainingActions(PathAction* first, PathAction* last)` (0x3d0c20): walks
/// 16-byte actions from `first + 0x10` while not past `last` (unsigned 64-bit), setting bit 26
/// in each action's flags word (`+8`) until one whose `+9` byte is 1.
pub fn path_skip_remaining_actions(c: &mut Cpu, first: u32, last: u64) {
    let mut action = sx(first.wrapping_add(0x10));
    if last < action {
        return;
    }
    if c.lbu((action as u32).wrapping_add(9)) == 1 {
        return;
    }
    let mut flags = c.lw((action as u32).wrapping_add(8));
    loop {
        c.sw(
            (action as u32).wrapping_add(8),
            flags | PATH_SKIP_FLAG as u64,
        );
        action = sx((action as u32).wrapping_add(0x10));
        if last < action {
            return;
        }
        let stop = c.lbu((action as u32).wrapping_add(9));
        if stop != 1 {
            flags = c.lw((action as u32).wrapping_add(8));
            if event_due(c) {
                deliver_event_here(c, 0x003d_0c48);
            }
            continue;
        }
        return;
    }
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_path_track_get_beat_pos(c: &mut Cpu) {
    adapt(c, e_path_track_get_beat_pos)
}

fn e_path_track_get_beat_pos(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        path_track_get_beat_pos(c, a.w(0), a.w(1)).map(|beat| beat as u32)?,
    ))
}

fn a_path_track_get_beat(c: &mut Cpu) {
    adapt(c, e_path_track_get_beat)
}

fn e_path_track_get_beat(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_track_get_beat(c, a.w(0), a.w(1))?))
}

fn a_path_find_playing_track_id(c: &mut Cpu) {
    adapt(c, e_path_find_playing_track_id)
}

fn e_path_find_playing_track_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_find_playing_track_id(c, a.w(0), a.w(1))?))
}

fn a_path_post_node_events(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let node = arg64(c, 0);
    if let Ok(event) = path_post_node_events(c, node) {
        c.g[RA][0] = ra;
        c.g[V0][0] = event;
        ret(c);
    }
}

fn a_path_calc_node_repeat_count(c: &mut Cpu) {
    adapt(c, e_path_calc_node_repeat_count)
}

fn e_path_calc_node_repeat_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_calc_node_repeat_count(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_path_find_track_info(c: &mut Cpu) {
    adapt(c, e_path_find_track_info)
}

fn e_path_find_track_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_find_track_info(c, a.d(0))))
}

fn a_path_set_fade_time(c: &mut Cpu) {
    adapt(c, e_path_set_fade_time)
}

fn e_path_set_fade_time(c: &mut Cpu, a: &Args) -> Done {
    path_set_fade_time(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_path_set_fade_curve(c: &mut Cpu) {
    adapt(c, e_path_set_fade_curve)
}

fn e_path_set_fade_curve(c: &mut Cpu, a: &Args) -> Done {
    path_set_fade_curve(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_path_track_fade_volume(c: &mut Cpu) {
    adapt(c, e_path_track_fade_volume)
}

fn e_path_track_fade_volume(c: &mut Cpu, a: &Args) -> Done {
    path_track_fade_volume(c, a.w(0), a.w(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_path_track_set_aux_send_fade(c: &mut Cpu) {
    adapt(c, e_path_track_set_aux_send_fade)
}

fn e_path_track_set_aux_send_fade(c: &mut Cpu, a: &Args) -> Done {
    path_track_set_aux_send_fade(c, a.w(0), a.w(1), a.d(3));
    Ok(Out::VOID)
}

fn a_path_track_start_volume_fade(c: &mut Cpu) {
    adapt(c, e_path_track_start_volume_fade)
}

fn e_path_track_start_volume_fade(c: &mut Cpu, a: &Args) -> Done {
    path_track_start_volume_fade(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_path_track_start_aux_send_fade(c: &mut Cpu) {
    adapt(c, e_path_track_start_aux_send_fade)
}

fn e_path_track_start_aux_send_fade(c: &mut Cpu, a: &Args) -> Done {
    path_track_start_aux_send_fade(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_path_track_start_fade3(c: &mut Cpu) {
    adapt(c, e_path_track_start_fade3)
}

fn e_path_track_start_fade3(c: &mut Cpu, a: &Args) -> Done {
    path_track_start_fade3(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_path_skip_remaining_actions(c: &mut Cpu) {
    adapt(c, e_path_skip_remaining_actions)
}

fn e_path_skip_remaining_actions(c: &mut Cpu, a: &Args) -> Done {
    path_skip_remaining_actions(c, a.w(0), a.d(1));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// PATH_SkipRemainingActions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_skip_remaining_actions(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d0c20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_skip_remaining_actions)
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
        path_skip_remaining_actions(c, x0, ssx3_ee_rt::cpu::sx(x1));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackGetBeatPos called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_get_beat_pos(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d32b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_get_beat_pos)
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
        let r = path_track_get_beat_pos(c, x0, x1);
        done_u32(c, ra, r.map(|beat| beat as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_FindTrackInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_find_track_info(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d4a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_find_track_info)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = path_find_track_info(c, ssx3_ee_rt::cpu::sx(x0));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackStartVolumeFade called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_start_volume_fade(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_start_volume_fade)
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
        let r = path_track_start_volume_fade(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackStartAuxSendFade called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_start_aux_send_fade(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d63f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_start_aux_send_fade)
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
        let r = path_track_start_aux_send_fade(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackStartFade3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_start_fade3(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d6448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_start_fade3)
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
        let r = path_track_start_fade3(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003d_32b8,
        a_path_track_get_beat_pos,
        "PATH_TrackGetBeatPos",
    ),
    (
        0x003d_3658,
        a_path_calc_node_repeat_count,
        "PATH_CalcNodeRepeatCount",
    ),
    (0x003d_4050, a_path_post_node_events, "PATH_PostNodeEvents"),
    (0x003d_4a50, a_path_find_track_info, "PATH_FindTrackInfo"),
    (0x003d_6108, a_path_set_fade_time, "PATH_SetFadeTime"),
    (0x003d_61e8, a_path_set_fade_curve, "PATH_SetFadeCurve"),
    (
        0x003d_6318,
        a_path_track_fade_volume,
        "PATH_TrackFadeVolume",
    ),
    (
        0x003d_6360,
        a_path_track_set_aux_send_fade,
        "PATH_TrackSetAuxSendFade",
    ),
    (
        0x003d_6378,
        a_path_track_start_volume_fade,
        "PATH_TrackStartVolumeFade",
    ),
    (
        0x003d_63f8,
        a_path_track_start_aux_send_fade,
        "PATH_TrackStartAuxSendFade",
    ),
    (
        0x003d_6448,
        a_path_track_start_fade3,
        "PATH_TrackStartFade3",
    ),
    (
        0x003d_0c20,
        a_path_skip_remaining_actions,
        "PATH_SkipRemainingActions",
    ),
    (0x003d_4900, a_path_track_get_beat, "PATH_TrackGetBeat"),
    (
        0x003d_53b8,
        a_path_find_playing_track_id,
        "PATH_FindPlayingTrackId",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use crate::driver_fakes::{self, BASE, LOCK, Row, Script, UNLOCK};
    use crate::path_fakes::{self, TRACK};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2290;
    const MAGIC: u32 = 0x5e20_001a;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;

    const CFG_BEAT: u32 = 0x00;
    const CFG_W0: u32 = 0x04;
    const CFG_W1: u32 = 0x08;
    const CFG_W6: u32 = 0x0c;
    const CFG_SELECT_FIRST: u32 = 0x10;
    const CFG_SELECT_ROW: u32 = 0x14;
    const CFG_SELECT_MASK: u32 = 0x18;
    const CFG_SELECTED_MAP: u32 = 0x1c;
    const CFG_VOL_ANS: u32 = 0x20;
    const CFG_AUX_ANS: u32 = 0x24;
    const CFG_FADE_ANS: u32 = 0x28;

    const MAP_OBJ: u32 = FIX + 0x8000;
    const NODE_OBJ: u32 = FIX + 0x1200;
    const COUNT_OBJ: u32 = FIX + 0x1300;
    const NODE_TABLE: u32 = FIX + 0x1400;
    const INDEX_TABLE: u32 = FIX + 0x1500;
    const PATTERN_TABLE: u32 = FIX + 0x1600;
    const TRACK_OBJ: u32 = FIX + 0x2000;
    const MAP_A: u32 = FIX + 0x3000;
    const MAP_B: u32 = FIX + 0x3100;
    const ACTIONS: u32 = FIX + 0x4000;
    const INFO_TABLES: u32 = FIX + 0x6000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[(r.next_u32() as usize) % of.len()]
    }

    fn ret_sx(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*
        };
    }

    gated_fakes! {
        fake_track_get_beat_pos s14 OVERRIDE_003D32B8 f_003d32b8__generated |c| {
            let ptr = c.g[A1][0] as u32;
            if ptr != 0 {
                let w0 = c.bus.read32(CFG + CFG_W0);
                let w1 = c.bus.read32(CFG + CFG_W1);
                let w6 = c.bus.read32(CFG + CFG_W6);
                c.bus.write32(ptr, w0);
                c.bus.write32(ptr.wrapping_add(4), w1);
                c.bus.write32(ptr.wrapping_add(0x18), w6);
            }
            let v = c.bus.read32(CFG + CFG_BEAT);
            ret_sx(c, v);
        };
        fake_select_map s14 OVERRIDE_003D5450 f_003d5450__generated |c| {
            let idx = c.g[A0][0] as u32;
            let v = if idx == 0xffff_ffff {
                c.bus.read32(CFG + CFG_SELECT_FIRST)
            } else {
                let mask = c.bus.read32(CFG + CFG_SELECT_MASK);
                let ans = if ((mask >> (idx & 7)) & 1) != 0 {
                    c.bus.read32(CFG + CFG_SELECT_ROW)
                } else {
                    0
                };
                if ans != 0 {
                    let map = c.bus.read32(CFG + CFG_SELECTED_MAP);
                    c.bus.write32(PATH_CURRENT_MAP, map);
                }
                ans
            };
            ret_sx(c, v);
        };
        fake_plat_fade_volume s08 OVERRIDE_002AF608 f_002af608__generated |c| {
            let v = c.bus.read32(CFG + CFG_FADE_ANS);
            ret_sx(c, v);
        };
        fake_get_track_volume s08 OVERRIDE_002AF428 f_002af428__generated |c| {
            let v = c.bus.read32(CFG + CFG_VOL_ANS);
            ret_sx(c, v);
        };
        fake_get_aux_send s08 OVERRIDE_002AF4B0 f_002af4b0__generated |c| {
            let v = c.bus.read32(CFG + CFG_AUX_ANS);
            ret_sx(c, v);
        };
        fake_get_track_handle s08 OVERRIDE_002AF480 f_002af480__generated |c| {
            let v = c.bus.read32(CFG + CFG_AUX_ANS);
            ret_sx(c, v);
        };
    }

    fn arm(c: &mut Cpu) {
        hook(0x003d_32b8, fake_track_get_beat_pos);
        hook(0x003d_5450, fake_select_map);
        hook(0x002a_f608, fake_plat_fade_volume);
        hook(0x002a_f428, fake_get_track_volume);
        hook(0x002a_f4b0, fake_get_aux_send);
        hook(0x002a_f480, fake_get_track_handle);
        c.bus.write32(GATE, MAGIC);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[ssx3_ee_rt::cpu::reg::RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[ssx3_ee_rt::cpu::reg::RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- PATH_TrackGetBeatPos. -----------------------------------------------------------------

    /// The record, in fixture memory.
    const POSITION: u32 = BASE + 0xf000;

    /// A track in a node of a random grid, over every platform player; one seed in eight without
    /// a record.
    fn beat_pos_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        path_fakes::map(c, r);
        path_fakes::player(c, r, s, 5, seed % path_fakes::PLAYER_SHAPES);
        path_fakes::track(c, r, TRACK, 5);
        fill(c, r, POSITION, 8);
        c.g[A0][0] = driver_fakes::pointer(r, TRACK);
        c.g[A1][0] = if r.next_u32() % 8 == 0 {
            0
        } else {
            sx(POSITION)
        };
    }

    const BEAT_POS: Row = Row {
        entry: 0x003d_32b8,
        table: TYPED,
        seeds: 1800,
        unwind_seeds: 27,
        fixture: beat_pos_fixture,
        exits: &[
            (&[], Some(0)),
            (&[LOCK, UNLOCK], Some(0)),
            (&[LOCK, SNDSTRM_GET_VOLUME, UNLOCK], None),
        ],
        kept: &[],
        watch: &[path_fakes::PLAYERS, path_fakes::GLOBALS],
    };
    const SNDSTRM_GET_VOLUME: u32 = 0x003b_7f18;

    #[test]
    fn path_track_get_beat_pos_boundary() {
        driver_fakes::check(BEAT_POS);
    }

    #[test]
    fn beat_pos_matches_pointer() {
        // Outside the memory that is compared.
        const OUT: u32 = BASE + 0x1_0000;
        for seed in 0..BEAT_POS.seeds {
            let by_value = driver_fakes::run_form(BEAT_POS, seed, |c| {
                let track = arg(c, 0);
                let pos = beat_pos(c, track).unwrap();
                let grid = u32::from(pos.beats) | u32::from(pos.beat_unit) << 4;
                let first = 0xabcd_0000 | (pos.beat as u32 & 0xff) << 8 | grid;
                [
                    pos.beat as u32,
                    first,
                    pos.beat_ms,
                    pos.bar_ms,
                    pos.length_ms,
                    pos.to_beat_ms,
                    pos.to_bar_ms,
                    pos.remaining_ms,
                ]
            });
            let by_pointer = driver_fakes::run_form(BEAT_POS, seed, |c| {
                for at in 0..7 {
                    put32(c, OUT + 4 * at, 0xabcd_ef12);
                }
                let track = arg(c, 0);
                let beat = path_track_get_beat_pos(c, track, OUT).unwrap();
                let word = |c: &mut Cpu, at: u32| rd32(c, OUT + 4 * at);
                let mut words = [beat as u32; 8];
                for (at, w) in (0..).zip(&mut words[1..]) {
                    *w = word(c, at);
                }
                words
            });
            assert!(by_value == by_pointer, "seed {seed}");
        }
    }

    // --- PATH_TrackGetBeat. --------------------------------------------------------------------
    // The beat record is `beat_pos`'s value: the same fixture as `PATH_TrackGetBeatPos` (a track in
    // a node over every platform player; one seed in eight without an out pointer), so the beat
    // is negative for some tracks (length 0, -1 to go) and not for others.

    #[test]
    fn path_track_get_beat_boundary() {
        driver_fakes::check(Row {
            entry: 0x003d_4900,
            ..BEAT_POS
        });
    }

    // --- PATH_FindPlayingTrackId. --------------------------------------------------------------
    // `PATH_status`'s record is `path_track_status`'s value. The fixture is `PATH_status`'s (PATH
    // on or off, busy or not, a track and its player in every shape); the group and channel are
    // any words (the shifts take their low five bits). Where PATH_status writes no record the
    // old body reads the stale word under its frame, which the fixture makes negative: "not
    // playing", as the typed side takes it. Which of the two ids (or none) is found follows the
    // stream and the played node each fixture gives.

    fn find_playing_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
        path_fakes::status(c, r, s);
        path_fakes::stale_word(c, 0x90, 0x8000_0000);
        c.g[A0][0] = driver_fakes::rand64(r);
        c.g[A1][0] = driver_fakes::rand64(r);
    }

    #[test]
    fn path_find_playing_track_id_boundary() {
        driver_fakes::check(Row {
            entry: 0x003d_53b8,
            table: TYPED,
            seeds: 1800,
            unwind_seeds: 45,
            fixture: find_playing_fixture,
            exits: &[],
            kept: &[],
            watch: &[path_fakes::GLOBALS],
        });
    }

    // --- PATH_PostNodeEvents. ------------------------------------------------------------------

    /// A node without a record, without a track, and with one, with and without a master.
    fn post_events_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        path_fakes::map(c, r);
        path_fakes::player(c, r, s, 5, seed % path_fakes::PLAYER_SHAPES);
        path_fakes::track(c, r, TRACK, 5);
        path_fakes::event_queue(s);
        for slot in 0..32 {
            let track = driver_fakes::pick(r, &[TRACK, TRACK, TRACK, 0]);
            put32(c, path_fakes::MAP + MAP_TRACKS + 4 * slot, track);
        }
        let master = driver_fakes::pick(r, &[9, 2, 0, u32::MAX]);
        for slot in [0, 2, 9] {
            put32(c, path_fakes::MAP + MAP_TRACKS + 4 * slot, TRACK);
        }
        put32(c, path_fakes::MAP + MAP_MASTER, master);
        let node = r.next_u32() % path_fakes::NODE_COUNT;
        if seed % 16 == 0 {
            let offsets = c.bus.read32(path_fakes::MAP + MAP_INDEX_TABLE);
            c.bus.write16(offsets + 2 * node, 0);
            put32(c, path_fakes::MAP + MAP_NODE_TABLE, 0);
        }
        c.g[A0][0] = driver_fakes::pointer(r, node);
    }

    #[test]
    fn path_post_node_events_boundary() {
        const POSTED: [u32; 3] = [PATH_QUEUE_APPEND, PATH_COPY_EVENT, PATH_ADD_EVENT_TO_MAPS];
        driver_fakes::check(Row {
            entry: 0x003d_4050,
            table: TYPED,
            seeds: 1800,
            unwind_seeds: 45,
            fixture: post_events_fixture,
            exits: &[
                (&[], Some(0)),
                (&[MEMSET, MEMSET, POSTED[0], POSTED[1], POSTED[2]], None),
                (
                    &[
                        MEMSET,
                        MEMSET,
                        PATH_QUEUE_APPEND,
                        POSTED[0],
                        POSTED[1],
                        POSTED[2],
                    ],
                    None,
                ),
            ],
            kept: &[],
            watch: &[path_fakes::PLAYERS, path_fakes::GLOBALS],
        });
    }

    // --- PATH_CalcNodeRepeatCount. -------------------------------------------------------------

    #[test]
    fn repeat_count_matches_pointer() {
        const OUT: u32 = BASE + 0x1_0000;
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            beat_pos_fixture(c, r, s, seed);
            let playing = driver_fakes::pick(r, &[0, 1, 1, 1]);
            put32(c, TRACK + TRACK_PRESENCE, playing);
            c.g[A0][0] = sx(path_fakes::node_at(c, seed % path_fakes::NODE_COUNT));
            c.g[A1][0] = if seed % 8 == 0 { 0 } else { sx(TRACK) };
        }
        let row = Row {
            fixture,
            ..BEAT_POS
        };
        for seed in 0..row.seeds {
            let by_value = driver_fakes::run_form(row, seed, |c| {
                let (node, track) = (arg(c, 0), arg(c, 1));
                let (plays, pos) = repeat_count(c, node, track).unwrap();
                let words = pos.map(|pos| (pos.beat_ms, pos.to_beat_ms, pos.remaining_ms));
                (plays, words)
            });
            let by_pointer = driver_fakes::run_form(row, seed, |c| {
                let (node, track) = (arg(c, 0), arg(c, 1));
                put32(c, OUT + BEATPOS_BAR_MS, 0x5a5a_5a5a);
                put32(c, OUT + BEATPOS_LENGTH_MS, 0x5a5a_5a5a);
                put32(c, OUT, 0);
                let plays = path_calc_node_repeat_count(c, node, track, OUT).unwrap();
                let written = track != 0 && rd32(c, TRACK + TRACK_PRESENCE) != 0;
                let words = [BEATPOS_BEAT_MS, BEATPOS_TO_BEAT_MS, BEATPOS_REMAINING_MS];
                let [beat, to_beat, remaining] = words.map(|at| rd32(c, OUT + at));
                (plays, written.then_some((beat, to_beat, remaining)))
            });
            assert!(by_value == by_pointer, "seed {seed}");
        }
    }

    // Branches: mode 0x100 with n = 0 and nonzero, beat positive/negative/wrapping; mode 0x200
    // with divisor 0 and nonzero (count[1] / count[6]), node nibbles; mode 0x300 and other modes;
    // no track and track with +0x30 zero; call passes track/count and reads the count words the
    // callee wrote (the count pointer is a caller argument, not private stack scratch).

    wrapped!(new_calc_repeat, a_path_calc_node_repeat_count);

    #[test]
    fn path_calc_node_repeat_count_boundary() {
        run(new_calc_repeat, 0x003d_3658, 96, &|c, r, seed| {
            fill(c, r, MAP_OBJ, 0x80 / 4);
            fill(c, r, NODE_OBJ, 0x20 / 4);
            fill(c, r, COUNT_OBJ, 0x20 / 4);
            fill(c, r, NODE_TABLE, 0x100 / 4);
            fill(c, r, PATTERN_TABLE, 0x40 / 4);
            put32(c, MAP_OBJ + 0x34, NODE_TABLE);
            put32(c, MAP_OBJ + 0x38, INDEX_TABLE);
            put32(c, MAP_OBJ + 0x50, PATTERN_TABLE);
            put32(c, PATH_CURRENT_MAP, MAP_OBJ);
            let idx = 1 + (seed % 7);
            let entry = seed % 8;
            c.bus
                .write16(INDEX_TABLE + 2 * idx, (entry & 0x7fff) as u16);
            c.bus.write16(NODE_OBJ, 0);
            let mode = match seed % 8 {
                0 => 0,
                1 => 0x100,
                2 => 0x200,
                3 => 0x300,
                4 => 0x100,
                5 => 0x200,
                6 => 0x300,
                _ => 0x40,
            };
            put32(
                c,
                NODE_TABLE + 4 * entry + 8,
                mode | (r.next_u32() & !0x300),
            );
            // No track is no track, whatever is in low memory.
            put32(c, TRACK_PRESENCE, 1);
            put32(c, NODE_OBJ + 4, r.next_u32());
            put32(c, NODE_OBJ + 8, (idx << 20) | (r.next_u32() & 0xf_ffff));
            let track = if seed % 6 == 0 { 0 } else { TRACK_OBJ };
            if track != 0 {
                fill(c, r, track, 0x40 / 4);
                put32(
                    c,
                    track + 0x30,
                    if seed % 6 == 1 { 0 } else { 1 + r.next_u32() },
                );
            }
            let rand_beat = r.next_u32();
            put32(
                c,
                CFG + CFG_BEAT,
                pick(r, &[0, 1, 5, 0xffff_ffff, 0x8000_0000, rand_beat]),
            );
            put32(c, CFG + CFG_W0, r.next_u32());
            let rand_div = r.next_u32();
            put32(
                c,
                CFG + CFG_W1,
                pick(r, &[0, 1, 2, 5, 0xffff_ffff, rand_div]),
            );
            put32(c, CFG + CFG_W6, r.next_u32());
            c.g[A0][0] = sx(NODE_OBJ);
            c.g[A1][0] = sx(track);
            c.g[A2][0] = sx(COUNT_OBJ);
        });
    }

    // --- PATH_FindTrackInfo. -------------------------------------------------------------------
    // Branches: record table pointer zero, loaded word zero, mask missing high part (T2) or mid
    // nibble (T1), low 24 bits zero (scan to 24), lowest set bit at 0..23, found and no match;
    // noncanonical key high words covered by the 64-bit mask AND; no calls (leaf).

    wrapped!(new_find_info, a_path_find_track_info);

    #[test]
    fn path_find_track_info_boundary() {
        run_leaf(new_find_info, 0x003d_4a50, 140, &|c, r, seed| {
            let nibbles = match seed % 5 {
                0 => 0u32,
                1 => 0x1100_0000,
                2 => 0x0f00_0000,
                3 => 0x1100_0000,
                _ => 0x1000_0000,
            };
            let high = match seed % 4 {
                1 => 0x0000_0001_0000_0000u64,
                2 => (r.next_u32() as u64) << 32,
                3 => 0x0000_0002_0000_0000u64,
                _ => 0,
            };
            let low24 = match seed % 7 {
                0 => 0u32,
                1 => 1u32 << ((seed / 7) % 24),
                2 => 0x0080_0000u32,
                3 => 1u32 << (r.next_u32() % 24),
                _ => r.next_u32() & 0x00ff_ffff,
            };
            let key = high | nibbles as u64 | low24 as u64;
            for i in 0..4u32 {
                let rec = 0x0051_7644 + i * 0x928;
                let tbl = INFO_TABLES + i * 0x80;
                for k in 0..24u32 {
                    put32(c, tbl + 4 * k, r.next_u32());
                }
                let force = i == 3 && seed % 3 == 0;
                let table_ptr = if force || (seed / (2 + i)) % 5 != 0 {
                    tbl
                } else {
                    0
                };
                let loaded = if force || (seed / (3 + i)) % 7 != 0 {
                    1
                } else {
                    0
                };
                let mask = if force {
                    0xffff_ffff
                } else {
                    match (seed + i) % 6 {
                        0 => 0,
                        1 => nibbles & 0x0f00_0000,
                        2 => nibbles ^ 0x1000_0000,
                        3 => 0xffff_ffff,
                        4 => 0x8000_0000,
                        _ => r.next_u32(),
                    }
                };
                put32(c, rec - 4, mask);
                put32(c, rec, loaded);
                put32(c, rec + 0x8f0, table_ptr);
            }
            c.g[A0][0] = key;
        });
    }

    // --- PATH_SetFadeTime / PATH_SetFadeCurve. -------------------------------------------------
    // Branches: path disabled; current map id set; first PATH_SelectMap(-1) fails; a row not
    // loaded, loaded with nonmatching mask, loaded with matching mask and SelectMap(row) zero or
    // nonzero (current map reloaded from 0x44f420 after the call); mask arg zero and nonmatching
    // nibbles; loop end clears current id and current map. The fake also repoints the current map
    // so the store ordering after the call is checked.

    fn set_fade_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, MAP_A, 0x40 / 4);
        fill(c, r, MAP_B, 0x40 / 4);
        put32(c, CFG + CFG_SELECT_FIRST, if seed % 7 == 0 { 0 } else { 1 });
        put32(c, CFG + CFG_SELECT_ROW, 1);
        put32(c, CFG + CFG_SELECT_MASK, r.next_u32() | 1);
        put32(c, CFG + CFG_SELECTED_MAP, MAP_B);
        c.bus
            .write8(PATH_ENABLED, if seed % 5 == 0 { 0 } else { 1 });
        put32(
            c,
            PATH_CURRENT_ID,
            if seed % 4 == 1 { r.next_u32() | 1 } else { 0 },
        );
        put32(c, PATH_CURRENT_MAP, MAP_A);
        for i in 0..4u32 {
            let row = PATH_MAPS + i * PATH_MAP_SIZE;
            let loaded = if (seed >> i) & 1 == 0 { 0 } else { 1 };
            let mask_word = match (seed + i) % 5 {
                0 => 0,
                1 => 0x0100_0000 | (r.next_u32() & 0xffff),
                2 => r.next_u32() | 0x0100_0000,
                3 => 0x0100_0000,
                _ => r.next_u32(),
            };
            put32(c, row + 0x30, mask_word);
            put32(c, row + 0x34, loaded);
        }
        let (mask, value) = match seed % 6 {
            0 => (0u32, r.next_u32()),
            1 => (0x0100_0000u32, r.next_u32()),
            2 => (0x0f00_0000u32, r.next_u32()),
            3 => (0x1100_0000u32, r.next_u32()),
            4 => (0xf000_0000u32, r.next_u32()),
            _ => (r.next_u32() & 0x0f00_0000, r.next_u32()),
        };
        c.g[A0][0] = sx(mask);
        c.g[A1][0] = sx(value);
        c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.g[A3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
    }

    #[test]
    fn path_set_fade_time_boundary() {
        run(a_path_set_fade_time, 0x003d_6108, 120, &|c, r, seed| {
            set_fade_fixture(c, r, seed)
        });
    }

    #[test]
    fn path_set_fade_curve_boundary() {
        run(a_path_set_fade_curve, 0x003d_61e8, 120, &|c, r, seed| {
            set_fade_fixture(c, r, seed)
        });
    }

    // --- PATH_TrackFadeVolume. -----------------------------------------------------------------
    // Branches: self level byte 0, positive, negative and -128; level 0/positive/negative/random
    // (signed 32-bit product wrap, signed division by 100); handle zero, high-bit set and
    // random; w (a2) sign-extended and noncanonical 64-bit (forwarded through call_full).

    #[test]
    fn path_track_fade_volume_boundary() {
        run(a_path_track_fade_volume, 0x003d_6318, 100, &|c, r, seed| {
            fill(c, r, TRACK_OBJ, 0x60 / 4);
            let self4 = match seed % 8 {
                0 => 0u8,
                1 => 1,
                2 => 0x7f,
                3 => 0x80,
                4 => 0xff,
                5 => 0x7e,
                _ => r.next_u32() as u8,
            };
            c.bus.write8(TRACK_OBJ + 4, self4);
            let handle = match seed % 4 {
                0 => 0u32,
                1 => r.next_u32(),
                2 => 0x8000_0000u32 | (r.next_u32() & 0xffff),
                _ => r.next_u32(),
            };
            put32(c, TRACK_OBJ + 0x54, handle);
            let level = match seed % 5 {
                0 => 0u32,
                1 => 0x7fff_ffff,
                2 => 0x8000_0000,
                3 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            let lo = r.next_u32();
            let w = if seed % 3 == 0 {
                ((r.next_u32() as u64) << 32) | lo as u64
            } else {
                sx(lo) as u64
            };
            put32(c, CFG + CFG_FADE_ANS, 0);
            c.g[A0][0] = sx(TRACK_OBJ);
            c.g[A1][0] = sx(level);
            c.g[A2][0] = w;
        });
    }

    // --- PATH_TrackSetAuxSendFade. -------------------------------------------------------------
    // Branches: ramp (a3, full 64-bit) non-negative and negative, including the sign bit in the
    // high word; target and ramp low bytes written to +0x16 and (conditionally) +0x15; leaf, no
    // calls.

    #[test]
    fn path_track_set_aux_send_fade_boundary() {
        run_leaf(
            a_path_track_set_aux_send_fade,
            0x003d_6360,
            80,
            &|c, r, seed| {
                fill(c, r, TRACK_OBJ, 0x20 / 4);
                let ramp = match seed % 5 {
                    0 => sx(r.next_u32() & 0x7fff_ffff) as u64,
                    1 => sx(r.next_u32() | 0x8000_0000) as u64,
                    2 => 0x8000_0000_0000_0000u64 | (r.next_u32() as u64),
                    3 => 0x0000_0001_0000_0000u64 | (r.next_u32() as u64),
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.g[A0][0] = sx(TRACK_OBJ);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A3][0] = ramp;
            },
        );
    }

    // --- PATH_TrackStartVolumeFade. ------------------------------------------------------------
    // Branches: straight line (only the constant 100 check is unreachable-false); the float
    // int->float->int truncation of the platform volume (0, small, 2^24+1, max/min int, random)
    // and target, tick stamp, ramp/target/current bytes. Calls PATH_PlatGetTrackVolume(handle).

    #[test]
    fn path_track_start_volume_fade_boundary() {
        run(
            a_path_track_start_volume_fade,
            0x003d_6378,
            80,
            &|c, r, seed| {
                fill(c, r, TRACK_OBJ, 0x60 / 4);
                put32(c, PATH_TICK_NOW, r.next_u32());
                put32(c, TRACK_OBJ + 0x54, r.next_u32());
                let vol = match seed % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x0100_0001,
                    4 => 0x7fff_ffff,
                    5 => 0x8000_0000,
                    6 => r.next_u32(),
                    _ => (r.next_u32() & 0xff) as i32 as u32,
                };
                put32(c, CFG + CFG_VOL_ANS, vol);
                let target = match seed % 6 {
                    0 => 0u32,
                    1 => 0x7fff_ffff,
                    2 => 0x8000_0000,
                    3 => 0x0100_0003,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = sx(TRACK_OBJ);
                c.g[A1][0] = sx(target);
                c.g[A2][0] = sx(r.next_u32());
            },
        );
    }

    // --- PATH_TrackStartAuxSendFade. -----------------------------------------------------------
    // Branches: straight line; tick/ramp before the query and target/current after; the query's
    // answer (zero, 1, -1, high-bit set, random) low byte stored at +0x14. Calls the aux query.

    #[test]
    fn path_track_start_aux_send_fade_boundary() {
        run(
            a_path_track_start_aux_send_fade,
            0x003d_63f8,
            60,
            &|c, r, seed| {
                fill(c, r, TRACK_OBJ, 0x60 / 4);
                put32(c, PATH_TICK_NOW, r.next_u32());
                put32(c, TRACK_OBJ + 0x54, r.next_u32());
                let ans = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, CFG + CFG_AUX_ANS, ans);
                c.g[A0][0] = sx(TRACK_OBJ);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
            },
        );
    }

    // --- PATH_TrackStartFade3. -----------------------------------------------------------------
    // Same straight-line shape on the `+0x18..+0x1e` field group; calls the handle query.

    #[test]
    fn path_track_start_fade3_boundary() {
        run(a_path_track_start_fade3, 0x003d_6448, 60, &|c, r, seed| {
            fill(c, r, TRACK_OBJ, 0x60 / 4);
            put32(c, PATH_TICK_NOW, r.next_u32());
            put32(c, TRACK_OBJ + 0x54, r.next_u32());
            let ans = match seed % 5 {
                0 => 0u32,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_AUX_ANS, ans);
            c.g[A0][0] = sx(TRACK_OBJ);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
        });
    }

    // --- PATH_SkipRemainingActions. ------------------------------------------------------------
    // Branches: last before first+0x10 (early return), stop byte 1 at first action (early
    // return), loop setting bit 26 and advancing while stop byte is 0 or 2, terminating on a
    // stop byte 1 or on last < action; last pointers before/at/inside/beyond the list and a
    // high-word (64-bit unsigned) last. Leaf, no calls.

    #[test]
    fn path_skip_remaining_actions_boundary() {
        run_leaf(
            a_path_skip_remaining_actions,
            0x003d_0c20,
            96,
            &|c, r, seed| {
                fill(c, r, ACTIONS, 0x240 / 4);
                for i in 0..36u32 {
                    let stop = match ((seed as usize) + i as usize) % 7 {
                        2 => 1u8,
                        6 => 2u8,
                        _ => 0u8,
                    };
                    c.bus.write8(ACTIONS + 16 * i + 9, stop);
                }
                let f = seed % 4;
                let first = ACTIONS + 16 * f;
                let last_idx = match (seed / 4) % 8 {
                    0 => f.saturating_sub(1),
                    1 => f + 1,
                    2 => f + 2,
                    3 => f + 5,
                    4 => f + 10,
                    5 => f + 17,
                    6 => f + 20,
                    _ => 0,
                };
                let last = if seed % 11 == 0 {
                    0x0000_0001_0000_0000u64 | (r.next_u32() as u64 & 0xffff)
                } else {
                    sx(ACTIONS + 16 * last_idx)
                };
                c.g[A0][0] = sx(first);
                c.g[A1][0] = last;
            },
        );
    }
}
