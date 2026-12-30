//! `bankmonitor_20` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-20`): the encoder
//! buffer setup, `PATH_status` (also as a value, [`path_track_status`]), the PATH
//! flag/version/callback/lookahead leaves, track preparation, the node and nearest-entry queries,
//! and the small receive-block / copy / scan helpers.
//!
//! Game state stays in guest RAM at its address and layout (the encoder buffer pointer at
//! `0x50ac68`, the scale source/destination tables at `0x44c700`/`0x44ca40`, the PATH globals
//! around `0x44f420`, `0x44f42c`, `0x44f430`, the receive globals at `0x529098`/`0x529140` and
//! the copy targets at `0x5271e8..0x5271f0`). Calls to every other function stay `gcall`s by
//! address, so the call logs and argument lanes match the generated bodies' (including
//! `PATH_TrackUnloadBank`, which forwards the selected request index in `a1` to its own unlock
//! helper, and the finisher's four lanes; `PATH_SelectMap` receives the pass-through `idx` and
//! `userHandle` lanes).
//!
//! Floats: `func_003BED30` fills its 24-entry scale table with `div.s` through `FpuF32::div`,
//! preserving the three quality brackets and their exact constant pairs.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! delivery at loop back edges beyond the old checks, stale argument registers for callees that
//! ignore them, and the `v0` leftovers of void functions. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::bankmonitor_2::plat_status;
use crate::call::Unwound;
use crate::call::gcall;
use crate::events::{deliver_event_here, event_due};
use crate::guest_call;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::pathfinder::read_track;

type R<T> = Result<T, Unwound>;

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- Guest functions still called by address. --------------------------------------------------

const PATH_SELECT_MAP: u32 = 0x003d_5450;
const PATH_FIND_TRACK: u32 = 0x003d_5290;
const PATH_FIND_MAP: u32 = 0x003d_4bb0;
const PATH_DEBUG_PRINTF: u32 = 0x003d_1658;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The encoder buffer pointer (`0x510000 - 0x5398`), the divided-scale source table
/// (`0x450000 - 0x3900`) and its destination (`0x450000 - 0x35c0`).
const MIX_STATE: u32 = 0x0050_ac68;
const MIX_SRC: u32 = 0x0044_c700;
const MIX_DST: u32 = 0x0044_ca40;
const MIX_SLOTS: u32 = 24;
/// The three scale brackets: `(start, end, multiplier bits, divisor bits, loop head)`.
const MIX_BRACKETS: [(u32, u32, u32, u32, u32); 3] = [
    (0, 5, 0x3b00_4020, 0x3c34_3900, 0x003b_efc8),
    (5, 14, 0x3c01_0204, 0x3d0f_5c40, 0x003b_f040),
    (14, MIX_SLOTS, 0x3d88_8889, 0x3e42_8f60, 0x003b_f0b8),
];
/// Mode 1 uses the first bracket for 14 slots and the second for the last 10.
const MIX_MODE1_BRACKETS: [(u32, u32, u32, u32, u32); 2] = [
    (0, 14, 0x3b00_4020, 0x3c34_3900, 0x003b_eee8),
    (14, MIX_SLOTS, 0x3c01_0204, 0x3d0f_5c40, 0x003b_ef60),
];

/// PATH globals: the player pointer (`0x450000 - 0xbe0`), the set-up flag
/// (`0x450000 - 0xbd4`) and the busy word (`0x450000 - 0xbd0`).
const PATH_PLAYER: u32 = 0x0044_f420;
const PATH_ENABLED: u32 = 0x0044_f42c;
const PATH_BUSY: u32 = 0x0044_f430;
/// The callback pair written by `PATH_SetUserCallback` (`0x450000 - 0xbdc`, `- 0xbd8`).
const PATH_CALLBACK_A: u32 = 0x0044_f424;
const PATH_CALLBACK_B: u32 = 0x0044_f428;
/// The PATH version string pointer (`0x450000 - 0x12b8`).
const PATH_VERSION_STRING: u32 = 0x0044_ed48;

/// A path player record's node data (`+0x34`), node index table (`+0x38`) and value array
/// (`+0x50`).
const PLAYER_DATA: u32 = 0x34;
const PLAYER_NODES: u32 = 0x38;
const PLAYER_VALUES: u32 = 0x50;
const DATA_NODE_COUNT: u32 = 0x12;

/// A track record's fields (`ssx3_game_base::pathfinder::PathTrack`, typed) where the fixtures
/// write them: the hand-off handle (`+0x54`) and the two pending counters (`+0x104`, `+0x108`).
/// The name at `+0x5c` (the start pointer the finisher gets) stays guest bytes.
#[cfg(test)]
const TRACK_HANDLE: u32 = 0x54;
#[cfg(test)]
const TRACK_START: u32 = 0x5c;
#[cfg(test)]
const TRACK_COUNTER_F104: u32 = 0x104;
#[cfg(test)]
const TRACK_COUNTER_F108: u32 = 0x108;

/// A request table's head (`u16` count at `+0`, `u16` type at `+2`, counters at `+4/+8`) and
/// its 12-byte entries from `+0xc`.
const INFO_COUNT: u32 = 0x0;
const INFO_TYPE: u32 = 0x2;
const INFO_COUNTER_F4: u32 = 0x4;
const INFO_COUNTER_F8: u32 = 0x8;
const INFO_ENTRIES: u32 = 0xc;
const INFO_ENTRY_SIZE: u32 = 0xc;

/// `fixup_copy_bytes` header fields and the uncached alias.
const FIXUP_ALIAS: u32 = 0x2000_0000;
const FIXUP_COUNT1: u32 = 0;
const FIXUP_COUNT2: u32 = 4;
const FIXUP_DST1: u32 = 8;
const FIXUP_DST2: u32 = 0xc;
const FIXUP_SRC1: u32 = 0x10;
const FIXUP_SRC2: u32 = 0x50;

/// `func_0040A440` globals and the three words it copies into them.
const COPY_TARGETS: [u32; 3] = [0x0052_71e8, 0x0052_71ec, 0x0052_71f0];
const COPY_SOURCES: [u32; 3] = [0, 4, 0x90];

/// `recv_info_copy` globals: the destination pointer (`0x530000 - 0x6f68`) and the received
/// block (`0x530000 - 0x6ec0`).
const RECV_INFO_DEST_PTR: u32 = 0x0052_9098;
const RECV_INFO_BLOCK: u32 = 0x0052_9140;
const RECV_INFO_DATA_OFFSET: u32 = 2;

// --- Encoder buffer setup. ---------------------------------------------------------------------

