//! `bankmonitor_12` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-12`):
//! `PATH_ExecuteAction` (0x003cfc30), the PATH event-interpreter action runner.
//!
//! The PATH selected-player state (`0x0044f420`), the path clock (`0x0044f438`), the debug flags
//! (`0x0044f43c`), the event/item records and node records stay in guest RAM at their game
//! addresses and layouts, accessed through the named offsets below; the voices (PATH tracks) are
//! typed (`ssx3_game_base::pathfinder::PathTrack`). Every other function stays a call by address
//! (`gcall`), so the call logs match the generated body's and the replacements installed over
//! them are still reached.
//!
//! Opcode 3 takes the track's position from [`beat_pos`] as a value; the voice that opcode 4 saves
//! before a queue submit and restores after a failed one is a Rust value too (a copy of all its
//! bytes, the name included, taken and put back through a window on the typed track).
//!
//! The event/item flags word uses `0x0400_0000` as the skip bit, `0x0040_0000` as the condition
//! flag, `0x0030_0000` as the opcode-1 block kind (0x10 if, 0x20 else, 0x30 end) and bits 23-25
//! as the opcode-1 comparison selector. The action opcodes are: 1 conditions/block control,
//! 2 wait, 3 voice segment/follow, 4 snapshot/follow/submit/restore, 5 pause, 6/11/16
//! volume/send/dry ramps, 7/8 FX/dry levels, 9 voice level, 10 variable store, 12 post event,
//! 13-15 event enable/disable, 16 dry ramp; 0 and 17+ are skipped.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that do not read them, and event delivery
//! unwinds beyond the old loop-head checks (native code charges no cycles). Kernel services:
//! none.

const PATHI_DEBUG_PRINTF: u32 = 0x003d_1658;
/// Debug message payload for a bad node id (PATHI_debugPrintf; compiled out).
const BAD_NODE_FMT: u32 = 0x0049_59d0;
use crate::abi::{arg, set_ret};
use crate::bankmonitor_17::beat_pos;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest_call::call_words;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, T0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::pathfinder::{PathTrack, read_track, with_track};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PATHI_COMPUTE_VOICE_STATE: u32 = 0x003d_0cc8;
const PATHX_SND_GET_FX_LEVEL: u32 = 0x002a_f4b0;
const PATHX_SND_GET_DRY_LEVEL: u32 = 0x002a_f480;
const PATHI_COPY_EVENT: u32 = 0x003d_2068;
const PATHI_QUEUE_EVENT: u32 = 0x003d_1f80;
const PATHI_SET_VOICE_LEVEL: u32 = 0x003d_62c8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Selected path player pointer, path tick (ms) and PATHI_debugFlags.
const PATH_SELECTED_PLAYER: u32 = 0x0044_f420;
const PATH_TICK: u32 = 0x0044_f438;
const PATH_DEBUG_FLAGS: u32 = 0x0044_f43c;

/// `sPath` fields.
const PATH_ID_MASK: u32 = 0x30;
const PATH_DATA: u32 = 0x34;
const PATH_NODE_INDEX: u32 = 0x38;
const PATH_EVENT_OFFSETS: u32 = 0x40;
const PATH_STATE_SHORTS: u32 = 0xbc;
const PATH_STATE_FIELD8: u32 = 0x8;
const PATH_PENDING_COUNT: u32 = 0x91c;

/// `sPathEvent` header.
const EVENT_TIME: u32 = 0x8;
const EVENT_ITEM_COUNT: u32 = 0xe;

/// Action item.
const ITEM_FLAGS: u32 = 0x8;
const ITEM_OPCODE: u32 = 0x9;
const ITEM_VALUE: u32 = 0xc;

/// Action flags.
const FLAG_SKIP: u32 = 0x0400_0000;
const FLAG_MET: u32 = 0x0040_0000;
const FLAG_BLOCK_MASK: u32 = 0x0030_0000;
const BLOCK_IF: u32 = 0x0010_0000;
const BLOCK_ELSE: u32 = 0x0020_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn lw_i(c: &mut Cpu, a: u32) -> i64 {
    c.lw(a) as i64
}

fn mark_skip(c: &mut Cpu, item: u32) {
    let flags = rd32(c, item.wrapping_add(ITEM_FLAGS));
    wr32(c, item.wrapping_add(ITEM_FLAGS), flags | FLAG_SKIP);
}

fn load_u64_unaligned(c: &mut Cpu, addr: u32) -> u64 {
    c.ldl(T0, addr.wrapping_add(7));
    c.ldr(T0, addr);
    c.g[T0][0]
}

