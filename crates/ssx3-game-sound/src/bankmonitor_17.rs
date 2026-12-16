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
//! Held (Rule 4: private guest-stack out-records written by legacy callees and read back by typed
//! code; left in the old area, not in `TYPED`):
//!
//! - `PATH_TrackGetBeatPos` (0x003d32b8): lends `sp+0x10` / `sp+0x14` to `PATH_PlatGetTrackStatus`
//!   (0x002aec58) and reads both words back for the beat math and the `out` struct.
//! - `PATH_PostNodeEvents` (0x003d4050): lends `sp+0x20` to `PATH_TrackGetBeatPos` and reads the
//!   `BeatPos` field at `sp+0x38` to build the queue event's slot; also has the cleared stack event
//!   buffers lent across `PATH_QueueAppend` / `PATHI_copyevent` / `PATH_AddEventToMaps`.
//! - `PATH_TrackGetBeat` (0x003d4900): lends `sp` to `PATH_TrackGetBeatPos` and reads the
//!   `BeatPos` fields at `sp+0x4` (stored to `*out`) and `sp+0x10` (return value).
//! - `PATH_FindPlayingTrackId` (0x003d53b8): lends `sp` to `PATH_status` (0x003d11b8) and reads
//!   the status word back to decide whether the stream id is the playing one.
//!
//! Floats: `PATH_TrackStartVolumeFade` converts its platform volume and target through
//! `FpuF32::from_i32` / `FpuF32::to_i32` (`mtc1`/`cvt.s.w`/`cvt.w.s`/`mfc1`); nothing else does
//! floating point. Not reproduced on purpose: cycle charges, guest stack frames and register saves,
//! stale argument registers for callees that ignore them, and the `v0` leftovers of void functions
//! (except where the twin returns a value). Kernel services: none.