/// Divide slots `start..end` of the scale table: store the constant `f2_bits` at
/// `base + 0xc + 4*i`, read `MIX_SRC[4*i]`, divide by `f1_bits` through `div.s`, and store the
/// quotient at `MIX_DST[4*i]`.
fn mix_divide(c: &mut Cpu, base: u32, start: u32, end: u32, f2_bits: u32, f1_bits: u32, head: u32) {
    if start >= end {
        return;
    }
    let mut idx = start as i32;
    let mut dst = base.wrapping_add(0xc).wrapping_add(start.wrapping_mul(4));
    let mut src = MIX_SRC.wrapping_add(start.wrapping_mul(4));
    let mut out = MIX_DST.wrapping_add(start.wrapping_mul(4));
    loop {
        wr32(c, dst, f2_bits);
        idx = idx.wrapping_add(1);
        dst = dst.wrapping_add(4);
        let more = (idx as i64) < (end as i64);
        let x = rd32(c, src);
        src = src.wrapping_add(4);
        let q = FpuF32(x).div(FpuF32(f1_bits));
        wr32(c, out, q.0);
        out = out.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `int func_003BED30(int mode, int quality, void* buf)` (0x003bed30): set up the encoder's
/// 24-slot scale buffer at `buf` rounded up to 16 bytes: the mode/quality header, one block per
/// channel (4 for mode 1, 5 for mode 2, other modes return -1 after writing the size word),
/// six cleared words after the table, and the divided scales (quality below 0 or 101 and up
/// returns -2 after storing the aligned buffer pointer). The aligned pointer is also stored in
/// the global at `0x50ac68`.
pub fn func_003bed30(c: &mut Cpu, mode: u64, quality: u64, raw_buf: u32) -> u32 {
    let a2_m1 = raw_buf.wrapping_sub(1) | 0xf;
    let base = a2_m1.wrapping_add(1);
    wr32(c, MIX_STATE, base);
    let q = quality as i64;
    if q < 0 {
        return 0xffff_fffe;
    }
    let w: u32 = if q < 34 {
        0xe0
    } else if q < 67 {
        0x160
    } else if q < 101 {
        0x1e0
    } else {
        return 0xffff_fffe;
    };
    c.sh(base.wrapping_add(4), w as u64);
    let ch: u32 = if mode == 1 {
        4
    } else if mode == 2 {
        5
    } else {
        return 0xffff_ffff;
    };
    c.sb(base.wrapping_add(1), ch as u64);
    c.sb(base, mode);
    wr32(c, base.wrapping_add(8), 0);
    let mut t0 = a2_m1.wrapping_add(0x99);
    let mut j: u32 = 0;
    loop {
        let a0_m1 = t0.wrapping_sub(1) | 0xf;
        let t1 = j.wrapping_shl(2);
        let t0_new = a0_m1.wrapping_add(1);
        let v1 = base.wrapping_add(t1);
        let v0 = a0_m1.wrapping_add(0x1c);
        wr32(c, v1.wrapping_add(0x84), t0_new);
        let t0_next = (v0 | 0xf).wrapping_add(1);
        wr32(c, t0_new, t0_next);
        let w_now = c.lhu(base.wrapping_add(4)) as u32;
        let t0_after = t0_next.wrapping_add(w_now.wrapping_shl(2));
        if w_now != 0 {
            let t2 = t1;
            let mut k: i32 = 0;
            loop {
                let a1_off = (k as u32).wrapping_shl(2);
                k = k.wrapping_add(1);
                let a0_ptr = base.wrapping_add(t2);
                let block = rd32(c, a0_ptr.wrapping_add(0x84));
                let data_ptr = rd32(c, block);
                wr32(c, data_ptr.wrapping_add(a1_off), 0);
                let w_loop = c.lhu(base.wrapping_add(4)) as u32;
                let more = (k as i64) < (w_loop as i64);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x003b_ee30);
                    }
                    continue;
                } else {
                    break;
                }
            }
        }
        t0 = t0_after;
        j = sx(j.wrapping_add(1)) as u32;
        let ch_now = c.lbu(base.wrapping_add(1)) as u32;
        let more = (j as i64) < (ch_now as i64);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x003b_ede8);
            }
            continue;
        } else {
            break;
        }
    }
    let mut v0z = base.wrapping_add(0x80);
    let mut a3z: i32 = 5;
    loop {
        wr32(c, v0z, 0);
        a3z = a3z.wrapping_sub(1);
        let more = (a3z as i64) >= 0;
        v0z = v0z.wrapping_sub(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x003b_ee88);
            }
            continue;
        } else {
            break;
        }
    }
    if mode != 1 {
        for &(start, end, f2, f1, head) in MIX_BRACKETS.iter() {
            mix_divide(c, base, start, end, f2, f1, head);
        }
    } else {
        for &(start, end, f2, f1, head) in MIX_MODE1_BRACKETS.iter() {
            mix_divide(c, base, start, end, f2, f1, head);
        }
    }
    0
}

// --- PATH leaves. ------------------------------------------------------------------------------

/// `void PATH_SetFlagBit26IfReached(char* p, unsigned limit)` (0x003d0c78): when `p + 0x10` is
/// not above `limit` (unsigned whole-register compare), sets bit 26 of the word at `p + 0x18`.
pub fn path_set_flag_bit26_if_reached(c: &mut Cpu, p: u32, limit: u64) {
    let at = p.wrapping_add(0x10);
    let past_limit = limit < sx(at);
    if !past_limit {
        let word = rd32(c, at.wrapping_add(8)) | 0x0400_0000;
        wr32(c, at.wrapping_add(8), word);
    }
}

/// `int PATH_SetTrackLookahead(int mask, int value)` (0x003d15c8): stores `value & 0xffff` at
/// `+0x24` of the channel that `PATH_FindTrack` returns; -8 when there is no channel, else 0.
pub fn path_set_track_lookahead(c: &mut Cpu, mask: u32, value: u64) -> R<u32> {
    let channel = crate::bankmonitor_3::call_path_find_track(c, mask)?;
    let v = (value & 0xffff) as u32;
    if channel == 0 {
        Ok(0xffff_fff8)
    } else {
        wr32(c, channel.wrapping_add(0x24), v);
        Ok(0)
    }
}

/// `PATH_ReturnArg` (0x003d16e0): returns the whole 64-bit `a0`.
pub fn path_return_arg(_c: &mut Cpu, value: u64) -> u64 {
    value
}

/// `PATH_SetUserCallback` (0x003d3018): stores the callback and its argument in the two PATH
/// globals (`0x44f424`, `0x44f428`).
pub fn path_set_user_callback(c: &mut Cpu, callback: u32, arg_value: u32) {
    wr32(c, PATH_CALLBACK_A, callback);
    wr32(c, PATH_CALLBACK_B, arg_value);
}

/// `const char* PATH_GetVersionString(void)` (0x003d32a8): the constant string pointer at
/// `0x44ed48`.
pub fn path_get_version_string(_c: &mut Cpu) -> u32 {
    PATH_VERSION_STRING
}

// --- PATH_status. ------------------------------------------------------------------------------

/// PATH's debug flags; 0x100 prints a track whose history lacks the handle it plays, with
/// `HANDLE_FORMAT`.
const PATH_DEBUG_FLAGS: u32 = 0x0044_f43c;
const DEBUG_STATUS: u32 = 0x100;
const HANDLE_FORMAT: u32 = 0x0049_5b10;

/// The track's second name (guest bytes, printed by pointer); the history (`PathTrack::req_table`,
/// as many entries as bits 14 to 18 of its flags say) is where the fixtures write it.
const TRACK_NAME: u32 = 0xdc;
#[cfg(test)]
const TRACK_HISTORY: u32 = 0xfc;
/// A history entry: the node, its length, how often it was to be played, and the handle.
const HISTORY_ENTRY_SIZE: u32 = 0x10;
const HISTORY_PLAYS: u32 = 8;
const HISTORY_HANDLE: u32 = 0xc;
/// A node's grid: bits 20 to 23 are its rows, 24 to 27 the beats in one.
const NODE_GRID: u32 = 4;

const NOT_READY: i32 = -18;
const NO_TRACK: i32 = -8;

/// `PATH_status`'s record. Times are in milliseconds; the words at `+4` and `+0x28` stay -1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PathStatus {
    /// The node of the sound that plays, from the track's history, and how often it is to play.
    pub played_node: i32,
    pub plays: i32,
    pub length_ms: u32,
    pub row_ms: u32,
    pub beat_ms: u32,
    pub remaining_ms: u32,
    pub to_row_ms: u32,
    pub to_beat_ms: u32,
    /// The node the track is in.
    pub node: i32,
}

impl PathStatus {
    const NONE: Self = Self {
        played_node: -1,
        plays: -1,
        length_ms: 0,
        row_ms: 0,
        beat_ms: 0,
        remaining_ms: 0,
        to_row_ms: 0,
        to_beat_ms: 0,
        node: -1,
    };

    fn store(&self, c: &mut Cpu, out: u32) {
        let words = [
            self.played_node as u32,
            u32::MAX,
            self.plays as u32,
            self.length_ms,
            self.row_ms,
            self.beat_ms,
            self.remaining_ms,
            self.to_row_ms,
            self.to_beat_ms,
            self.node as u32,
            u32::MAX,
        ];
        for (at, word) in (0..).step_by(4).zip(words) {
            wr32(c, out.wrapping_add(at), word);
        }
    }
}