fn store_u64_unaligned(c: &mut Cpu, addr: u32, value: u64) {
    c.g[T0][0] = value;
    c.sdl(T0, addr.wrapping_add(7));
    c.sdr(T0, addr);
}

/// A copy of a voice (a PATH track).
pub(crate) struct VoiceSnapshot {
    blocks: [[u64; 4]; 8],
    tail: [u64; 2],
}

/// Save the 0x110-byte voice that a failed queue submit gets back (the old body's 0x100 in
/// 0x20-byte blocks plus the 0x10 tail, aligned `ld`/`sd` when the pointer is 8-aligned else
/// `ldl`/`ldr` pairs). The block loop keeps the old event checks, at `head`.
pub(crate) fn snapshot_voice(c: &mut Cpu, src: u32, aligned: bool, head: u32) -> VoiceSnapshot {
    let mut snap = VoiceSnapshot {
        blocks: [[0; 4]; 8],
        tail: [0; 2],
    };
    for block in 0..8u32 {
        let base = src.wrapping_add(block * 0x20);
        for k in 0..4u32 {
            let a = base.wrapping_add(k * 8);
            snap.blocks[block as usize][k as usize] = if aligned {
                c.ld(a)
            } else {
                load_u64_unaligned(c, a)
            };
        }
        if block + 1 < 8 && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    for k in 0..2u32 {
        let a = src.wrapping_add(0x100 + k * 8);
        snap.tail[k as usize] = load_u64_unaligned(c, a);
    }
    snap
}

/// Restore `snap` to the voice with the old body's aligned/unaligned block loops and event checks,
/// at `head`.
pub(crate) fn restore_voice(c: &mut Cpu, dst: u32, aligned: bool, head: u32, snap: &VoiceSnapshot) {
    for block in 0..8u32 {
        let base = dst.wrapping_add(block * 0x20);
        for k in 0..4u32 {
            let a = base.wrapping_add(k * 8);
            let v = snap.blocks[block as usize][k as usize];
            if aligned {
                c.sd(a, v);
            } else {
                store_u64_unaligned(c, a, v);
            }
        }
        if block + 1 < 8 && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    for k in 0..2u32 {
        let a = dst.wrapping_add(0x100 + k * 8);
        store_u64_unaligned(c, a, snap.tail[k as usize]);
    }
}

/// The common opcode-1 tail at 0x003d09fc: block skipping/flags update after a condition.
fn cond_tail(c: &mut Cpu, event: u32, item: u32) -> R<()> {
    let mut flags = rd32(c, item.wrapping_add(ITEM_FLAGS));
    if flags & FLAG_SKIP == 0 {
        let limit =
            event.wrapping_add((c.lhu(event.wrapping_add(EVENT_ITEM_COUNT)) as u32 & 0x3f) << 4);
        crate::bankmonitor_17::call_path_skip_remaining_actions(c, item, limit)?;
        flags = rd32(c, item.wrapping_add(ITEM_FLAGS));
    }
    let a0 = flags;
    if a0 & FLAG_MET != 0 {
        let bit = (((a0 as i32 >> 26) ^ 1) & 1) as u32;
        let v1 = (a0 & 0xfbff_ffff) | (bit << 26);
        wr32(c, item.wrapping_add(ITEM_FLAGS), v1);
    }
    let a1 = rd32(c, item.wrapping_add(ITEM_FLAGS));
    let kind = a1 & FLAG_BLOCK_MASK;
    if kind == BLOCK_IF || kind == BLOCK_ELSE {
        if a1 & FLAG_SKIP != 0 {
            let n = (a1 >> 26) & 1;
            let limit = event
                .wrapping_add((c.lhu(event.wrapping_add(EVENT_ITEM_COUNT)) as u32 & 0x3f) << 4);
            crate::bankmonitor_16::call_path_skip_cond_block(c, item, n, limit)?;
        }
        let v0 = rd32(c, item.wrapping_add(ITEM_FLAGS)) | FLAG_SKIP;
        wr32(c, item.wrapping_add(ITEM_FLAGS), v0);
    }
    Ok(())
}

/// Finish an opcode-1 condition: optionally set the skip bit, then run the common tail.
fn finish(c: &mut Cpu, event: u32, item: u32, skip: bool) -> R<()> {
    if skip {
        mark_skip(c, item);
    }
    cond_tail(c, event, item)
}

// --- Opcode 1: conditions / block control. -----------------------------------------------------

fn op1_sub1(c: &mut Cpu, event: u32, item: u32, track: u32, item_value: u32) -> R<()> {
    let state = call_words(c, PATHI_COMPUTE_VOICE_STATE, &[sx(track)])? as i64;
    let s4 = item_value as i32 as i64;
    if s4 == 5 {
        if state == 2 || s4 == state {
            mark_skip(c, item);
        }
        cond_tail(c, event, item)
    } else if s4 == 6 {
        let flags = rd32(c, item.wrapping_add(ITEM_FLAGS));
        let flags = (flags & 0xfff0_ffff) | 0x0002_0000 | FLAG_MET | FLAG_SKIP;
        wr32(c, item.wrapping_add(ITEM_FLAGS), flags);
        let node = read_track(c, track, |t| t.node as i64 as u64);
        c.sh(item.wrapping_add(0x0e), 0);
        c.sh(item.wrapping_add(ITEM_VALUE), node);
        cond_tail(c, event, item)
    } else {
        if s4 == state {
            mark_skip(c, item);
        }
        cond_tail(c, event, item)
    }
}

/// The comparison selector (flags bits 23-25) for sub 2/4/5/6: compare the item value's high and
/// low halves with the track/node record field named by the selector.
fn sub2_val_hi(item_value: u32) -> i64 {
    ((item_value as i32) >> 16) as i64
}

fn sub2_val_lo(item_value: u32) -> i64 {
    (item_value as u16 as i16) as i64
}

fn sub2_t1_1(c: &mut Cpu, track: u32, rec: u32, val_hi: i64, val_lo: i64) -> bool {
    if val_hi == 1 {
        if rec == 0 {
            return false;
        }
        if c.lh(rec) != 0 {
            return false;
        }
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        let v0 = lw_i(c, rec.wrapping_add(8)) & !0x000f_ffff_i64;
        let v1 = lw_i(c, f30.wrapping_add(8)) & !0x000f_ffff_i64;
        v0 == v1
    } else if val_hi == 0 {
        let node = read_track(c, track, |t| t.node as i64);
        node == val_lo
    } else if val_hi == 2 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        (((rd32(c, f30) >> 21) & 0x3f) as i64) == val_lo
    } else {
        false
    }
}

fn sub2_t1_2(c: &mut Cpu, track: u32, rec: u32, val_hi: i64, val_lo: i64) -> bool {
    if val_hi == 1 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        if rec == 0 {
            return false;
        }
        if c.lh(rec) != 0 {
            return false;
        }
        let v0 = lw_i(c, rec.wrapping_add(8)) & !0x000f_ffff_i64;
        let v1 = lw_i(c, f30.wrapping_add(8)) & !0x000f_ffff_i64;
        v0 != v1
    } else if val_hi == 0 {
        let node = read_track(c, track, |t| t.node as i64);
        node != val_lo
    } else if val_hi == 2 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        (((rd32(c, f30) >> 21) & 0x3f) as i64) != val_lo
    } else {
        false
    }
}