use crate::abi::{arg, arg64, div as abi_div, divu as abi_divu, mult as abi_mult, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PATH_TRACK_GET_BEAT_POS: u32 = 0x003d_32b8;
const PATH_SELECT_MAP: u32 = 0x003d_5450;
const PATH_PLAT_FADE_VOLUME: u32 = 0x002a_f608;
const PATH_PLAT_GET_TRACK_VOLUME: u32 = 0x002a_f428;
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
/// (`+0x50`, only the held old body's dead stack copy reads it).
const MAP_NODE_TABLE: u32 = 0x34;
const MAP_INDEX_TABLE: u32 = 0x38;

/// A path node: word 1 (`+4`), selector word (`+8`, index bits shifted down by 20).
const NODE_WORD1: u32 = 4;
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

/// A path track: the platform handle (`+0x54`), the level byte (`+4`), the fade target/ramp/
/// current bytes, and the three fade groups' tick/current/ramp/target fields.
const TRACK_HANDLE: u32 = 0x54;
const TRACK_LEVEL: u32 = 4;
const TRACK_PRESENCE: u32 = 0x30;
const TRACK_VOL_TICK: u32 = 0x8;
const TRACK_VOL_CUR: u32 = 0xc;
const TRACK_VOL_RAMP: u32 = 0xd;
const TRACK_VOL_TARGET: u32 = 0xe;
const TRACK_VOL_ALT_TARGET: u32 = 0x34;
const TRACK_AUX_TICK: u32 = 0x10;
const TRACK_AUX_CUR: u32 = 0x14;
const TRACK_AUX_RAMP: u32 = 0x15;
const TRACK_AUX_TARGET: u32 = 0x16;
const TRACK_FADE3_TICK: u32 = 0x18;
const TRACK_FADE3_CUR: u32 = 0x1c;
const TRACK_FADE3_RAMP: u32 = 0x1d;
const TRACK_FADE3_TARGET: u32 = 0x1e;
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
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

// --- PATH_CalcNodeRepeatCount. -----------------------------------------------------------------

/// `int PATH_CalcNodeRepeatCount(node, track, count)` (0x3d3658): looks up the node's record and
/// returns the repeat count: no track (or `track+0x30` zero) gives 1 when the mode is 0, else 0;
/// with a track, asks `PATH_TrackGetBeatPos(track, count)` and then either `(beat+1) % n + 1`
/// (mode 0x100, `n` = `count[0] & 0xf`), `w * h - count[6] / count[1] + 1` (mode 0x200, the
/// node's two nibbles at bits 20 and 24), 1 for mode 0x300 or 0 otherwise.
pub fn path_calc_node_repeat_count(c: &mut Cpu, node: u32, track: u32, count: u32) -> R<u32> {
    let map = rd32(c, PATH_CURRENT_MAP);
    let selector = rd32(c, node.wrapping_add(NODE_SELECT_WORD)).wrapping_shr(NODE_SELECT_SHIFT);
    let index_table = rd32(c, map.wrapping_add(MAP_INDEX_TABLE));
    let record_entry = c.lh(index_table.wrapping_add(selector.wrapping_shl(1))) as u32;
    let record =
        rd32(c, map.wrapping_add(MAP_NODE_TABLE)).wrapping_add(record_entry.wrapping_shl(2));

    let track_present = track != 0 && c.lw(track.wrapping_add(TRACK_PRESENCE)) != 0;
    if !track_present {
        let mode = rd32(c, record.wrapping_add(RECORD_MODE_WORD)) & RECORD_MODE_MASK;
        return Ok((mode == 0) as u32);
    }

    let beat = gcall(c, PATH_TRACK_GET_BEAT_POS, [track, count])?;
    let mode = rd32(c, record.wrapping_add(RECORD_MODE_WORD)) & RECORD_MODE_MASK;
    let result = match mode {
        MODE_BEAT_FRACTION => {
            let word1 = rd32(c, node.wrapping_add(NODE_WORD1));
            let w = (word1 >> 20) & 0xf;
            let h = (word1 >> 24) & 0xf;
            let count1 = rd32(c, count.wrapping_add(BEATPOS_WORD1));
            let count6 = rd32(c, count.wrapping_add(BEATPOS_WORD6));
            let q = abi_divu(c, count6, count1).0;
            let prod = abi_mult(c, w, h);
            prod.wrapping_sub(q).wrapping_add(1)
        }
        MODE_BEAT_COUNT => {
            let n = rd32(c, count.wrapping_add(BEATPOS_WORD0)) & 0xf;
            let (_, rem) = abi_divu(c, beat.wrapping_add(1), n);
            let v = rem.wrapping_add(1);
            if v == 0 {
                n
            } else {
                v
            }
        }
        m => ((m ^ MODE_FIXED_ONE) == 0) as u32,
    };
    Ok(result)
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
    if gcall(c, PATH_SELECT_MAP, [u32::MAX])? == 0 {
        return Ok(());
    }
    let mask_bits = mask & 0x0f00_0000;
    let mut row = PATH_MAPS.wrapping_add(PATH_MAP_MASK);
    let mut index: u32 = 0;
    loop {
        let loaded = c.lw(row.wrapping_add(PATH_MAP_ROW_LOADED_DELTA));
        if loaded != 0 && (c.lw(row) & mask_bits) != 0 {
            let chosen = gcall(c, PATH_SELECT_MAP, [index & 0xff])?;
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
    c.sb(this.wrapping_add(TRACK_VOL_TARGET), level as u64);
    let self_level = c.lb(this.wrapping_add(TRACK_LEVEL)) as i32;
    c.sb(this.wrapping_add(TRACK_VOL_RAMP), 0);
    let prod = abi_mult(c, level, self_level as u32);
    let (q, _) = abi_div(c, prod, 100);
    let handle = rd32(c, this.wrapping_add(TRACK_HANDLE));
    call_full(c, PATH_PLAT_FADE_VOLUME, [sx(handle), sx(q), w, 1])?;
    Ok(())
}

/// `void PATH_TrackSetAuxSendFade(PathTrack* ch, int target, int ramp)` (0x3d6360): stores the
/// target byte at `+0x16` and, when the full 64-bit `a3` ramp is non-negative, its low byte at
/// `+0x15`.
pub fn path_track_set_aux_send_fade(c: &mut Cpu, channel: u32, target: u32, ramp: u64) {
    c.sb(channel.wrapping_add(TRACK_AUX_TARGET), target as u64);
    if (ramp as i64) >= 0 {
        c.sb(channel.wrapping_add(TRACK_AUX_RAMP), ramp);
    }
}

/// `void PATH_TrackStartVolumeFade(PathTrack* self, int target, int ramp)` (0x3d6378): stamps
/// the tick, sets the ramp byte, queries the platform volume with the handle, then stores the
/// target byte and the truncated float->int conversions of the old volume (at `+0xc`) and target
/// (at `+0x34`).
pub fn path_track_start_volume_fade(c: &mut Cpu, this: u32, target: u32, ramp: u32) -> R<()> {
    let tick = c.lw(PATH_TICK_NOW);
    let handle = rd32(c, this.wrapping_add(TRACK_HANDLE));
    c.sw(this.wrapping_add(TRACK_VOL_TICK), tick);
    c.sb(this.wrapping_add(TRACK_VOL_RAMP), ramp as u64);
    let volume = gcall(c, PATH_PLAT_GET_TRACK_VOLUME, [handle])?;
    let old_f = FpuF32::from_i32(volume as i32);
    let target_f = FpuF32::from_i32(target as i32);
    c.sb(this.wrapping_add(TRACK_VOL_TARGET), target as u64);
    let old_int = old_f.to_i32();
    let target_int = target_f.to_i32();
    c.sb(this.wrapping_add(TRACK_VOL_CUR), (old_int as u32) as u64);
    c.sb(
        this.wrapping_add(TRACK_VOL_ALT_TARGET),
        (target_int as u32) as u64,
    );
    Ok(())
}

/// The shared body of `PATH_TrackStartAuxSendFade` (tick `+0x10`, current `+0x14`, ramp `+0x15`,
/// target `+0x16`, query 0x2af4b0) and `PATH_TrackStartFade3` (`+0x18`, `+0x1c`, `+0x1d`, `+0x1e`,
/// query 0x2af480).
fn track_start_fade(
    c: &mut Cpu,
    this: u32,
    target: u32,
    ramp: u32,
    tick_off: u32,
    cur_off: u32,
    ramp_off: u32,
    target_off: u32,
    query: u32,
) -> R<()> {
    let tick = c.lw(PATH_TICK_NOW);
    let handle = rd32(c, this.wrapping_add(TRACK_HANDLE));
    c.sw(this.wrapping_add(tick_off), tick);
    c.sb(this.wrapping_add(ramp_off), ramp as u64);
    let current = gcall(c, query, [handle])?;
    c.sb(this.wrapping_add(target_off), target as u64);
    c.sb(this.wrapping_add(cur_off), current as u64);
    Ok(())
}

/// `void PATH_TrackStartAuxSendFade(PathTrack* ch, int target, int ramp)` (0x3d63f8).
pub fn path_track_start_aux_send_fade(c: &mut Cpu, this: u32, target: u32, ramp: u32) -> R<()> {
    track_start_fade(
        c,
        this,
        target,
        ramp,
        TRACK_AUX_TICK,
        TRACK_AUX_CUR,
        TRACK_AUX_RAMP,
        TRACK_AUX_TARGET,
        PATH_PLAT_GET_AUX_SEND,
    )
}

/// `void PATH_TrackStartFade3(PathTrack* ch, int target, int ramp)` (0x3d6448).
pub fn path_track_start_fade3(c: &mut Cpu, this: u32, target: u32, ramp: u32) -> R<()> {
    track_start_fade(
        c,
        this,
        target,
        ramp,
        TRACK_FADE3_TICK,
        TRACK_FADE3_CUR,
        TRACK_FADE3_RAMP,
        TRACK_FADE3_TARGET,
        PATH_PLAT_GET_TRACK_HANDLE,
    )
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

fn a_path_calc_node_repeat_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_calc_node_repeat_count(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_path_find_track_info(c: &mut Cpu) {
    let v = path_find_track_info(c, arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_path_set_fade_time(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_set_fade_time(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_path_set_fade_curve(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_set_fade_curve(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_path_track_fade_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_fade_volume(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_path_track_set_aux_send_fade(c: &mut Cpu) {
    path_track_set_aux_send_fade(c, arg(c, 0), arg(c, 1), arg64(c, 3));
    ret(c);
}

fn a_path_track_start_volume_fade(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_start_volume_fade(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_path_track_start_aux_send_fade(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_start_aux_send_fade(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_path_track_start_fade3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_start_fade3(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_path_skip_remaining_actions(c: &mut Cpu) {
    path_skip_remaining_actions(c, arg(c, 0), arg64(c, 1));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003d_3658,
        a_path_calc_node_repeat_count,
        "PATH_CalcNodeRepeatCount",
    ),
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
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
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
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D32B8),
            fake_track_get_beat_pos,
            prev_cell(fake_track_get_beat_pos),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D5450),
            fake_select_map,
            prev_cell(fake_select_map),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF608),
            fake_plat_fade_volume,
            prev_cell(fake_plat_fade_volume),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF428),
            fake_get_track_volume,
            prev_cell(fake_get_track_volume),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF4B0),
            fake_get_aux_send,
            prev_cell(fake_get_aux_send),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF480),
            fake_get_track_handle,
            prev_cell(fake_get_track_handle),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[ssx3_ee_rt::cpu::reg::RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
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

    // --- PATH_CalcNodeRepeatCount. -------------------------------------------------------------
    // Branches: mode 0x100 with n = 0 and nonzero, beat positive/negative/wrapping; mode 0x200
    // with divisor 0 and nonzero (count[1] / count[6]), node nibbles; mode 0x300 and other modes;
    // no track and track with +0x30 zero; call passes track/count and reads the count words the
    // callee wrote (the count pointer is a caller argument, not private stack scratch).

    wrapped!(old_calc_repeat, ssx3_ee::s14::f_003d3658__generated);
    wrapped!(new_calc_repeat, a_path_calc_node_repeat_count);

    #[test]
    fn path_calc_node_repeat_count_boundary() {
        run(
            old_calc_repeat,
            new_calc_repeat,
            0x003d_3658,
            96,
            &|c, r, seed| {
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
            },
        );
    }

    // --- PATH_FindTrackInfo. -------------------------------------------------------------------
    // Branches: record table pointer zero, loaded word zero, mask missing high part (T2) or mid
    // nibble (T1), low 24 bits zero (scan to 24), lowest set bit at 0..23, found and no match;
    // noncanonical key high words covered by the 64-bit mask AND; no calls (leaf).

    wrapped!(old_find_info, ssx3_ee::s14::f_003d4a50__generated);
    wrapped!(new_find_info, a_path_find_track_info);

    #[test]
    fn path_find_track_info_boundary() {
        run_leaf(
            old_find_info,
            new_find_info,
            0x003d_4a50,
            140,
            &|c, r, seed| {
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
            },
        );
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
        run(
            ssx3_ee::s14::f_003d6108__generated,
            a_path_set_fade_time,
            0x003d_6108,
            120,
            &|c, r, seed| set_fade_fixture(c, r, seed),
        );
    }

    #[test]
    fn path_set_fade_curve_boundary() {
        run(
            ssx3_ee::s14::f_003d61e8__generated,
            a_path_set_fade_curve,
            0x003d_61e8,
            120,
            &|c, r, seed| set_fade_fixture(c, r, seed),
        );
    }

    // --- PATH_TrackFadeVolume. -----------------------------------------------------------------
    // Branches: self level byte 0, positive, negative and -128; level 0/positive/negative/random
    // (signed 32-bit product wrap, signed division by 100); handle zero, high-bit set and
    // random; w (a2) sign-extended and noncanonical 64-bit (forwarded through call_full).

    #[test]
    fn path_track_fade_volume_boundary() {
        run(
            ssx3_ee::s14::f_003d6318__generated,
            a_path_track_fade_volume,
            0x003d_6318,
            100,
            &|c, r, seed| {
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
            },
        );
    }

    // --- PATH_TrackSetAuxSendFade. -------------------------------------------------------------
    // Branches: ramp (a3, full 64-bit) non-negative and negative, including the sign bit in the
    // high word; target and ramp low bytes written to +0x16 and (conditionally) +0x15; leaf, no
    // calls.

    #[test]
    fn path_track_set_aux_send_fade_boundary() {
        run_leaf(
            ssx3_ee::s14::f_003d6360__generated,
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
            ssx3_ee::s14::f_003d6378__generated,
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
            ssx3_ee::s14::f_003d63f8__generated,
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
        run(
            ssx3_ee::s14::f_003d6448__generated,
            a_path_track_start_fade3,
            0x003d_6448,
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

    // --- PATH_SkipRemainingActions. ------------------------------------------------------------
    // Branches: last before first+0x10 (early return), stop byte 1 at first action (early
    // return), loop setting bit 26 and advancing while stop byte is 0 or 2, terminating on a
    // stop byte 1 or on last < action; last pointers before/at/inside/beyond the list and a
    // high-word (64-bit unsigned) last. Leaf, no calls.

    #[test]
    fn path_skip_remaining_actions_boundary() {
        run_leaf(
            ssx3_ee::s14::f_003d0c20__generated,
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