/// `int PATH_status(int id, PATHSTATUS* out)` (0x3d11b8): the handle that track `id` plays and
/// where it is, or -8 without one. -18, with nothing in `out`, while PATH is off or works on a
/// map.
pub fn path_status(c: &mut Cpu, id: u64, out: u32) -> R<i32> {
    if !select_first_map(c)? {
        return Ok(NOT_READY);
    }
    PathStatus::NONE.store(c, out);
    let found = find_status(c, id)?;
    found.status.store(c, out);
    end_status(c, &found)
}

/// [`path_status`] for typed callers, without the code: `None` where the game writes no record.
pub(crate) fn path_track_status(c: &mut Cpu, id: u64) -> R<Option<PathStatus>> {
    if !select_first_map(c)? {
        return Ok(None);
    }
    let found = find_status(c, id)?;
    end_status(c, &found)?;
    Ok(Some(found.status))
}

fn select_first_map(c: &mut Cpu) -> R<bool> {
    if c.lbu(PATH_ENABLED) == 0 || rd32(c, PATH_BUSY) != 0 {
        return Ok(false);
    }
    Ok(guest_call::call_words(c, PATH_SELECT_MAP, &[u64::MAX])? != 0)
}

struct FoundStatus {
    status: PathStatus,
    code: i32,
    /// The track, if its history lacks what it plays.
    unknown_to: Option<u32>,
}

fn find_status(c: &mut Cpu, id: u64) -> R<FoundStatus> {
    let mut found = FoundStatus {
        status: PathStatus::NONE,
        code: NO_TRACK,
        unknown_to: None,
    };
    let track = guest_call::call_words(c, PATH_FIND_TRACK, &[id])?;
    if track == 0 {
        return Ok(found);
    }
    let track = track as u32;
    if guest_call::call_words(c, PATH_FIND_MAP, &[id & 0xffff_ffff_ff00_0000])? == 0 {
        return Ok(found);
    }
    let platform = read_track(c, track, |t| t.handle);
    let Some(plays) = plat_status(c, platform)? else {
        return Ok(found);
    };
    found.code = plays.handle;
    if plays.handle < 0 {
        return Ok(found);
    }
    let status = &mut found.status;
    status.remaining_ms = plays.remaining_ms;
    status.length_ms = plays.elapsed_ms.wrapping_add(plays.remaining_ms);
    status.node = read_track(c, track, |t| t.node).into();

    let entries = |c: &mut Cpu| read_track(c, track, |t| t.flags) >> 14 & 0x1f;
    let history = |c: &mut Cpu| read_track(c, track, |t| t.req_table);
    let mut entry = 0;
    let mut more = entries(c) != 0;
    // Each turn goes by the map and the history from before its event.
    let map = rd32(c, PATH_PLAYER);
    let mut searched = history(c);
    while more {
        let offset = entry * HISTORY_ENTRY_SIZE;
        let at = searched.wrapping_add(offset);
        if rd32(c, at.wrapping_add(HISTORY_HANDLE)) as i32 == plays.handle {
            status.played_node = rd32(c, at) as i32;
            let at = history(c).wrapping_add(offset);
            status.plays = rd32(c, at.wrapping_add(HISTORY_PLAYS)) as i32;
            set_grid_times(c, map, status);
            return Ok(found);
        }
        entry += 1;
        more = entry < entries(c);
        searched = history(c);
        if more && event_due(c) {
            deliver_event_here(c, 0x003d_12e8);
        }
    }
    found.unknown_to = Some(track);
    Ok(found)
}

/// Fills in the lengths of the rows and beats of the node that plays, and what is left of them.
fn set_grid_times(c: &mut Cpu, map: u32, status: &mut PathStatus) {
    let nodes = rd32(c, map.wrapping_add(PLAYER_NODES));
    let node = c.lh(nodes.wrapping_add((status.played_node as u32).wrapping_shl(1))) as u32;
    let node = rd32(c, map.wrapping_add(PLAYER_DATA)).wrapping_add(node.wrapping_shl(2));
    let grid = rd32(c, node.wrapping_add(NODE_GRID));
    let (rows, beats) = (grid >> 20 & 0xf, grid >> 24 & 0xf);
    let (mut row_ms, mut beat_ms) = (status.length_ms, status.length_ms);
    if rows != 0 {
        row_ms = status.length_ms / rows;
        status.row_ms = row_ms;
        if beats != 0 {
            beat_ms = status.length_ms / (rows * beats);
            status.beat_ms = beat_ms;
        }
    }
    status.to_row_ms = status.remaining_ms.checked_rem(row_ms).unwrap_or(0);
    if beat_ms != 0 {
        if event_due(c) {
            deliver_event_here(c, 0x003d_1218);
        }
        status.to_beat_ms = status.remaining_ms % beat_ms;
    }
}

fn end_status(c: &mut Cpu, found: &FoundStatus) -> R<i32> {
    if let Some(track) = found.unknown_to
        && rd32(c, PATH_DEBUG_FLAGS) & DEBUG_STATUS != 0
    {
        let name = track.wrapping_add(TRACK_NAME);
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(
            c,
            PATH_DEBUG_PRINTF,
            [HANDLE_FORMAT, name, found.code as u32],
        )?;
    }
    wr32(c, PATH_BUSY, 0);
    wr32(c, PATH_PLAYER, 0);
    Ok(found.code)
}

// --- PATH node queries. ------------------------------------------------------------------------

/// `int func_003D4898(int node)` (0x003d4898): the value array entry selected by node `node`
/// of the current path player (`0x44f420`): zero when `node` is negative, out of range of the
/// node count (`+0x12` of the data), or its short selector `v` is not positive; otherwise the
/// word at `+0x50 + 8*(v - 1)`.
pub fn path_node_value(c: &mut Cpu, node: u64) -> u32 {
    if (node as i64) < 0 {
        return 0;
    }
    let player = rd32(c, PATH_PLAYER);
    let data = rd32(c, player.wrapping_add(PLAYER_DATA));
    let count = c.lhu(data.wrapping_add(DATA_NODE_COUNT)) as i64;
    if (node as i64) < count {
        let nodes = rd32(c, player.wrapping_add(PLAYER_NODES));
        let slot = (node as u32).wrapping_shl(1).wrapping_add(nodes);
        let index = c.lh(slot) as u32;
        let entry = data.wrapping_add(index.wrapping_shl(2));
        let v = c.lh(entry) as i64;
        if v <= 0 {
            return 0;
        }
        let values = rd32(c, player.wrapping_add(PLAYER_VALUES));
        let at = values.wrapping_add(((v - 1) as u32).wrapping_shl(3));
        rd32(c, at)
    } else {
        0
    }
}

/// `int func_003D49D0(int n, int target, const E* tab)` (0x003d49d0): nearest-entry search over
/// `n` four-byte entries `{ s8 a; s8 b; s16 v; }`; returns the `u16` `v` of the first entry
/// whose smaller absolute distance to `target` is strictly below the current best (initial
/// 0x7f), else the first entry's; -1 when `n <= 0`.
pub fn path_nearest_entry(c: &mut Cpu, n: u64, target: u32, table: u32) -> u32 {
    if (n as i64) <= 0 {
        return 0xffff_ffff;
    }
    let mut best: i64 = 0x7f;
    let mut selected = table;
    let mut remaining = n;
    let mut cursor = table;
    loop {
        let a = c.lb(cursor) as u32;
        let b = c.lb(cursor.wrapping_add(1)) as u32;
        let mut da = sx(a.wrapping_sub(target)) as i64;
        let mut db = sx(b.wrapping_sub(target)) as i64;
        if !(-1i64 < da) {
            da = sx(0u32.wrapping_sub(da as u32)) as i64;
        }
        if !(-1i64 < db) {
            db = sx(0u32.wrapping_sub(db as u32)) as i64;
        }
        let dist = if da < db { da } else { db };
        let closer = dist < best;
        remaining = sx((remaining as u32).wrapping_sub(1)) as u64;
        if closer {
            best = dist;
            selected = cursor;
        }
        let more = remaining != 0;
        cursor = cursor.wrapping_add(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x003d_49f8);
            }
            continue;
        } else {
            break;
        }
    }
    c.lhu(selected.wrapping_add(2)) as u32
}

// --- PATH_TrackPrepare. ------------------------------------------------------------------------

fn path_cleanup(c: &mut Cpu) {
    wr32(c, PATH_BUSY, 0);
    wr32(c, PATH_PLAYER, 0);
}