fn sub2_t1_3(c: &mut Cpu, track: u32, rec: u32, val_hi: i64, val_lo: i64) -> bool {
    if val_hi == 1 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        if rec == 0 {
            return false;
        }
        if c.lh(rec) != 0 {
            return false;
        }
        let v1 = (rd32(c, rec.wrapping_add(8)) >> 20) as i64;
        let v0 = (rd32(c, f30.wrapping_add(8)) >> 20) as i64;
        v1 < v0
    } else if val_hi == 0 {
        let node = read_track(c, track, |t| t.node as i64);
        val_lo < node
    } else if val_hi == 2 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        let kind = ((rd32(c, f30) >> 21) & 0x3f) as i64;
        if event_due(c) {
            deliver_event_here(c, 0x003d_06ec);
        }
        (val_lo as u64) < (kind as u64)
    } else {
        false
    }
}

fn sub2_t1_4(c: &mut Cpu, track: u32, rec: u32, val_hi: i64, val_lo: i64) -> bool {
    if val_hi == 1 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        if rec == 0 {
            return false;
        }
        if c.lh(rec) != 0 {
            return false;
        }
        let v1 = (rd32(c, rec.wrapping_add(8)) >> 20) as i64;
        let v0 = (rd32(c, f30.wrapping_add(8)) >> 20) as i64;
        v0 < v1
    } else if val_hi == 0 {
        let node = read_track(c, track, |t| t.node as i64);
        if event_due(c) {
            deliver_event_here(c, 0x003d_06a8);
        }
        node < val_lo
    } else if val_hi == 2 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        let kind = ((rd32(c, f30) >> 21) & 0x3f) as i64;
        if event_due(c) {
            deliver_event_here(c, 0x003d_0788);
        }
        (kind as u64) < (val_lo as u64)
    } else {
        false
    }
}