fn path_track_finish(c: &mut Cpu, track: u32, idx: u64, user_handle: u32) -> R<u32> {
    let handle = read_track(c, track, |t| t.handle);
    let result = crate::bankmonitor::call_path_plat_add_bank(c, handle, idx as u32, user_handle)?;
    path_cleanup(c);
    Ok(result)
}

/// `int PATH_TrackPrepare(int pathId, int idx, void* userHandle)` (0x003d2df8): when the path
/// system is set up and not busy, selects the map, finds the track and its request table,
/// checks the pending counters against the chosen request, performs the type-1 nearest-request
/// search (returning 0 without cleanup when the selected index is already `idx`), unloads the
/// bank or unlocks the type-0 path when needed, and calls the finisher `func_002AE298` with the
/// track handle, start pointer, index and user handle; returns the finisher's result (0 when
/// the track is not found, -18 when the system is not ready). Clears the busy word and player
/// pointer on every finishing/not-found path.
pub fn path_track_prepare(c: &mut Cpu, path_id: u32, idx: u64, user_handle: u32) -> R<u32> {
    if c.lbu(PATH_ENABLED) == 0 {
        return Ok(0xffff_ffee);
    }
    if c.lw(PATH_BUSY) != 0 {
        return Ok(0xffff_ffee);
    }
    let selected = crate::path_events::call_select_map(c, 0xffff_ffff)?;
    if selected == 0 {
        return Ok(0xffff_ffee);
    }
    let track = crate::bankmonitor_3::call_path_find_track(c, path_id)?;
    if track == 0 {
        path_cleanup(c);
        return Ok(0);
    }
    let info = crate::bankmonitor_17::call_path_find_track_info(c, path_id)?;
    let entry = info
        .wrapping_add(INFO_ENTRIES)
        .wrapping_add((idx as u32).wrapping_mul(INFO_ENTRY_SIZE));
    if info == 0 {
        return path_track_finish(c, track, idx, user_handle);
    }
    let table_type = c.lhu(info.wrapping_add(INFO_TYPE)) as u32;
    if table_type == 2 {
        return path_track_finish(c, track, idx, user_handle);
    }
    let f104 = read_track(c, track, |t| t.pending[0]);
    let entry_f4 = c.lw(entry.wrapping_add(INFO_COUNTER_F4));
    let table_f4 = c.lw(info.wrapping_add(INFO_COUNTER_F4));
    let sum1 = sx(f104.wrapping_add(entry_f4 as u32));
    let behind = if table_f4 < sum1 {
        true
    } else {
        let entry_f8 = c.lw(entry.wrapping_add(INFO_COUNTER_F8));
        let f108 = read_track(c, track, |t| t.pending[1]);
        let table_f8 = c.lw(info.wrapping_add(INFO_COUNTER_F8));
        let sum2 = sx(f108.wrapping_add(entry_f8 as u32));
        table_f8 < sum2
    };
    if !behind {
        return path_track_finish(c, track, idx, user_handle);
    }
    if table_type != 1 {
        if table_type != 0 {
            return path_track_finish(c, track, idx, user_handle);
        }
        crate::bankmonitor::call_path_plat_remove_oldest_bank(c, path_id)?;
        return path_track_finish(c, track, idx, user_handle);
    }
    let count = c.lhu(info.wrapping_add(INFO_COUNT));
    let mut best_val: u64 = 0x7fff_ffff;
    let mut best_idx: u64 = 0xffff_ffff_ffff_ffff;
    let mut a2 = info.wrapping_add(INFO_ENTRIES);
    let mut a0: u64 = 0;
    if count != 0 {
        loop {
            let v1 = c.lw(a2);
            if best_val < v1 {
                a0 = sx((a0 as u32).wrapping_add(1)) as u64;
            } else {
                best_val = v1;
                best_idx = a0;
                a0 = sx((a0 as u32).wrapping_add(1)) as u64;
            }
            let more = (a0 as i64) < (count as i64);
            a2 = a2.wrapping_add(INFO_ENTRY_SIZE);
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x003d_2f00);
                }
                continue;
            } else {
                break;
            }
        }
    }
    if best_idx == idx {
        return Ok(0);
    }
    crate::bankmonitor_16::call_path_track_unload_bank(c, path_id, best_idx as u32)?;
    path_track_finish(c, track, idx, user_handle)
}

// --- Small receive/copy helpers. ---------------------------------------------------------------

/// `void func_0040A000(void* buf)` (0x0040a000): copies `lw(+0)` bytes from `+0x10` to the
/// address at `+8`, then `lw(+4)` bytes from `+0x50` to the address at `+0xc` (uncached alias of
/// `buf`); each copy runs only for a positive count, reloading the count each round. The
/// leftover `v0` is the negative second count if it was negative, else zero.
pub fn fixup_copy_bytes(c: &mut Cpu, raw_buf: u32) -> u32 {
    let base = raw_buf | FIXUP_ALIAS;
    let count1 = c.lw(base.wrapping_add(FIXUP_COUNT1));
    if count1 != 0 {
        let mut dst = rd32(c, base.wrapping_add(FIXUP_DST1));
        if (count1 as i64) > 0 {
            let mut idx: i64 = 0;
            loop {
                let at = base.wrapping_add(FIXUP_SRC1).wrapping_add(idx as u32);
                let byte = c.lbu(at);
                idx = sx((idx as u32).wrapping_add(1)) as i64;
                c.sb(dst, byte);
                let count = c.lw(base.wrapping_add(FIXUP_COUNT1)) as i64;
                let more = idx < count;
                dst = dst.wrapping_add(1);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0040_a028);
                }
            }
        }
    }
    let count2 = c.lw(base.wrapping_add(FIXUP_COUNT2)) as i64;
    if count2 != 0 {
        let mut dst = rd32(c, base.wrapping_add(FIXUP_DST2));
        if count2 > 0 {
            let mut idx: i64 = 0;
            loop {
                let at = base.wrapping_add(FIXUP_SRC2).wrapping_add(idx as u32);
                let byte = c.lbu(at);
                idx = sx((idx as u32).wrapping_add(1)) as i64;
                c.sb(dst, byte);
                let count = c.lw(base.wrapping_add(FIXUP_COUNT2)) as i64;
                let more = idx < count;
                dst = dst.wrapping_add(1);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0040_a068);
                }
            }
        }
    }
    if count2 < 0 { count2 as u32 } else { 0 }
}

/// `void func_0040A440(void* recvBlock)` (0x0040a440): copies `+0`, `+4` and `+0x90` of the
/// block (uncached alias) into the globals `0x5271e8`, `0x5271ec` and `0x5271f0`, each only
/// when that global holds a pointer.
pub fn func_0040a440(c: &mut Cpu, raw_buf: u32) {
    let base = raw_buf | FIXUP_ALIAS;
    for (i, &target) in COPY_TARGETS.iter().enumerate() {
        let dst = rd32(c, target);
        if dst != 0 {
            let word = rd32(c, base.wrapping_add(COPY_SOURCES[i]));
            wr32(c, dst, word);
        }
    }
}

/// `int func_0040C928(void)` (0x0040c928): copies the received block at `0x529140` (byte `n`,
/// byte `m`, then `n` data bytes) into the struct at `lw(0x529098)` (`n` at `+0`, `m` at `+4`,
/// data at `+8`). Returns 0.
pub fn recv_info_copy(c: &mut Cpu) -> u32 {
    let dest = rd32(c, RECV_INFO_DEST_PTR);
    let n = c.lbu(RECV_INFO_BLOCK) as u32;
    wr32(c, dest, n);
    let m = c.lbu(RECV_INFO_BLOCK.wrapping_add(1)) as u32;
    wr32(c, dest.wrapping_add(4), m);
    if n != 0 {
        let mut idx: i64 = 0;
        let mut src = RECV_INFO_BLOCK.wrapping_add(RECV_INFO_DATA_OFFSET);
        loop {
            let byte = c.lbu(src);
            let dst_at = dest.wrapping_add(8).wrapping_add(idx as u32);
            let next = sx((idx as u32).wrapping_add(1)) as i64;
            c.sb(dst_at, byte);
            let count = c.lw(dest) as i64;
            let more = next < count;
            idx = next;
            src = RECV_INFO_BLOCK
                .wrapping_add(RECV_INFO_DATA_OFFSET)
                .wrapping_add(idx as u32);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0040_c958);
            }
        }
    }
    0
}

/// The shared body of `word_copy_0042c130`/`word_copy_0042c360`: copies `size >> 2` words from
/// `src` to `dst`, returning 0.
fn word_copy(c: &mut Cpu, dst: u32, src: u32, size: u32, head: u32) -> u32 {
    let count = sx(size >> 2);
    if count != 0 {
        let mut a1 = src;
        let mut a0 = dst;
        let mut a3: u64 = 0;
        loop {
            let word = rd32(c, a1);
            a3 = sx((a3 as u32).wrapping_add(1));
            a1 = a1.wrapping_add(4);
            let more = a3 < count;
            wr32(c, a0, word);
            a0 = a0.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, head);
            }
        }
    }
    0
}

/// `unsigned func_0042C130(void* dst, const void* src, unsigned size)` (0x42c130).
pub fn word_copy_0042c130(c: &mut Cpu, dst: u32, src: u32, size: u32) -> u32 {
    word_copy(c, dst, src, size, 0x0042_c140)
}

/// `unsigned func_0042C360(void* dst, const void* src, unsigned size)` (0x42c360).
pub fn word_copy_0042c360(c: &mut Cpu, dst: u32, src: u32, size: u32) -> u32 {
    word_copy(c, dst, src, size, 0x0042_c370)
}

/// `const u32* func_0042C168(const u32* cursor, const u32* end, u32 value)` (0x42c168): scans
/// from `cursor` while below `end` for a word equal to `value` (whole 64-bit compare) and
/// returns that pointer only when it is still below `end`, else 0.
pub fn scan_words_0042c168(c: &mut Cpu, cursor: u64, end: u64, value: u64) -> u64 {
    let mut cur = cursor;
    let first = c.lw(cur as u32);
    let hit = first == value;
    let below = (cur < end) as u64;
    if hit {
        if below == 0 {
            cur = 0;
        }
        return cur;
    }
    if below == 0 {
        return 0;
    }
    cur = sx((cur as u32).wrapping_add(4));
    loop {
        let word = c.lw(cur as u32);
        let hit = word == value;
        let below = (cur < end) as u64;
        if hit {
            if below == 0 {
                cur = 0;
            }
            return cur;
        }
        if below != 0 {
            cur = sx((cur as u32).wrapping_add(4));
            if event_due(c) {
                deliver_event_here(c, 0x0042_c180);
            }
            continue;
        }
        return 0;
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_func_003bed30(c: &mut Cpu) {
    adapt(c, e_func_003bed30)
}

fn e_func_003bed30(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(func_003bed30(c, a.d(0), a.d(1), a.w(2))))
}

fn a_path_set_flag_bit26_if_reached(c: &mut Cpu) {
    adapt(c, e_path_set_flag_bit26_if_reached)
}

fn e_path_set_flag_bit26_if_reached(c: &mut Cpu, a: &Args) -> Done {
    path_set_flag_bit26_if_reached(c, a.w(0), a.d(1));
    Ok(Out::VOID)
}

fn a_path_set_track_lookahead(c: &mut Cpu) {
    adapt(c, e_path_set_track_lookahead)
}

fn e_path_set_track_lookahead(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_set_track_lookahead(c, a.w(0), a.d(1))?))
}

fn a_path_return_arg(c: &mut Cpu) {
    adapt(c, e_path_return_arg)
}

fn e_path_return_arg(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_return_arg(c, a.d(0))))
}

fn a_path_nop_stub2(c: &mut Cpu) {
    ret(c);
}

fn a_path_track_prepare(c: &mut Cpu) {
    adapt(c, e_path_track_prepare)
}

fn e_path_track_prepare(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_track_prepare(c, a.w(0), a.d(1), a.w(2))?))
}

fn a_path_nop_stub3(c: &mut Cpu) {
    ret(c);
}

fn a_path_set_user_callback(c: &mut Cpu) {
    adapt(c, e_path_set_user_callback)
}

fn e_path_set_user_callback(c: &mut Cpu, a: &Args) -> Done {
    path_set_user_callback(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_path_get_version_string(c: &mut Cpu) {
    adapt(c, e_path_get_version_string)
}

fn e_path_get_version_string(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(path_get_version_string(c)))
}

fn a_func_003d4898(c: &mut Cpu) {
    adapt(c, e_func_003d4898)
}

fn e_func_003d4898(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_node_value(c, a.d(0))))
}

fn a_func_003d49d0(c: &mut Cpu) {
    adapt(c, e_func_003d49d0)
}

fn e_func_003d49d0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_nearest_entry(c, a.d(0), a.w(1), a.w(2))))
}

fn a_func_0040a000(c: &mut Cpu) {
    adapt(c, e_func_0040a000)
}

fn e_func_0040a000(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fixup_copy_bytes(c, a.w(0))))
}

fn a_func_0040a440(c: &mut Cpu) {
    adapt(c, e_func_0040a440)
}

fn e_func_0040a440(c: &mut Cpu, a: &Args) -> Done {
    func_0040a440(c, a.w(0));
    Ok(Out::VOID)
}

fn a_func_0040c928(c: &mut Cpu) {
    adapt(c, e_func_0040c928)
}

fn e_func_0040c928(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(recv_info_copy(c)))
}

fn a_func_0042c130(c: &mut Cpu) {
    adapt(c, e_func_0042c130)
}

fn e_func_0042c130(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(word_copy_0042c130(c, a.w(0), a.w(1), a.w(2))))
}

fn a_func_0042c168(c: &mut Cpu) {
    adapt(c, e_func_0042c168)
}

fn e_func_0042c168(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(scan_words_0042c168(c, a.d(0), a.d(1), a.d(2))))
}

fn a_func_0042c360(c: &mut Cpu) {
    adapt(c, e_func_0042c360)
}

fn e_func_0042c360(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(word_copy_0042c360(c, a.w(0), a.w(1), a.w(2))))
}