fn sub2_t1_5(c: &mut Cpu, track: u32, rec: u32, val_hi: i64, val_lo: i64) -> bool {
    if val_hi == 1 {
        if rec == 0 {
            return false;
        }
        if c.lh(rec) != 0 {
            return false;
        }
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        let v1 = (rd32(c, rec.wrapping_add(8)) >> 20) as i64;
        let v0 = (rd32(c, f30.wrapping_add(8)) >> 20) as i64;
        !(v0 < v1)
    } else if val_hi == 0 {
        let node = read_track(c, track, |t| t.node as i64);
        !(node < val_lo)
    } else if val_hi == 2 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        let kind = ((rd32(c, f30) >> 21) & 0x3f) as i64;
        if event_due(c) {
            deliver_event_here(c, 0x003d_0828);
        }
        !((kind as u64) < (val_lo as u64))
    } else {
        false
    }
}

fn sub2_t1_6(c: &mut Cpu, track: u32, rec: u32, val_hi: i64, val_lo: i64) -> bool {
    if val_hi == 1 {
        if rec == 0 {
            return false;
        }
        if c.lh(rec) != 0 {
            return false;
        }
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        let v1 = (rd32(c, rec.wrapping_add(8)) >> 20) as i64;
        let v0 = (rd32(c, f30.wrapping_add(8)) >> 20) as i64;
        !(v1 < v0)
    } else if val_hi == 0 {
        let node = read_track(c, track, |t| t.node as i64);
        if event_due(c) {
            deliver_event_here(c, 0x003d_07f0);
        }
        !(val_lo < node)
    } else if val_hi == 2 {
        let f30 = read_track(c, track, |t| t.header);
        if f30 == 0 {
            return false;
        }
        let kind = ((rd32(c, f30) >> 21) & 0x3f) as i64;
        if event_due(c) {
            deliver_event_here(c, 0x003d_08b8);
        }
        !((val_lo as u64) < (kind as u64))
    } else {
        false
    }
}

fn op1_sub2(c: &mut Cpu, event: u32, item: u32, track: u32, item_value: u32) -> R<()> {
    let flags0 = rd32(c, item.wrapping_add(ITEM_FLAGS));
    let t1 = (flags0 >> 23) & 7;
    let state = rd32(c, PATH_SELECTED_PLAYER);
    let hdr = rd32(c, state.wrapping_add(PATH_DATA));
    let table = rd32(c, state.wrapping_add(PATH_NODE_INDEX));
    let off = (item_value as u16 as i16 as i32).wrapping_mul(2) as u32;
    let rec_idx = c.lh(table.wrapping_add(off)) as i32;
    let rec = hdr.wrapping_add(rec_idx.wrapping_shl(2) as u32);
    if t1 >= 7 {
        return finish(c, event, item, false);
    }
    let val_hi = sub2_val_hi(item_value);
    let val_lo = sub2_val_lo(item_value);
    let skip = match t1 {
        0 => true,
        1 => sub2_t1_1(c, track, rec, val_hi, val_lo),
        2 => sub2_t1_2(c, track, rec, val_hi, val_lo),
        3 => sub2_t1_3(c, track, rec, val_hi, val_lo),
        4 => sub2_t1_4(c, track, rec, val_hi, val_lo),
        5 => sub2_t1_5(c, track, rec, val_hi, val_lo),
        6 => sub2_t1_6(c, track, rec, val_hi, val_lo),
        _ => false,
    };
    finish(c, event, item, skip)
}

/// Sub 3/4/5 comparison table against `a1` (voice level, FX level or dry level).
fn compare_table(c: &mut Cpu, event: u32, item: u32, t1: u32, a1: i64, s4: i64) -> R<()> {
    if t1 >= 7 {
        return finish(c, event, item, false);
    }
    let skip = match t1 {
        0 => true,
        1 => s4 == a1,
        2 => s4 != a1,
        3 => s4 < a1,
        4 => a1 < s4,
        5 => !(a1 < s4),
        6 => !(s4 < a1),
        _ => false,
    };
    finish(c, event, item, skip)
}

fn op1_sub3(c: &mut Cpu, event: u32, item: u32, track: u32, item_value: u32) -> R<()> {
    let flags0 = rd32(c, item.wrapping_add(ITEM_FLAGS));
    let t1 = (flags0 >> 23) & 7;
    let a1 = read_track(c, track, |t| t.scale as i64);
    compare_table(c, event, item, t1, a1, item_value as i32 as i64)
}

fn op1_sub4(c: &mut Cpu, event: u32, item: u32, track: u32, item_value: u32) -> R<()> {
    let handle = read_track(c, track, |t| t.handle);
    let a1 = call_words(c, PATHX_SND_GET_FX_LEVEL, &[sx(handle)])? as i64;
    let flags = rd32(c, item.wrapping_add(ITEM_FLAGS));
    let t1 = (flags >> 23) & 7;
    compare_table(c, event, item, t1, a1, item_value as i32 as i64)
}

fn op1_sub5(c: &mut Cpu, event: u32, item: u32, track: u32, item_value: u32) -> R<()> {
    let handle = read_track(c, track, |t| t.handle);
    let a1 = call_words(c, PATHX_SND_GET_DRY_LEVEL, &[sx(handle)])? as i64;
    let flags = rd32(c, item.wrapping_add(ITEM_FLAGS));
    let t1 = (flags >> 23) & 7;
    compare_table(c, event, item, t1, a1, item_value as i32 as i64)
}

fn op1(c: &mut Cpu, event: u32, item: u32, track: u32, item_value: u32) -> R<()> {
    let flags0 = rd32(c, item.wrapping_add(ITEM_FLAGS));
    let sub = (flags0 >> 16) & 0xf;
    match sub {
        0 => finish(c, event, item, true),
        1 => op1_sub1(c, event, item, track, item_value),
        2 => op1_sub2(c, event, item, track, item_value),
        3 => op1_sub3(c, event, item, track, item_value),
        4 => op1_sub4(c, event, item, track, item_value),
        5 => op1_sub5(c, event, item, track, item_value),
        _ => finish(c, event, item, false),
    }
}

// --- The action runner. ------------------------------------------------------------------------