fn a_path_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(code) = path_status(c, arg64(c, 0), arg(c, 1)) {
        c.g[RA][0] = ra;
        set_ret(c, code as u32);
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
/// PATH_SetTrackLookahead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_set_track_lookahead(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d15c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_set_track_lookahead)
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
        let ra = c.g[RA][0];
        let r = path_set_track_lookahead(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackPrepare called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_prepare(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d2df8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_prepare)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = path_track_prepare(c, x0, ssx3_ee_rt::cpu::sx(x1), x2);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_ed30, a_func_003bed30, "func_003BED30"),
    (
        0x003d_0c78,
        a_path_set_flag_bit26_if_reached,
        "PATH_SetFlagBit26IfReached",
    ),
    (0x003d_11b8, a_path_status, "PATH_status"),
    (
        0x003d_15c8,
        a_path_set_track_lookahead,
        "PATH_SetTrackLookahead",
    ),
    (0x003d_16e0, a_path_return_arg, "PATH_ReturnArg"),
    (0x003d_16e8, a_path_nop_stub2, "PATH_NopStub2"),
    (0x003d_2df8, a_path_track_prepare, "PATH_TrackPrepare"),
    (0x003d_3010, a_path_nop_stub3, "PATH_NopStub3"),
    (
        0x003d_3018,
        a_path_set_user_callback,
        "PATH_SetUserCallback",
    ),
    (
        0x003d_32a8,
        a_path_get_version_string,
        "PATH_GetVersionString",
    ),
    (0x003d_4898, a_func_003d4898, "func_003D4898"),
    (0x003d_49d0, a_func_003d49d0, "func_003D49D0"),
    (0x0040_a000, a_func_0040a000, "func_0040A000"),
    (0x0040_a440, a_func_0040a440, "func_0040A440"),
    (0x0040_c928, a_func_0040c928, "func_0040C928"),
    (0x0042_c130, a_func_0042c130, "func_0042C130"),
    (0x0042_c168, a_func_0042c168, "func_0042C168"),
    (0x0042_c360, a_func_0042c360, "func_0042C360"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use crate::driver_fakes::{self, BASE, Row, Script};
    use crate::path_fakes;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x22c0;
    const MAGIC: u32 = 0x5e20_001d;
    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = DATA + 0x2_e000;
    const CFG: u32 = DATA + 0x2_f000;

    const CFG_SELECT: u32 = 0x00;
    const CFG_TRACK: u32 = 0x04;
    const CFG_INFO: u32 = 0x08;
    const CFG_FINISH: u32 = 0x0c;
    const CFG_MUTATE: u32 = 0x10;
    const CFG_F54_NEW: u32 = 0x14;
    const CFG_UNLOAD_RET: u32 = 0x18;
    const CFG_UNLOCK_RET: u32 = 0x1c;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn write_config(c: &mut Cpu, mutate: bool, track: u32, f54_new: u32) {
        put32(c, CFG + CFG_MUTATE, mutate as u32);
        put32(c, CFG + CFG_TRACK, track);
        put32(c, CFG + CFG_F54_NEW, f54_new);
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

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_select_map s14 OVERRIDE_003D5450 f_003d5450__generated |c| {
            let v = c.bus.read32(CFG + CFG_SELECT);
            answer(c, v);
        };
        fake_find_track s14 OVERRIDE_003D5290 f_003d5290__generated |c| {
            let v = c.bus.read32(CFG + CFG_TRACK);
            answer(c, v);
        };
        fake_find_info s14 OVERRIDE_003D4A50 f_003d4a50__generated |c| {
            let v = c.bus.read32(CFG + CFG_INFO);
            answer(c, v);
        };
        fake_unload_bank s14 OVERRIDE_003D3140 f_003d3140__generated |c| {
            if c.bus.read32(CFG + CFG_MUTATE) != 0 {
                let track = c.bus.read32(CFG + CFG_TRACK);
                let v = c.bus.read32(CFG + CFG_F54_NEW);
                c.bus.write32(track.wrapping_add(TRACK_HANDLE), v);
            }
            let v = c.bus.read32(CFG + CFG_UNLOAD_RET);
            answer(c, v);
        };
        fake_unlock s08 OVERRIDE_002AE3A8 f_002ae3a8__generated |c| {
            if c.bus.read32(CFG + CFG_MUTATE) != 0 {
                let track = c.bus.read32(CFG + CFG_TRACK);
                let v = c.bus.read32(CFG + CFG_F54_NEW);
                c.bus.write32(track.wrapping_add(TRACK_HANDLE), v);
            }
            let v = c.bus.read32(CFG + CFG_UNLOCK_RET);
            answer(c, v);
        };
        fake_finish s08 OVERRIDE_002AE298 f_002ae298__generated |c| {
            let v = c.bus.read32(CFG + CFG_FINISH);
            answer(c, v);
        };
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
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
            arm(c);
        });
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

    // --- func_003BED30. ------------------------------------------------------------------------
    // Branches: negative quality, all three quality brackets and >= 101 (all return -2 after only
    // the global pointer store); modes 1, 2 (all brackets/channels), 0, 3 and a high-word mode
    // (return -1 after the halfword store); unaligned input buffers; random float source bits
    // through each div.s bracket.

    wrapped!(new_func_003bed30, a_func_003bed30);

    #[test]
    fn func_003bed30_boundary() {
        run_leaf(new_func_003bed30, 0x003b_ed30, 144, &|c, r, seed| {
            c.g[A0][0] = [1u64, 2, 0, 3, (1u64 << 32) | 1, 2][(seed % 6) as usize];
            let quality: i64 =
                [-5, 0, 10, 33, 34, 50, 66, 67, 90, 100, 101, 200][(seed / 6 % 12) as usize];
            c.g[A1][0] = quality as u64;
            let buf = FIX + r.next_u32() % 32;
            c.g[A2][0] = sx(buf);
            for i in 0..MIX_SLOTS {
                c.bus.write32(MIX_SRC + 4 * i, r.next_u32());
                c.bus.write32(MIX_DST + 4 * i, r.next_u32());
            }
        });
    }

    // --- PATH_SetFlagBit26IfReached. -----------------------------------------------------------
    // Branches: limit below p + 0x10 (no store) and at/above it (sets bit 26 in the word at
    // p + 0x18), including a high-word limit that is unsigned-above the address.

    #[test]
    fn path_set_flag_bit26_if_reached_boundary() {
        run_leaf(
            a_path_set_flag_bit26_if_reached,
            0x003d_0c78,
            80,
            &|c, r, seed| {
                let base = FIX + 0x1000 + (seed % 4) * 0x40;
                fill(c, r, base, 0x20 / 4);
                c.g[A0][0] = sx(base);
                let limit = match seed % 4 {
                    0 => sx(base + 0xf - seed % 3),
                    1 => sx(base + 0x10 + seed % 5),
                    2 => (1u64 << 32) | (base + 0x10) as u64,
                    _ => sx(base + 0x10),
                };
                c.g[A1][0] = limit;
            },
        );
    }

    // --- PATH_SetTrackLookahead. ---------------------------------------------------------------
    // Branches: no channel (-8, no store) and a channel (stores value & 0xffff at +0x24,
    // returns 0); random full 64-bit value exercises the 16-bit mask.

    wrapped!(new_lookahead, a_path_set_track_lookahead);

    #[test]
    fn path_set_track_lookahead_boundary() {
        run_calls(new_lookahead, 0x003d_15c8, 120, &|c, r, seed| {
            let channel = FIX + 0x14000 + (seed % 4) * 0x20;
            fill(c, r, channel, 0x40 / 4);
            let ptr = if seed % 3 == 0 { 0 } else { channel };
            put32(c, CFG + CFG_TRACK, ptr);
            put32(c, CFG + CFG_MUTATE, 0);
            let value = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            let mask = r.next_u32();
            c.g[A0][0] = sx(mask);
            c.g[A1][0] = value;
        });
    }

    // --- PATH_ReturnArg. -----------------------------------------------------------------------
    // One branch: returns the full 64-bit a0 (including noncanonical high words).

    wrapped!(new_return_arg, a_path_return_arg);

    #[test]
    fn path_return_arg_003d16e0_boundary() {
        run_leaf(new_return_arg, 0x003d_16e0, 40, &|c, r, _| {
            c.g[A0][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        });
    }

    // --- PATH_NopStub2 / PATH_NopStub3. --------------------------------------------------------
    // One branch each: no memory or register effect.

    #[test]
    fn path_nop_stub2_003d16e8_boundary() {
        run_leaf(a_path_nop_stub2, 0x003d_16e8, 24, &|_, _, _| {});
    }

    #[test]
    fn path_nop_stub3_003d3010_boundary() {
        run_leaf(a_path_nop_stub3, 0x003d_3010, 24, &|_, _, _| {});
    }

    // --- PATH_TrackPrepare. --------------------------------------------------------------------
    // Branches: set-up flag off, busy, map select failure, track not found (cleanup, return 0),
    // no request table, type 2 shortcut, counters not behind (first and second pairs -> finish),
    // counters behind with type 0 (unlock call), type 3/4 and type !=1/0 (finish), type 1 search
    // with count 0 / return-zero (index == idx, also -1), search skip and update branches,
    // unload call with best index and the changed handle loaded after it, and the finisher's
    // four arguments; cleanup clears the busy word and player pointer except on return-zero.

    wrapped!(new_track_prepare, a_path_track_prepare);

    #[test]
    fn path_track_prepare_boundary() {
        run_calls(new_track_prepare, 0x003d_2df8, 240, &|c, r, seed| {
            let sc = seed % 16;
            let path_id = (seed % 7) as u32;
            let handle = r.next_u32();
            let idx: u64 = if sc == 11 {
                if (seed / 16) % 3 == 0 {
                    u64::MAX
                } else {
                    ((seed / 16) % 3) as u64
                }
            } else if sc == 12 {
                2
            } else if sc == 9 {
                if (seed / 16) % 2 == 0 { 1 } else { 0 }
            } else if sc == 10 || sc == 13 {
                0
            } else {
                ((seed / 16) % 3) as u64
            };
            let track = FIX + 0x8000;
            let info = FIX + 0xa000;
            let f54_init = r.next_u32();
            fill(c, r, track, 0x140 / 4);
            put32(c, track + TRACK_HANDLE, f54_init);
            put32(c, track + TRACK_START, r.next_u32());
            put32(c, track + TRACK_COUNTER_F104, 0);
            put32(c, track + TRACK_COUNTER_F108, 0);
            for i in 0..(0x80u32 / 4) {
                put32(c, info + 4 * i, 0);
            }
            // PATH globals.
            let on = sc != 0;
            c.bus.write8(PATH_ENABLED, on as u8);
            put32(c, PATH_BUSY, (sc == 1) as u32);
            put32(c, PATH_PLAYER, FIX + 0x1d000);
            // Fake answers.
            let select = if sc == 2 { 0 } else { 1 + r.next_u32() % 100 };
            let track_answer = if sc == 3 { 0 } else { track };
            let info_answer = if sc == 4 { 0 } else { info };
            put32(c, CFG + CFG_SELECT, select);
            put32(c, CFG + CFG_TRACK, track_answer);
            put32(c, CFG + CFG_INFO, info_answer);
            put32(c, CFG + CFG_FINISH, r.next_u32());
            put32(c, CFG + CFG_UNLOAD_RET, r.next_u32());
            put32(c, CFG + CFG_UNLOCK_RET, r.next_u32());
            let f54_new = r.next_u32();
            let mutate = sc == 10 || sc == 13 || sc == 6;
            write_config(c, mutate, track_answer, f54_new);
            // Request table type and counters.
            let ty: u16 = match sc {
                5 => 2,
                6 => 0,
                7 => 3,
                8 | 9 | 10 | 11 | 12 | 13 => 1,
                14 => 0,
                15 => 4,
                _ => 2,
            };
            c.bus.write16(info + INFO_TYPE, ty);
            let first_behind =
                sc == 6 || sc == 7 || sc == 10 || sc == 11 || sc == 12 || sc == 13 || sc == 15;
            let second_behind = sc == 9;
            if first_behind {
                put32(c, track + TRACK_COUNTER_F104, 1);
                put32(c, info + INFO_COUNTER_F4, 0);
                put32(c, info + INFO_COUNTER_F8, 5);
            } else if second_behind {
                put32(c, track + TRACK_COUNTER_F108, 1);
                put32(c, info + INFO_COUNTER_F4, 5);
                put32(c, info + INFO_COUNTER_F8, 0);
            } else {
                put32(c, info + INFO_COUNTER_F4, 5);
                put32(c, info + INFO_COUNTER_F8, 5);
            }
            let (count, entries): (u16, [u32; 4]) = match sc {
                11 => (0, [0; 4]),
                12 => (3, [1, 1, 1, 0]),
                9 => (2, [3, 3, 0, 0]),
                10 => (2, [4, 4, 0, 0]),
                13 => (4, [5, 2, 0xffff_ffff, 2]),
                _ => (0, [0; 4]),
            };
            c.bus.write16(info + INFO_COUNT, count);
            for k in 0..count as u32 {
                let e = info + INFO_ENTRIES + k * INFO_ENTRY_SIZE;
                put32(c, e, entries[k as usize]);
                put32(c, e + INFO_COUNTER_F4, 0);
                put32(c, e + INFO_COUNTER_F8, 0);
            }
            c.g[A0][0] = sx(path_id);
            c.g[A1][0] = sx(idx as u32) as u64;
            c.g[A2][0] = sx(handle);
        });
    }

    // --- PATH_SetUserCallback / PATH_GetVersionString. -----------------------------------------

    #[test]
    fn path_set_user_callback_003d3018_boundary() {
        run_leaf(a_path_set_user_callback, 0x003d_3018, 24, &|c, r, _| {
            for i in 0..4u32 {
                put32(c, PATH_PLAYER + 4 * i, r.next_u32());
            }
            let a = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            let b = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            c.g[A0][0] = a;
            c.g[A1][0] = b;
        });
    }

    wrapped!(new_version, a_path_get_version_string);

    #[test]
    fn path_get_version_string_003d32a8_boundary() {
        run_leaf(new_version, 0x003d_32a8, 16, &|_, _, _| {});
    }

    // --- func_003D4898. ------------------------------------------------------------------------
    // Branches: negative node, node past the count, zero count, selector v <= 0 (zero and
    // negative) and a positive v indexing the value array; selector table with several values.

    wrapped!(new_node_value, a_func_003d4898);

    #[test]
    fn func_003d4898_boundary() {
        run_leaf(new_node_value, 0x003d_4898, 160, &|c, r, seed| {
            let player = FIX + 0x3000;
            let data = FIX + 0x3100;
            let nodes = FIX + 0x3300;
            let values = FIX + 0x3400;
            put32(c, PATH_PLAYER, player);
            put32(c, player + PLAYER_DATA, data);
            put32(c, player + PLAYER_NODES, nodes);
            put32(c, player + PLAYER_VALUES, values);
            fill(c, r, values, 0x100 / 4);
            let count = (seed % 6) as u16;
            c.bus.write16(data + DATA_NODE_COUNT, count);
            let vvals: [i16; 8] = [-1, 0, 1, 2, 5, 3, 4, 2];
            for k in 0..8u32 {
                c.bus.write16(nodes + 2 * k, k as u16);
                c.bus.write16(data + 4 * k, vvals[k as usize] as u16);
            }
            let node: i64 = match seed % 7 {
                0 => -1,
                1 => count as i64 + 2,
                2 => 0,
                3 => 1,
                4 => 2,
                5 => 3,
                _ => (r.next_u32() % 8) as i64,
            };
            c.g[A0][0] = node as u64;
        });
    }

    // --- func_003D49D0. ------------------------------------------------------------------------
    // Branches: n <= 0 (0 and negative -> -1), positive n with closer and non-closer entries,
    // negative and positive byte targets, full signed-byte a/b range and the first-entry fallback.

    wrapped!(new_nearest, a_func_003d49d0);

    #[test]
    fn func_003d49d0_boundary() {
        run_leaf(new_nearest, 0x003d_49d0, 120, &|c, r, seed| {
            let n: i32 = match seed % 7 {
                0 => 0,
                1 => -1,
                _ => 1 + (r.next_u32() % 6) as i32,
            };
            let tab = FIX + 0x2000;
            for i in 0..6u32 {
                let a = (r.next_u32() & 0xff) as u32;
                let b = (r.next_u32() & 0xff) as u32;
                let v = r.next_u32() & 0xffff;
                put32(c, tab + 4 * i, a | (b << 8) | (v << 16));
            }
            let target = ((r.next_u32() & 0xff) as u8 as i8 as i32) as u32;
            c.g[A0][0] = sx(n as u32);
            c.g[A1][0] = sx(target);
            c.g[A2][0] = sx(tab);
        });
    }

    // --- func_0040A000. ------------------------------------------------------------------------
    // Branches: first count zero/positive/negative, second count zero/positive/negative, the
    // byte copy loops (several lengths), and the returned negative second count vs zero.

    wrapped!(new_fixup_copy, a_func_0040a000);

    #[test]
    fn func_0040a000_boundary() {
        run_leaf(new_fixup_copy, 0x0040_a000, 120, &|c, r, seed| {
            let p = FIX + 0x2000;
            fill(c, r, p, 0x90 / 4);
            fill(c, r, p + 0x10, 0x20 / 4);
            fill(c, r, p + 0x50, 0x20 / 4);
            let dst1 = FIX + 0x3000;
            let dst2 = FIX + 0x3200;
            fill(c, r, dst1, 0x40 / 4);
            fill(c, r, dst2, 0x40 / 4);
            let count1 = [0i32, 1, 4, -1, 2][seed as usize % 5];
            let count2 = [0i32, 2, -1, 3, -2][(seed / 5) as usize % 5];
            put32(c, p + FIXUP_COUNT1, count1 as u32);
            put32(c, p + FIXUP_COUNT2, count2 as u32);
            put32(c, p + FIXUP_DST1, dst1);
            put32(c, p + FIXUP_DST2, dst2);
            c.g[A0][0] = sx(p);
        });
    }

    // --- func_0040A440. ------------------------------------------------------------------------
    // Branches: every combination of the three destination globals zero/nonzero, three source
    // words read through the uncached alias and stored into separate destinations.

    #[test]
    fn func_0040a440_boundary() {
        run_leaf(a_func_0040a440, 0x0040_a440, 64, &|c, r, seed| {
            let block = FIX + 0x4000;
            fill(c, r, block, 0x100 / 4);
            c.g[A0][0] = sx(block);
            for (i, &g) in COPY_TARGETS.iter().enumerate() {
                let dst = if (seed >> i) & 1 != 0 {
                    FIX + 0x5000 + 0x40 * i as u32
                } else {
                    0
                };
                put32(c, g, dst);
            }
        });
    }

    // --- func_0040C928. ------------------------------------------------------------------------
    // Branches: n = 0 (header words only), n = 1, n = 255 and small n (data copy loop with the
    // count reloaded from the destination each round).

    wrapped!(new_recv_info, a_func_0040c928);

    #[test]
    fn func_0040c928_boundary() {
        run_leaf(new_recv_info, 0x0040_c928, 120, &|c, r, seed| {
            let dest = FIX + 0x6000;
            put32(c, RECV_INFO_DEST_PTR, dest);
            fill(c, r, dest, 0x180 / 4);
            let n: u8 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 255,
                _ => (r.next_u32() % 40) as u8,
            };
            c.bus.write8(RECV_INFO_BLOCK, n);
            c.bus.write8(RECV_INFO_BLOCK + 1, r.next_u32() as u8);
            for i in 0..n as u32 {
                c.bus.write8(
                    RECV_INFO_BLOCK + RECV_INFO_DATA_OFFSET + i,
                    r.next_u32() as u8,
                );
            }
        });
    }

    // --- func_0042C130 / func_0042C360. --------------------------------------------------------
    // Branches: size < 4 (no words) and sizes up to 40 bytes including non-multiples of four,
    // written over a pre-filled destination; the two copies differ only in their event head.

    wrapped!(new_word_copy130, a_func_0042c130);
    wrapped!(new_word_copy360, a_func_0042c360);

    fn word_copy_setup(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let dst = FIX + 0x7000;
        let src = FIX + 0x7400;
        fill(c, r, dst, 0x60 / 4);
        fill(c, r, src, 0x60 / 4);
        c.g[A0][0] = sx(dst);
        c.g[A1][0] = sx(src);
        c.g[A2][0] = (seed % 41) as u64;
    }

    #[test]
    fn func_0042c130_boundary() {
        run_leaf(new_word_copy130, 0x0042_c130, 82, &|c, r, seed| {
            word_copy_setup(c, r, seed)
        });
    }

    #[test]
    fn func_0042c360_boundary() {
        run_leaf(new_word_copy360, 0x0042_c360, 82, &|c, r, seed| {
            word_copy_setup(c, r, seed)
        });
    }

    // --- func_0042C168. ------------------------------------------------------------------------
    // Branches: hit on the first word, hit in the loop, no hit before the end, cursor at or
    // past the end; word equal to the searched value at/after end returns 0; whole 64-bit value
    // compare with a high-word search value.

    wrapped!(new_scan_words, a_func_0042c168);

    #[test]
    fn func_0042c168_boundary() {
        run_leaf(new_scan_words, 0x0042_c168, 120, &|c, r, seed| {
            let base = FIX + 0x7800;
            for i in 0..16u32 {
                put32(c, base + 4 * i, r.next_u32() % 8);
            }
            let start = seed % 5;
            let end = 1 + seed % 12;
            let cursor = base + 4 * start;
            let limit = base + 4 * end;
            c.g[A0][0] = sx(cursor);
            c.g[A1][0] = sx(limit);
            let value: u64 = if seed % 7 == 0 {
                (1u64 << 32) | (r.next_u32() % 8) as u64
            } else if seed % 3 == 0 {
                9
            } else {
                let k = r.next_u32() % 16;
                c.bus.read32(base + 4 * k) as u64
            };
            c.g[A2][0] = value;
        });
    }

    // --- PATH_status. --------------------------------------------------------------------------

    const STATUS_OUT: u32 = BASE + 0xf000;

    fn path_status_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
        path_fakes::status(c, r, s);
        fill(c, r, STATUS_OUT, 0x10);
        c.g[A0][0] = driver_fakes::rand64(r);
        c.g[A1][0] = driver_fakes::pointer(r, STATUS_OUT);

        // An event moves the track to its other history and PATH to another map, whose nodes are
        // one further.
        const OTHER_HISTORY: u32 = BASE + 0xe000;
        const OTHER_MAP: u32 = BASE + 0xe200;
        for entry in 0..32 {
            for at in (0..HISTORY_ENTRY_SIZE).step_by(4) {
                let next = (entry + 1) % 32 * HISTORY_ENTRY_SIZE;
                let word = c.bus.read32(path_fakes::HISTORY + next + at);
                put32(c, OTHER_HISTORY + entry * HISTORY_ENTRY_SIZE + at, word);
            }
        }
        let offsets = c.bus.read32(path_fakes::MAP + PLAYER_NODES);
        put32(c, OTHER_MAP + PLAYER_NODES, offsets);
        put32(
            c,
            OTHER_MAP + PLAYER_DATA,
            path_fakes::NODES + path_fakes::NODE_SIZE,
        );
        if r.next_u32() % 2 == 0 {
            s.on_event(|c, n| {
                let history = [OTHER_HISTORY, path_fakes::HISTORY][n as usize % 2];
                put32(c, path_fakes::TRACK + TRACK_HISTORY, history);
                put32(c, PATH_PLAYER, OTHER_MAP);
            });
        }
    }

    const STATUS: Row = Row {
        entry: 0x003d_11b8,
        table: TYPED,
        seeds: 4800,
        unwind_seeds: 120,
        fixture: path_status_fixture,
        exits: &[
            (&[], Some(-18i64 as u64)),
            (&[PATH_SELECT_MAP], Some(-18i64 as u64)),
            (&[PATH_SELECT_MAP, PATH_FIND_TRACK], Some(-8i64 as u64)),
            (
                &[PATH_SELECT_MAP, PATH_FIND_TRACK, PATH_FIND_MAP],
                Some(-8i64 as u64),
            ),
            (
                &[PATH_SELECT_MAP, PATH_FIND_TRACK, PATH_FIND_MAP],
                Some(-5i64 as u64),
            ),
            (&[PATH_SELECT_MAP, PATH_FIND_TRACK, PATH_FIND_MAP], Some(7)),
            (
                &[
                    PATH_SELECT_MAP,
                    PATH_FIND_TRACK,
                    PATH_FIND_MAP,
                    path_fakes::REFRESH,
                    PATH_DEBUG_PRINTF,
                ],
                Some(7),
            ),
        ],
        kept: &[],
        watch: &[path_fakes::GLOBALS],
    };

    #[test]
    fn path_status_boundary() {
        driver_fakes::check(STATUS);
    }

    #[test]
    fn path_track_status_matches_pointer() {
        const OUT: u32 = BASE + 0x1_0000;
        for seed in 0..STATUS.seeds {
            let by_value = driver_fakes::run_form(STATUS, seed, |c| {
                let id = arg64(c, 0);
                let status = path_track_status(c, id).unwrap();
                for at in 0..11 {
                    put32(c, OUT + 4 * at, 0x5a5a_5a5a);
                }
                if let Some(status) = status {
                    status.store(c, OUT);
                }
                (0..11).map(|at| rd32(c, OUT + 4 * at)).collect::<Vec<_>>()
            });
            let by_pointer = driver_fakes::run_form(STATUS, seed, |c| {
                for at in 0..11 {
                    put32(c, OUT + 4 * at, 0x5a5a_5a5a);
                }
                let id = arg64(c, 0);
                path_status(c, id, OUT).unwrap();
                (0..11).map(|at| rd32(c, OUT + 4 * at)).collect::<Vec<_>>()
            });
            assert!(by_value == by_pointer, "seed {seed}");
        }
    }
}