fn execute_action(c: &mut Cpu, event: u32, item: u32) -> R<u32> {
    let mut item_value = rd32(c, item.wrapping_add(ITEM_VALUE));
    let saved_count = {
        let state = rd32(c, PATH_SELECTED_PLAYER);
        rd32(c, state.wrapping_add(PATH_PENDING_COUNT))
    };
    let mut last_result: i32 = 0;
    let mut idx: u32 = 0;
    while idx < 24 {
        let bit = 1u32 << idx;
        let item_mask = rd32(c, item);
        if item_mask & bit == 0 {
            idx += 1;
            if idx < 24 && event_due(c) {
                deliver_event_here(c, 0x003c_fc88);
            }
            continue;
        }
        let state = rd32(c, PATH_SELECTED_PLAYER);
        let id = (item_mask & 0xff00_0000 & rd32(c, state.wrapping_add(PATH_ID_MASK))) | bit;
        let track = crate::bankmonitor_3::call_path_find_track(c, id)?;
        if track == 0 {
            idx += 1;
            if idx < 24 && event_due(c) {
                deliver_event_here(c, 0x003c_fc88);
            }
            continue;
        }
        let opcode = c.lbu(item.wrapping_add(ITEM_OPCODE)) as u8;
        if opcode == 0 || opcode > 16 {
            mark_skip(c, item);
            idx += 1;
            if idx < 24 && event_due(c) {
                deliver_event_here(c, 0x003c_fc88);
            }
            continue;
        }
        match opcode {
            1 => op1(c, event, item, track, item_value)?,
            2 => {
                let ev_time = rd32(c, event.wrapping_add(EVENT_TIME));
                let tick = rd32(c, PATH_TICK);
                let diff = tick.wrapping_sub(ev_time) as i32 as i64;
                let s4 = item_value as i32 as i64;
                if !((diff as u64) < (s4 as u64)) {
                    mark_skip(c, item);
                }
            }
            3 => {
                let handle = read_track(c, track, |t| t.handle);
                crate::bankmonitor::call_path_plat_mark_track_dirty(c, handle)?;
                let position = beat_pos(c, track)?;
                if position.beat >= 0 {
                    let t0 = rd32(c, item.wrapping_add(ITEM_VALUE));
                    c.sb(item.wrapping_add(ITEM_OPCODE), 2);
                    let a3 = (t0 >> 4) & 0xf;
                    if a3 == 1 {
                        wr32(c, item.wrapping_add(ITEM_VALUE), position.to_bar_ms);
                    } else if a3 == 0 {
                        wr32(c, item.wrapping_add(ITEM_VALUE), position.to_beat_ms);
                    } else if a3 == 2 {
                        wr32(c, item.wrapping_add(ITEM_VALUE), position.remaining_ms);
                    } else if a3 == 3 {
                        let state = rd32(c, PATH_SELECTED_PLAYER);
                        let a2 = t0 & 0xf;
                        let node = read_track(c, track, |t| t.node as i64);
                        let index_table = rd32(c, state.wrapping_add(PATH_NODE_INDEX));
                        let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                        let at = index_table.wrapping_add((node as i32).wrapping_shl(1) as u32);
                        let rec_idx = c.lh(at) as i32;
                        let rec = hdr.wrapping_add(rec_idx.wrapping_shl(2) as u32);
                        if a2 == 0 {
                            let w8 = rd32(c, rec.wrapping_add(8));
                            let newval = (t0 & 0xff00_0fff) | (((w8 >> 20) & 0xfff) << 12);
                            wr32(c, item.wrapping_add(ITEM_VALUE), (newval & !0xf) | 1);
                        }
                        let cur = rd32(c, item.wrapping_add(ITEM_VALUE));
                        let w8 = rd32(c, rec.wrapping_add(8));
                        if ((cur >> 12) & 0xfff) == (w8 >> 20) {
                            c.sb(item.wrapping_add(ITEM_OPCODE), 3);
                        } else {
                            c.sb(item.wrapping_add(ITEM_OPCODE), 2);
                            let tick = rd32(c, PATH_TICK);
                            wr32(c, item.wrapping_add(ITEM_VALUE), position.remaining_ms);
                            wr32(c, event.wrapping_add(EVENT_TIME), tick);
                        }
                    }
                }
            }
            4 => {
                let aligned = (track & 7) == 0;
                let head = if aligned { 0x003c_feb8 } else { 0x003c_fe54 };
                // A copy of all 0x110 bytes: the typed fields are written back for it.
                let snap = c.peek_span(track, PathTrack::SIZE, |c| {
                    snapshot_voice(c, track, aligned, head)
                });
                let low16 = (item_value as u16 as i16) as i64;
                let mut s0 = low16;
                let mut s3 = (item_value >> 16) as u8 as i8 as i64;
                let v = (s0 as u32).wrapping_add(0x1f) as i32 as i64 as u64;
                if v < 0x10 {
                    let state = rd32(c, PATH_SELECTED_PLAYER);
                    let idx = (0u32.wrapping_sub(s0 as u32)) & 0xf;
                    s0 = c.lh(state
                        .wrapping_add(PATH_STATE_SHORTS)
                        .wrapping_add(idx.wrapping_shl(1))) as i64;
                }
                if s3 < -15 && !(s0 < -31) {
                    let state = rd32(c, PATH_SELECTED_PLAYER);
                    let idx = (0u32.wrapping_sub(s3 as u32)) & 0xf;
                    s3 = c.lh(state
                        .wrapping_add(PATH_STATE_SHORTS)
                        .wrapping_add(idx.wrapping_shl(1))) as i64;
                }
                let t0_u16;
                if s0 < 0 {
                    if rd32(c, PATH_DEBUG_FLAGS) & 0x20 != 0 {
                        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
                        gcall(c, PATHI_DEBUG_PRINTF, [BAD_NODE_FMT, s0 as u32])?;
                    }
                    s0 = -1;
                    t0_u16 = read_track(c, track, |t| t.node as u16 as u32);
                } else {
                    let state = rd32(c, PATH_SELECTED_PLAYER);
                    let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                    let count = c.lhu(hdr.wrapping_add(0x12)) as i64;
                    if count < s0 {
                        if rd32(c, PATH_DEBUG_FLAGS) & 0x20 != 0 {
                            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
                            gcall(c, PATHI_DEBUG_PRINTF, [BAD_NODE_FMT, s0 as u32])?;
                        }
                        s0 = -1;
                        t0_u16 = read_track(c, track, |t| t.node as u16 as u32);
                    } else {
                        t0_u16 = read_track(c, track, |t| t.node as u16 as u32);
                        if s3 == -32 {
                            s3 = lw_i(c, state.wrapping_add(PATH_STATE_FIELD8));
                        }
                    }
                }
                let s6 = (t0_u16 as u16 as i16) as i64;
                if s3 >= 0 {
                    let state = rd32(c, PATH_SELECTED_PLAYER);
                    let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                    let count = c.lhu(hdr.wrapping_add(0x12)) as i64;
                    let mut a2: i64 = 0;
                    if count != 0 {
                        let mut table = rd32(c, state.wrapping_add(PATH_NODE_INDEX));
                        let a3 = count;
                        loop {
                            let rec_idx = c.lh(table) as i32;
                            let rec = hdr.wrapping_add(rec_idx.wrapping_shl(2) as u32);
                            let kind = ((rd32(c, rec) >> 21) & 0x3f) as i64;
                            if kind != s3 || c.lh(rec) != 0 {
                                a2 = (a2 as i32).wrapping_add(1) as i64;
                            } else {
                                s0 = (s0 as i32).wrapping_sub(1) as i64;
                                if s0 == 0 {
                                    s0 = a2;
                                    break;
                                }
                                a2 = (a2 as i32).wrapping_add(1) as i64;
                            }
                            if !((a2 as u64) < (a3 as u64)) {
                                break;
                            }
                            table = table.wrapping_add(2);
                            if event_due(c) {
                                deliver_event_here(c, 0x003c_ffe8);
                            }
                        }
                    }
                    let state = rd32(c, PATH_SELECTED_PLAYER);
                    let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                    let count = c.lhu(hdr.wrapping_add(0x12)) as i64;
                    if !((a2 as u64) < (count as u64)) {
                        s0 = -1;
                    }
                }
                if item_value & 0x0100_0000 != 0 {
                    let handle = read_track(c, track, |t| t.handle);
                    crate::bankmonitor_16::call_path_plat_stop_track_sound(c, handle)?;
                } else if read_track(c, track, |t| t.stop_at) != 0
                    && read_track(c, track, |t| t.streamed) == 0
                {
                    crate::bankmonitor_16::call_path_track_get_status(c, track)?;
                    let st = read_track(c, track, |t| t.word100);
                    if st != 2 && st != 5 {
                        last_result = -9999;
                    }
                }
                if last_result != -9999 {
                    let a2 = read_track(c, track, |t| t.control as u32);
                    let v0 = crate::bankmonitor_6::call_path_track_queue_node(
                        c, s6 as u32, s0 as u32, a2,
                    )?;
                    with_track(c, track, |t| t.node = v0 as u16 as i16);
                    let r = crate::bankmonitor_7::call_path_track_submit_queue(c, track)?;
                    last_result = r as i32;
                    if last_result >= 0 {
                        mark_skip(c, item);
                    } else if last_result != -9999 {
                        let state = rd32(c, PATH_SELECTED_PLAYER);
                        wr32(c, state.wrapping_add(PATH_PENDING_COUNT), saved_count);
                        let head = if aligned { 0x003d_0168 } else { 0x003d_0110 };
                        c.lend_span(track, PathTrack::SIZE, |c| {
                            restore_voice(c, track, aligned, head, &snap)
                        });
                    }
                }
            }
            5 => {
                let bit0 = item_value & 1;
                let handle = read_track(c, track, |t| t.handle);
                crate::bankmonitor_2::call_path_plat_set_paused(c, handle, bit0)?;
                with_track(c, track, |t| t.paused = bit0 as u8);
                mark_skip(c, item);
            }
            6 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let v1 = item_value.wrapping_shl(17) as i32 >> 25;
                let v0 = item_value >> 16;
                let a1 = (item_value as u8 as i8) as i32 as u32;
                wr32(c, state.wrapping_add(0x14), v0);
                wr32(c, state.wrapping_add(0x18), v1 as u32);
                crate::bankmonitor_17::call_path_track_start_volume_fade(c, track, a1, v1 as u32)?;
                mark_skip(c, item);
            }
            7 => {
                let handle = read_track(c, track, |t| t.handle);
                let a1 = (item_value as u8 as i8) as i32 as u32;
                let a2 = (item_value >> 8) as u8 as i8 as i32 as u32;
                crate::bankmonitor_14::call_path_plat_set_aux_send_2(c, handle, a1, a2)?;
                mark_skip(c, item);
            }
            8 => {
                let handle = read_track(c, track, |t| t.handle);
                let a1 = (item_value as u8 as i8) as i32 as u32;
                crate::bankmonitor_2::call_path_plat_set_track_level(c, handle, a1)?;
                mark_skip(c, item);
            }
            9 => {
                with_track(c, track, |t| t.scale = item_value as u8 as i8);
                let volume = read_track(c, track, |t| t.volume as i8 as i32 as u32);
                gcall(c, PATHI_SET_VOICE_LEVEL, [track, volume])?;
                mark_skip(c, item);
            }
            10 => {
                let idx_hi = (item_value >> 16) & 0xff;
                if idx_hi >= 0x10 {
                    mark_skip(c, item);
                } else {
                    let low16 = (item_value as u16 as i16) as i64;
                    if low16 == -33 {
                        let node = read_track(c, track, |t| t.node as u16 as u32);
                        item_value = (item_value & 0xffff_0000) | (node & 0xffff);
                    } else if low16 == -32 {
                        let state = rd32(c, PATH_SELECTED_PLAYER);
                        let field = c.lhu(state.wrapping_add(PATH_STATE_FIELD8)) as u32;
                        item_value = (item_value & 0xffff_0000) | (field & 0xffff);
                    }
                    let state = rd32(c, PATH_SELECTED_PLAYER);
                    let s8 = item_value.wrapping_shl(8) as i32 >> 24;
                    let off = s8.wrapping_shl(1) as u32;
                    let at = state.wrapping_add(off).wrapping_add(PATH_STATE_SHORTS);
                    c.sh(at, item_value as u64);
                    mark_skip(c, item);
                }
            }
            11 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let v1 = item_value.wrapping_shl(17) as i32 >> 25;
                let v0 = item_value >> 16;
                let a1 = (item_value as u8 as i8) as i32 as u32;
                wr32(c, state.wrapping_add(0x1c), v0);
                wr32(c, state.wrapping_add(0x20), v1 as u32);
                crate::bankmonitor_17::call_path_track_start_aux_send_fade(
                    c, track, a1, v1 as u32,
                )?;
                mark_skip(c, item);
            }
            12 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let off = (item_value.wrapping_shl(24) as i32 >> 23) as u32;
                let f40 = rd32(c, state.wrapping_add(PATH_EVENT_OFFSETS));
                let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                let idx = c.lh(f40.wrapping_add(off)) as i32;
                let defptr = hdr.wrapping_add(idx.wrapping_shl(2) as u32);
                let copy = call_words(c, PATHI_COPY_EVENT, &[sx(defptr)])?;
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let mask = rd32(c, state.wrapping_add(PATH_ID_MASK));
                call_words(c, PATHI_QUEUE_EVENT, &[sx(mask), copy])?;
                mark_skip(c, item);
            }
            13..=15 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let idx = item_value.wrapping_shl(24) as i32 >> 24;
                if idx != -1 {
                    let f40 = rd32(c, state.wrapping_add(PATH_EVENT_OFFSETS));
                    let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                    let off = (idx as u32).wrapping_shl(1);
                    let table_idx = c.lh(f40.wrapping_add(off)) as i32;
                    let defptr = hdr.wrapping_add(table_idx.wrapping_shl(2) as u32);
                    let a1 = (item_value.wrapping_shl(16) as i32 >> 24) as u32;
                    crate::bankmonitor_16::call_path_set_event_mark_bit(c, defptr, a1)?;
                } else {
                    crate::bankmonitor_16::call_path_clear_event_mark_bits(c, state)?;
                }
                mark_skip(c, item);
            }
            16 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let v1 = item_value.wrapping_shl(17) as i32 >> 25;
                let v0 = item_value >> 16;
                let a1 = (item_value as u8 as i8) as i32 as u32;
                wr32(c, state.wrapping_add(0x24), v0);
                wr32(c, state.wrapping_add(0x28), v1 as u32);
                crate::bankmonitor_17::call_path_track_start_fade3(c, track, a1, v1 as u32)?;
                mark_skip(c, item);
            }
            _ => {}
        }
        idx += 1;
        if idx < 24 && event_due(c) {
            deliver_event_here(c, 0x003c_fc88);
        }
    }
    Ok((rd32(c, item.wrapping_add(ITEM_FLAGS)) >> 26) & 1)
}

/// `PATH_ExecuteAction` (0x003cfc30): run one action item of a path event across the voices its
/// mask names, dispatch by opcode, and return the item's skip bit.
pub fn path_execute_action(c: &mut Cpu, event: u32, item: u32) -> R<u32> {
    execute_action(c, event, item)
}

// --- Register adapter (the override table). ----------------------------------------------------

fn a_path_execute_action(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = path_execute_action(c, arg(c, 0), arg(c, 1)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x003c_fc30, a_path_execute_action, "PATH_ExecuteAction")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {

    // Jump tables the generated body dispatches through (`.rodata`, zero in a fresh test
    // machine): opcode 1..16 at 0x495a30, opcode 1 sub 0..5 at 0x495a70, sub 2/3/4/5 tables
    // at 0x495a90/0x495ab0/0x495ad0/0x495af0.
}
