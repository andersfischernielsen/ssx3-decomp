//! `bankmonitor_12` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-12`):
//! `PATH_ExecuteAction` (0x003cfc30), the PATH event-interpreter action runner.
//!
//! The PATH selected-player state (`0x0044f420`), the path clock (`0x0044f438`), the debug flags
//! (`0x0044f43c`), the event/item records, voices and node records stay in guest RAM at their
//! game addresses and layouts, accessed through the named offsets below. Every other function
//! stays a call by address (`gcall`), so the call logs match the generated body's and the
//! replacements installed over them are still reached.
//!
//! **Held (rule 4; not in `TYPED`).** Opcode 3 calls legacy `PATHI_getVoiceSegment`
//! (`0x003d32b8`) with a guest-stack timing out-record and then reads three of its fields back
//! (timing `+0x10`, `+0x14`, `+0x18`) to rewrite the action item's value and the event time; the
//! old frame's private scratch at `sp+0x110..0x130` is `timing + 0x10/0x14/0x18`. Until
//! `PATHI_getVoiceSegment` owns that result and the typed body can take it as a Rust value, the
//! old body stays installed and this entry stays out of `TYPED`. The exact frontier is the
//! `PATHI_getVoiceSegment` call and its out-record reads at `timing + 0x10/0x14/0x18` (the only
//! callee-written guest-stack scratch in the function; the voice snapshot opcode 4 restores on a
//! failed queue submit is kept as an owned Rust value).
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

use crate::abi::{arg, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::{RA, SP, T0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PATHI_FIND_VOICE: u32 = 0x003d_5290;
const PATHX_SND_MARK_DIRTY: u32 = 0x002a_ec28;
const PATHI_GET_VOICE_SEGMENT: u32 = 0x003d_32b8;
const PATHI_DEBUG_PRINTF: u32 = 0x003d_1658;
const PATHI_COMPUTE_VOICE_STATE: u32 = 0x003d_0cc8;
const PATHX_SND_STOP: u32 = 0x002a_f838;
const PATHI_FOLLOW_PATH: u32 = 0x003d_3900;
const PATHI_TRACK_SUBMIT_QUEUE: u32 = 0x003d_41a8;
const PATHI_SKIP_TO_NEXT_BLOCK: u32 = 0x003d_0c20;
const PATHI_SKIP_TO_BLOCK_END: u32 = 0x003d_0b78;
const PATHX_SND_SET_PAUSED: u32 = 0x002a_f7a0;
const PATHI_START_VOLUME_RAMP: u32 = 0x003d_6378;
const PATHI_START_SEND_RAMP: u32 = 0x003d_63f8;
const PATHI_START_DRY_RAMP: u32 = 0x003d_6448;
const PATHX_SND_SET_FX_LEVEL: u32 = 0x002a_f4e0;
const PATHX_SND_SET_DRY_LEVEL: u32 = 0x002a_f580;
const PATHX_SND_GET_FX_LEVEL: u32 = 0x002a_f4b0;
const PATHX_SND_GET_DRY_LEVEL: u32 = 0x002a_f480;
const PATHI_COPY_EVENT: u32 = 0x003d_2068;
const PATHI_QUEUE_EVENT: u32 = 0x003d_1f80;
const PATHI_SET_VOICE_LEVEL: u32 = 0x003d_62c8;
const PATHI_SET_EVENT_DISABLED: u32 = 0x003d_21c0;
const PATHI_ENABLE_ALL_EVENTS: u32 = 0x003d_2218;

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

/// `sPathVoice` fields.
const VOICE_F01: u32 = 0x01;
const VOICE_F03: u32 = 0x03;
const VOICE_VOLUME: u32 = 0x04;
const VOICE_F2F: u32 = 0x2f;
const VOICE_F30: u32 = 0x30;
const VOICE_F34: u32 = 0x34;
const VOICE_NODE: u32 = 0x36;
const VOICE_F4C: u32 = 0x4c;
const VOICE_HANDLE: u32 = 0x54;
const VOICE_STATE: u32 = 0x100;

/// `PATHI_getVoiceSegment` timing out-record fields read by the interpreter.
const TIMING_W10: u32 = 0x10;
const TIMING_W14: u32 = 0x14;
const TIMING_W18: u32 = 0x18;

/// Action flags.
const FLAG_SKIP: u32 = 0x0400_0000;
const FLAG_MET: u32 = 0x0040_0000;
const FLAG_BLOCK_MASK: u32 = 0x0030_0000;
const BLOCK_IF: u32 = 0x0010_0000;
const BLOCK_ELSE: u32 = 0x0020_0000;

/// Debug message payload for a bad node id (PATHI_debugPrintf; compiled out).
const BAD_NODE_FMT: u32 = 0x0049_59d0;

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

fn lh_i(c: &mut Cpu, a: u32) -> i64 {
    c.lh(a) as i64
}

fn lb_i(c: &mut Cpu, a: u32) -> i64 {
    c.lb(a) as i64
}

fn mark_skip(c: &mut Cpu, item: u32) {
    let flags = rd32(c, item.wrapping_add(ITEM_FLAGS));
    wr32(c, item.wrapping_add(ITEM_FLAGS), flags | FLAG_SKIP);
}

/// Open a scratch stack buffer of `bytes` bytes below `sp`, run `f`, restore `sp` on success.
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

struct VoiceSnapshot {
    blocks: [[u64; 4]; 8],
    tail: [u64; 2],
}

/// Save the 0x110-byte voice opcode 4 keeps for a failed queue submit (the old body's 0x100 in
/// 0x20-byte blocks plus the 0x10 tail, aligned `ld`/`sd` when the pointer is 8-aligned else
/// `ldl`/`ldr` pairs). The block loop keeps the old event checks.
fn snapshot_voice(c: &mut Cpu, src: u32, aligned: bool) -> VoiceSnapshot {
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
        if block + 1 < 8 {
            if event_due(c) {
                deliver_event_here(c, if aligned { 0x003c_feb8 } else { 0x003c_fe54 });
            }
        }
    }
    for k in 0..2u32 {
        let a = src.wrapping_add(0x100 + k * 8);
        snap.tail[k as usize] = load_u64_unaligned(c, a);
    }
    snap
}

/// Restore `snap` to the voice with the old body's aligned/unaligned block loops and event checks.
fn restore_voice(c: &mut Cpu, dst: u32, aligned: bool, snap: &VoiceSnapshot) {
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
        if block + 1 < 8 {
            if event_due(c) {
                deliver_event_here(c, if aligned { 0x003d_0168 } else { 0x003d_0110 });
            }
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
        gcall(c, PATHI_SKIP_TO_NEXT_BLOCK, [item, limit])?;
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
            let n = ((a1 >> 26) & 1) as u32;
            let limit = event
                .wrapping_add((c.lhu(event.wrapping_add(EVENT_ITEM_COUNT)) as u32 & 0x3f) << 4);
            gcall(c, PATHI_SKIP_TO_BLOCK_END, [item, n, limit])?;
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
    let state = gcall(c, PATHI_COMPUTE_VOICE_STATE, [track])? as i32 as i64;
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
        let node = c.lh(track.wrapping_add(VOICE_NODE));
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
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
        if f30 == 0 {
            return false;
        }
        let v0 = lw_i(c, rec.wrapping_add(8)) & !0x000f_ffff_i64;
        let v1 = lw_i(c, f30.wrapping_add(8)) & !0x000f_ffff_i64;
        v0 == v1
    } else if val_hi == 0 {
        let node = lh_i(c, track.wrapping_add(VOICE_NODE));
        node == val_lo
    } else if val_hi == 2 {
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
        let node = lh_i(c, track.wrapping_add(VOICE_NODE));
        node != val_lo
    } else if val_hi == 2 {
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
        let node = lh_i(c, track.wrapping_add(VOICE_NODE));
        val_lo < node
    } else if val_hi == 2 {
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
        let node = lh_i(c, track.wrapping_add(VOICE_NODE));
        if event_due(c) {
            deliver_event_here(c, 0x003d_06a8);
        }
        node < val_lo
    } else if val_hi == 2 {
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
        if f30 == 0 {
            return false;
        }
        let v1 = (rd32(c, rec.wrapping_add(8)) >> 20) as i64;
        let v0 = (rd32(c, f30.wrapping_add(8)) >> 20) as i64;
        !(v0 < v1)
    } else if val_hi == 0 {
        let node = lh_i(c, track.wrapping_add(VOICE_NODE));
        !(node < val_lo)
    } else if val_hi == 2 {
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
        if f30 == 0 {
            return false;
        }
        let v1 = (rd32(c, rec.wrapping_add(8)) >> 20) as i64;
        let v0 = (rd32(c, f30.wrapping_add(8)) >> 20) as i64;
        !(v1 < v0)
    } else if val_hi == 0 {
        let node = lh_i(c, track.wrapping_add(VOICE_NODE));
        if event_due(c) {
            deliver_event_here(c, 0x003d_07f0);
        }
        !(val_lo < node)
    } else if val_hi == 2 {
        let f30 = rd32(c, track.wrapping_add(VOICE_F30));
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
    let a1 = lb_i(c, track.wrapping_add(VOICE_F34));
    compare_table(c, event, item, t1, a1, item_value as i32 as i64)
}

fn op1_sub4(c: &mut Cpu, event: u32, item: u32, track: u32, item_value: u32) -> R<()> {
    let handle = rd32(c, track.wrapping_add(VOICE_HANDLE));
    let a1 = gcall(c, PATHX_SND_GET_FX_LEVEL, [handle])? as i32 as i64;
    let flags = rd32(c, item.wrapping_add(ITEM_FLAGS));
    let t1 = (flags >> 23) & 7;
    compare_table(c, event, item, t1, a1, item_value as i32 as i64)
}

fn op1_sub5(c: &mut Cpu, event: u32, item: u32, track: u32, item_value: u32) -> R<()> {
    let handle = rd32(c, track.wrapping_add(VOICE_HANDLE));
    let a1 = gcall(c, PATHX_SND_GET_DRY_LEVEL, [handle])? as i32 as i64;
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

fn execute_action(c: &mut Cpu, event: u32, item: u32, timing: u32) -> R<u32> {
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
        let track = gcall(c, PATHI_FIND_VOICE, [id])?;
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
                let handle = rd32(c, track.wrapping_add(VOICE_HANDLE));
                gcall(c, PATHX_SND_MARK_DIRTY, [handle])?;
                let seg = gcall(c, PATHI_GET_VOICE_SEGMENT, [track, timing])?;
                if (seg as i32) >= 0 {
                    let t0 = rd32(c, item.wrapping_add(ITEM_VALUE));
                    c.sb(item.wrapping_add(ITEM_OPCODE), 2);
                    let a3 = (t0 >> 4) & 0xf;
                    if a3 == 1 {
                        let v = rd32(c, timing.wrapping_add(TIMING_W14));
                        wr32(c, item.wrapping_add(ITEM_VALUE), v);
                    } else if a3 == 0 {
                        let v = rd32(c, timing.wrapping_add(TIMING_W10));
                        wr32(c, item.wrapping_add(ITEM_VALUE), v);
                    } else if a3 == 2 {
                        let v = rd32(c, timing.wrapping_add(TIMING_W18));
                        wr32(c, item.wrapping_add(ITEM_VALUE), v);
                    } else if a3 == 3 {
                        let state = rd32(c, PATH_SELECTED_PLAYER);
                        let a2 = t0 & 0xf;
                        let node = lh_i(c, track.wrapping_add(VOICE_NODE));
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
                            let v = rd32(c, timing.wrapping_add(TIMING_W18));
                            let tick = rd32(c, PATH_TICK);
                            wr32(c, item.wrapping_add(ITEM_VALUE), v);
                            wr32(c, event.wrapping_add(EVENT_TIME), tick);
                        }
                    }
                }
            }
            4 => {
                let aligned = (track & 7) == 0;
                let snap = snapshot_voice(c, track, aligned);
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
                        gcall(c, PATHI_DEBUG_PRINTF, [BAD_NODE_FMT, s0 as u32])?;
                    }
                    s0 = -1;
                    t0_u16 = c.lhu(track.wrapping_add(VOICE_NODE)) as u32;
                } else {
                    let state = rd32(c, PATH_SELECTED_PLAYER);
                    let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                    let count = c.lhu(hdr.wrapping_add(0x12)) as i64;
                    if count < s0 {
                        if rd32(c, PATH_DEBUG_FLAGS) & 0x20 != 0 {
                            gcall(c, PATHI_DEBUG_PRINTF, [BAD_NODE_FMT, s0 as u32])?;
                        }
                        s0 = -1;
                        t0_u16 = c.lhu(track.wrapping_add(VOICE_NODE)) as u32;
                    } else if s0 == -33 {
                        s0 = c.lh(track.wrapping_add(VOICE_NODE)) as i64;
                        t0_u16 = c.lhu(track.wrapping_add(VOICE_NODE)) as u32;
                    } else {
                        t0_u16 = c.lhu(track.wrapping_add(VOICE_NODE)) as u32;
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
                    let handle = rd32(c, track.wrapping_add(VOICE_HANDLE));
                    gcall(c, PATHX_SND_STOP, [handle])?;
                } else if rd32(c, track.wrapping_add(VOICE_F4C)) != 0
                    && c.lbu(track.wrapping_add(VOICE_F2F)) == 0
                {
                    gcall(c, PATHI_COMPUTE_VOICE_STATE, [track])?;
                    let st = rd32(c, track.wrapping_add(VOICE_STATE));
                    if st != 2 && st != 5 {
                        last_result = -9999;
                    }
                }
                if last_result != -9999 {
                    let a2 = c.lbu(track.wrapping_add(VOICE_F01)) as u32;
                    let v0 = gcall(c, PATHI_FOLLOW_PATH, [s6 as u32, s0 as u32, a2])?;
                    c.sh(track.wrapping_add(VOICE_NODE), v0 as u64);
                    let r = gcall(c, PATHI_TRACK_SUBMIT_QUEUE, [track])?;
                    last_result = r as i32;
                    if last_result >= 0 {
                        mark_skip(c, item);
                    } else if last_result != -9999 {
                        let state = rd32(c, PATH_SELECTED_PLAYER);
                        wr32(c, state.wrapping_add(PATH_PENDING_COUNT), saved_count);
                        restore_voice(c, track, aligned, &snap);
                    }
                }
            }
            5 => {
                let bit0 = item_value & 1;
                let handle = rd32(c, track.wrapping_add(VOICE_HANDLE));
                gcall(c, PATHX_SND_SET_PAUSED, [handle, bit0])?;
                c.sb(track.wrapping_add(VOICE_F03), bit0 as u64);
                mark_skip(c, item);
            }
            6 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let v1 = (item_value.wrapping_shl(17) as i32 >> 25) as i32;
                let v0 = item_value >> 16;
                let a1 = (item_value as u8 as i8) as i32 as u32;
                wr32(c, state.wrapping_add(0x14), v0);
                wr32(c, state.wrapping_add(0x18), v1 as u32);
                gcall(c, PATHI_START_VOLUME_RAMP, [track, a1, v1 as u32])?;
                mark_skip(c, item);
            }
            7 => {
                let handle = rd32(c, track.wrapping_add(VOICE_HANDLE));
                let a1 = (item_value as u8 as i8) as i32 as u32;
                let a2 = (item_value >> 8) as u8 as i8 as i32 as u32;
                gcall(c, PATHX_SND_SET_FX_LEVEL, [handle, a1, a2])?;
                mark_skip(c, item);
            }
            8 => {
                let handle = rd32(c, track.wrapping_add(VOICE_HANDLE));
                let a1 = (item_value as u8 as i8) as i32 as u32;
                gcall(c, PATHX_SND_SET_DRY_LEVEL, [handle, a1])?;
                mark_skip(c, item);
            }
            9 => {
                c.sb(track.wrapping_add(VOICE_F34), item_value as u64);
                let volume = c.lb(track.wrapping_add(VOICE_VOLUME)) as u32;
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
                        let node = c.lhu(track.wrapping_add(VOICE_NODE)) as u32;
                        item_value = (item_value & 0xffff_0000) | (node & 0xffff);
                    } else if low16 == -32 {
                        let state = rd32(c, PATH_SELECTED_PLAYER);
                        let field = c.lhu(state.wrapping_add(PATH_STATE_FIELD8)) as u32;
                        item_value = (item_value & 0xffff_0000) | (field & 0xffff);
                    }
                    let state = rd32(c, PATH_SELECTED_PLAYER);
                    let s8 = (item_value.wrapping_shl(8) as i32 >> 24) as i32;
                    let off = s8.wrapping_shl(1) as u32;
                    let at = state.wrapping_add(off).wrapping_add(PATH_STATE_SHORTS);
                    c.sh(at, item_value as u64);
                    mark_skip(c, item);
                }
            }
            11 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let v1 = (item_value.wrapping_shl(17) as i32 >> 25) as i32;
                let v0 = item_value >> 16;
                let a1 = (item_value as u8 as i8) as i32 as u32;
                wr32(c, state.wrapping_add(0x1c), v0);
                wr32(c, state.wrapping_add(0x20), v1 as u32);
                gcall(c, PATHI_START_SEND_RAMP, [track, a1, v1 as u32])?;
                mark_skip(c, item);
            }
            12 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let off = (item_value.wrapping_shl(24) as i32 >> 23) as u32;
                let f40 = rd32(c, state.wrapping_add(PATH_EVENT_OFFSETS));
                let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                let idx = c.lh(f40.wrapping_add(off)) as i32;
                let defptr = hdr.wrapping_add(idx.wrapping_shl(2) as u32);
                let copy = gcall(c, PATHI_COPY_EVENT, [defptr])?;
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let mask = rd32(c, state.wrapping_add(PATH_ID_MASK));
                gcall(c, PATHI_QUEUE_EVENT, [mask, copy])?;
                mark_skip(c, item);
            }
            13..=15 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let idx = (item_value.wrapping_shl(24) as i32 >> 24) as i32;
                if idx != -1 {
                    let f40 = rd32(c, state.wrapping_add(PATH_EVENT_OFFSETS));
                    let hdr = rd32(c, state.wrapping_add(PATH_DATA));
                    let off = (idx as u32).wrapping_shl(1);
                    let table_idx = c.lh(f40.wrapping_add(off)) as i32;
                    let defptr = hdr.wrapping_add(table_idx.wrapping_shl(2) as u32);
                    let a1 = (item_value.wrapping_shl(16) as i32 >> 24) as u32;
                    gcall(c, PATHI_SET_EVENT_DISABLED, [defptr, a1])?;
                } else {
                    gcall(c, PATHI_ENABLE_ALL_EVENTS, [state])?;
                }
                mark_skip(c, item);
            }
            16 => {
                let state = rd32(c, PATH_SELECTED_PLAYER);
                let v1 = (item_value.wrapping_shl(17) as i32 >> 25) as i32;
                let v0 = item_value >> 16;
                let a1 = (item_value as u8 as i8) as i32 as u32;
                wr32(c, state.wrapping_add(0x24), v0);
                wr32(c, state.wrapping_add(0x28), v1 as u32);
                gcall(c, PATHI_START_DRY_RAMP, [track, a1, v1 as u32])?;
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
/// mask names, dispatch by opcode, and return the item's skip bit. Held (not in `TYPED`): see the
/// module note for the `PATHI_getVoiceSegment` out-record frontier.
pub fn path_execute_action(c: &mut Cpu, event: u32, item: u32) -> R<u32> {
    with_stack(c, 0x40, |c, timing| execute_action(c, event, item, timing))
}

// --- Register adapter (test-only while held). ----------------------------------------------

#[allow(dead_code)]
fn a_path_execute_action(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = path_execute_action(c, arg(c, 0), arg(c, 1)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name). `PATH_ExecuteAction` is held (rule 4:
/// legacy `PATHI_getVoiceSegment` out-record read back), so no entry is installed yet.
pub const TYPED: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2240;
    const MAGIC: u32 = 0x5e20_0015;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const BOX: u32 = FIX + 0x100;
    const EVENT: u32 = FIX + 0x1000;
    const HDR: u32 = FIX + 0x2000;
    const IDX_TABLE: u32 = FIX + 0x3000;
    const IDX_TABLE2: u32 = FIX + 0x4000;
    const TRACKS: u32 = FIX + 0x6000;
    const TRACK_STRIDE: u32 = 0x200;
    const STATE: u32 = FIX + 0xa000;
    const COPY_AREA: u32 = FIX + 0xc000;

    // Jump tables the generated body dispatches through (`.rodata`, zero in a fresh test
    // machine): opcode 1..16 at 0x495a30, opcode 1 sub 0..5 at 0x495a70, sub 2/3/4/5 tables
    // at 0x495a90/0x495ab0/0x495ad0/0x495af0.
    const JT_OPCODE: u32 = 0x0049_5a30;
    const JT_SUB1: u32 = 0x0049_5a70;
    const JT_SUB2: u32 = 0x0049_5a90;
    const JT_SUB3: u32 = 0x0049_5ab0;
    const JT_SUB4: u32 = 0x0049_5ad0;
    const JT_SUB5: u32 = 0x0049_5af0;

    const M_FIND_ZERO: u32 = BOX + 0x00;
    const M_SEG_RET: u32 = BOX + 0x04;
    const M_STATE: u32 = BOX + 0x08;
    const M_FOLLOW: u32 = BOX + 0x0c;
    const M_SUBMIT: u32 = BOX + 0x10;
    const M_FX: u32 = BOX + 0x14;
    const M_DRY: u32 = BOX + 0x18;
    const M_COPY: u32 = BOX + 0x1c;
    const M_SEG_DATA: u32 = BOX + 0x40;

    const SEEDS: u32 = 400;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn pick(r: &mut Rng, xs: &[u32]) -> u32 {
        xs[(r.next_u32() as usize) % xs.len()]
    }

    fn ret_sx(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! fake_fn {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                let v: u32 = { $body };
                ret_sx($c, v);
            }
        };
    }

    fake_fn!(fake_find_voice, s14, f_003d5290__generated, |c| {
        let id = c.g[A0][0] as u32;
        let low = id & 0x00ff_ffff;
        if low == 0 {
            0
        } else {
            let bit = low.trailing_zeros();
            let mode = c.bus.read32(M_FIND_ZERO);
            if mode != 0 && bit % mode == 0 {
                0
            } else {
                TRACKS + bit * TRACK_STRIDE
            }
        }
    });
    fake_fn!(fake_mark_dirty, s08, f_002aec28__generated, |_c| 0);
    fake_fn!(fake_get_voice_segment, s14, f_003d32b8__generated, |c| {
        let a1 = c.g[A1][0] as u32;
        for i in 0..8u32 {
            let w = c.bus.read32(M_SEG_DATA + 4 * i);
            c.bus.write32(a1.wrapping_add(4 * i), w);
        }
        c.bus.read32(M_SEG_RET)
    });
    fake_fn!(fake_debug_printf, s14, f_003d1658__generated, |_c| 0);
    fake_fn!(fake_compute_voice_state, s14, f_003d0cc8__generated, |c| {
        let track = c.g[A0][0] as u32;
        let state = c.bus.read32(M_STATE);
        c.bus.write32(track.wrapping_add(0x100), state);
        state
    });
    fake_fn!(fake_snd_stop, s08, f_002af838__generated, |_c| 0);
    fake_fn!(fake_follow_path, s14, f_003d3900__generated, |c| {
        c.bus.read32(M_FOLLOW)
    });
    fake_fn!(fake_submit_queue, s14, f_003d41a8__generated, |c| {
        c.bus.read32(M_SUBMIT)
    });
    fake_fn!(fake_skip_next_block, s14, f_003d0c20__generated, |_c| 0);
    fake_fn!(fake_skip_block_end, s14, f_003d0b78__generated, |_c| 0);
    fake_fn!(fake_set_paused, s08, f_002af7a0__generated, |_c| 0);
    fake_fn!(fake_start_volume_ramp, s14, f_003d6378__generated, |_c| 0);
    fake_fn!(fake_start_send_ramp, s14, f_003d63f8__generated, |_c| 0);
    fake_fn!(fake_start_dry_ramp, s14, f_003d6448__generated, |_c| 0);
    fake_fn!(fake_set_fx_level, s08, f_002af4e0__generated, |_c| 0);
    fake_fn!(fake_set_dry_level, s08, f_002af580__generated, |_c| 0);
    fake_fn!(fake_get_fx_level, s08, f_002af4b0__generated, |c| {
        c.bus.read32(M_FX)
    });
    fake_fn!(fake_get_dry_level, s08, f_002af480__generated, |c| {
        c.bus.read32(M_DRY)
    });
    fake_fn!(fake_copy_event, s14, f_003d2068__generated, |c| {
        c.bus.read32(M_COPY)
    });
    fake_fn!(fake_queue_event, s14, f_003d1f80__generated, |_c| 0);
    fake_fn!(fake_set_voice_level, s14, f_003d62c8__generated, |_c| 0);
    fake_fn!(fake_set_event_disabled, s14, f_003d21c0__generated, |_c| 0);
    fake_fn!(fake_enable_all_events, s14, f_003d2218__generated, |_c| 0);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D5290),
                fake_find_voice,
                prev_cell(fake_find_voice),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AEC28),
                fake_mark_dirty,
                prev_cell(fake_mark_dirty),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D32B8),
                fake_get_voice_segment,
                prev_cell(fake_get_voice_segment),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D1658),
                fake_debug_printf,
                prev_cell(fake_debug_printf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D0CC8),
                fake_compute_voice_state,
                prev_cell(fake_compute_voice_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF838),
                fake_snd_stop,
                prev_cell(fake_snd_stop),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D3900),
                fake_follow_path,
                prev_cell(fake_follow_path),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D41A8),
                fake_submit_queue,
                prev_cell(fake_submit_queue),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D0C20),
                fake_skip_next_block,
                prev_cell(fake_skip_next_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D0B78),
                fake_skip_block_end,
                prev_cell(fake_skip_block_end),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF7A0),
                fake_set_paused,
                prev_cell(fake_set_paused),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D6378),
                fake_start_volume_ramp,
                prev_cell(fake_start_volume_ramp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D63F8),
                fake_start_send_ramp,
                prev_cell(fake_start_send_ramp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D6448),
                fake_start_dry_ramp,
                prev_cell(fake_start_dry_ramp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF4E0),
                fake_set_fx_level,
                prev_cell(fake_set_fx_level),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF580),
                fake_set_dry_level,
                prev_cell(fake_set_dry_level),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF4B0),
                fake_get_fx_level,
                prev_cell(fake_get_fx_level),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF480),
                fake_get_dry_level,
                prev_cell(fake_get_dry_level),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D2068),
                fake_copy_event,
                prev_cell(fake_copy_event),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D1F80),
                fake_queue_event,
                prev_cell(fake_queue_event),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D62C8),
                fake_set_voice_level,
                prev_cell(fake_set_voice_level),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D21C0),
                fake_set_event_disabled,
                prev_cell(fake_set_event_disabled),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D2218),
                fake_enable_all_events,
                prev_cell(fake_enable_all_events),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn install_jump_tables(c: &mut Cpu) {
        const OPCODES: [u32; 16] = [
            0x003d_03fc,
            0x003c_fcf4,
            0x003c_fd1c,
            0x003c_fe30,
            0x003d_01b8,
            0x003d_01dc,
            0x003d_0278,
            0x003d_029c,
            0x003d_0364,
            0x003d_0380,
            0x003d_0210,
            0x003d_02b8,
            0x003d_0308,
            0x003d_0308,
            0x003d_0308,
            0x003d_0244,
        ];
        const SUB1: [u32; 8] = [
            0x003d_09e8,
            0x003d_0430,
            0x003d_04b0,
            0x003d_08e4,
            0x003d_09a0,
            0x003d_0964,
            0,
            0,
        ];
        const SUB2: [u32; 8] = [
            0x003d_09e8,
            0x003d_0504,
            0x003d_05b8,
            0x003d_066c,
            0x003d_0718,
            0x003d_07b4,
            0x003d_0848,
            0,
        ];
        const CMP: [u32; 8] = [
            0x003d_09e8,
            0x003d_0914,
            0x003d_0924,
            0x003d_0934,
            0x003d_0948,
            0x003d_095c,
            0x003d_09dc,
            0,
        ];
        for (i, w) in OPCODES.iter().enumerate() {
            put32(c, JT_OPCODE + 4 * i as u32, *w);
        }
        for (i, w) in SUB1.iter().enumerate() {
            put32(c, JT_SUB1 + 4 * i as u32, *w);
        }
        for (i, w) in SUB2.iter().enumerate() {
            put32(c, JT_SUB2 + 4 * i as u32, *w);
        }
        for (base, table) in [(JT_SUB3, &CMP), (JT_SUB4, &CMP), (JT_SUB5, &CMP)] {
            for (i, w) in table.iter().enumerate() {
                put32(c, base + 4 * i as u32, *w);
            }
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x003c_fc30, 0);
        c.pc = 0x003c_fc30;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        install_jump_tables(c);
        c.bus.write64(RESULT, 0);

        // Fixture storage.
        fill(c, &mut r, FIX, 0x1000 / 4);
        c.bus.write64(RESULT, 0);
        fill(c, &mut r, EVENT, 0x400 / 4);
        fill(c, &mut r, TRACKS, 24 * TRACK_STRIDE / 4);
        fill(c, &mut r, STATE, 0x1000 / 4);
        fill(c, &mut r, COPY_AREA, 0x1000 / 4);

        // Header / node records: some zero low16 (lh(rec) == 0) and some zero high bits so
        // the equality and order comparisons in opcode 1's sub-selectors all occur.
        for i in 0..0x200u32 {
            let mut w = r.next_u32();
            if i % 8 == 0 {
                w &= 0xffff_0000;
            } else if i % 8 == 1 {
                w &= 0x000f_ffff;
            } else if i % 8 == 2 {
                w &= 0x0000_ffff;
            }
            put32(c, HDR + 4 * i, w);
        }
        for i in 0..0x300u32 {
            put16(c, IDX_TABLE + 2 * i, (r.next_u32() % 64) as u16);
        }
        for i in 0..0x200u32 {
            put16(c, IDX_TABLE2 + 2 * i, (r.next_u32() % 64) as u16);
        }

        // Voices.
        for j in 0..24u32 {
            let t = TRACKS + j * TRACK_STRIDE;
            let f30 = if r.next_u32() % 5 == 0 {
                0
            } else {
                HDR + 4 * (r.next_u32() % 64)
            };
            put32(c, t + VOICE_F30, f30);
            put16(c, t + VOICE_NODE, (r.next_u32() % 40) as u16);
            put32(c, t + VOICE_HANDLE, r.next_u32() % 6);
            c.bus.write8(t + VOICE_F2F, (r.next_u32() % 2) as u8);
            put32(c, t + VOICE_F4C, r.next_u32() % 2);
            c.bus.write8(t + VOICE_F34, r.next_u32() as u8);
            c.bus.write8(t + VOICE_VOLUME, r.next_u32() as u8);
            c.bus.write8(t + VOICE_F01, r.next_u32() as u8);
            c.bus.write8(t + VOICE_F03, r.next_u32() as u8);
            put32(
                c,
                t + VOICE_STATE,
                [2u32, 3, 5, 7][(r.next_u32() % 4) as usize],
            );
        }

        // Selected player state.
        let state = STATE;
        put32(c, state + PATH_ID_MASK, r.next_u32());
        put32(c, state + PATH_DATA, HDR);
        put32(c, state + PATH_NODE_INDEX, IDX_TABLE);
        put32(c, state + PATH_EVENT_OFFSETS, IDX_TABLE2);
        put32(c, state + PATH_PENDING_COUNT, r.next_u32() % 12);
        put16(c, state + 0x12, (r.next_u32() % 10) as u16);
        put16(c, state + PATH_STATE_FIELD8, r.next_u32() as u16);
        for j in 0..16u32 {
            put16(
                c,
                state + PATH_STATE_SHORTS + 2 * j,
                (r.next_u32() % 12) as u16,
            );
        }
        put16(c, state + PATH_STATE_SHORTS, 0);
        put32(c, PATH_SELECTED_PLAYER, state);
        put32(c, PATH_TICK, r.next_u32() % 200);
        put32(c, PATH_DEBUG_FLAGS, if seed % 7 == 0 { 0x20 } else { 0 });
        put16(c, HDR + 0x12, (r.next_u32() % 10) as u16);

        // Action item and event.
        let k = seed;
        let opcode: u8 = if k % 3 == 0 {
            1
        } else {
            let ops = [0u8, 17, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
            ops[((k / 3) % ops.len() as u32) as usize]
        };
        let c1 = k / 3;
        let low16 = match k % 8 {
            0 => 0xffdf,
            1 => 0xffe0,
            2 => 0xfff0,
            3 => 0xffe1,
            4 => 0xfff1,
            5 => r.next_u32() & 0xffff,
            6 => (((c1 / 8) % 16) << 4) | (r.next_u32() & 0xf),
            _ => 0xffff,
        };
        let byte2 = match c1 % 7 {
            0 => 0u32,
            1 => 1,
            2 => 2,
            3 => 0x80,
            4 => 0xe0,
            5 => 0xff,
            _ => r.next_u32() & 0xff,
        };
        let byte3 = if c1 % 7 < 3 {
            0
        } else {
            match (c1 / 7) % 3 {
                0 => 1,
                1 => 0xff,
                _ => r.next_u32() & 0xff,
            }
        };
        let item_value = low16 | (byte2 << 16) | (byte3 << 24);

        let flags = if opcode == 1 {
            let sub = c1 % 8;
            let t1 = (c1 / 8) % 8;
            let blockkind = (c1 / 8) % 4;
            let met = (c1 / 16) & 1;
            let init_skip = (c1 / 32) & 1;
            let mut f = r.next_u32();
            f &= !(0xff00u32 | 0x000f_0000 | 0x0030_0000 | 0x0040_0000 | 0x0380_0000 | 0x0400_0000);
            f |= 1 << 8;
            f |= (sub & 0xf) << 16;
            f |= (blockkind & 3) << 20;
            f |= (met & 1) << 22;
            f |= (t1 & 7) << 23;
            f |= (init_skip & 1) << 26;
            f
        } else {
            let mut f = r.next_u32();
            f &= !0xff00u32;
            f |= (opcode as u32) << 8;
            f
        };

        let ev = EVENT;
        let n = 2 + (r.next_u32() % 12) as u16;
        let hi = (r.next_u32() & 0xffc0) as u16;
        put16(c, ev + EVENT_ITEM_COUNT, hi | n);
        put32(c, ev + EVENT_TIME, r.next_u32() % 0x80);
        let item = ev + 0x10 + 0x10 * (r.next_u32() % n as u32);
        let bits = match k % 5 {
            0 => 1u32 << (r.next_u32() % 24),
            1 => (1u32 << (r.next_u32() % 24)) | (1u32 << (r.next_u32() % 24)),
            2 => 0x00ff_ffff,
            3 => (r.next_u32() & 0x00ff_ffff) | 1,
            _ => (1u32 << (k % 24)) | (1u32 << ((k * 7 + 3) % 24)),
        };
        let top = pick(&mut r, &[0xff, 0x11, 0x33, 0x0f, 0xf0, 0x01, 0x00]) << 24;
        let mask = top | bits;
        put32(c, item, mask);
        put32(c, item + 4, r.next_u32());
        put32(c, item + ITEM_FLAGS, flags);
        put32(c, item + ITEM_VALUE, item_value);

        // Mailbox for the faked callees.
        put32(c, M_FIND_ZERO, pick(&mut r, &[0, 0, 0, 2, 3, 5, 7, 31, 1]));
        let seg_ret = if seed % 5 == 0 {
            0xffff_fff0u32
        } else {
            r.next_u32() % 4
        };
        put32(c, M_SEG_RET, seg_ret);
        for i in 0..8u32 {
            put32(c, M_SEG_DATA + 4 * i, r.next_u32());
        }
        put32(c, M_STATE, pick(&mut r, &[2, 3, 5, 7, 2, 5, 0, 9]));
        put32(
            c,
            M_FOLLOW,
            pick(&mut r, &[(-1i32) as u32, 0, 5, (-5i32) as u32]),
        );
        put32(
            c,
            M_SUBMIT,
            pick(
                &mut r,
                &[1, (-1i32) as u32, (-9999i32) as u32, (-3i32) as u32, 0],
            ),
        );
        let iv = item_value as i32;
        put32(
            c,
            M_FX,
            pick(
                &mut r,
                &[
                    iv as u32,
                    iv.wrapping_add(1) as u32,
                    iv.wrapping_sub(1) as u32,
                    (-1i32) as u32,
                    0,
                    100,
                ],
            ),
        );
        put32(
            c,
            M_DRY,
            pick(
                &mut r,
                &[
                    iv as u32,
                    iv.wrapping_add(1) as u32,
                    iv.wrapping_sub(1) as u32,
                    (-1i32) as u32,
                    0,
                    100,
                ],
            ),
        );
        put32(
            c,
            M_COPY,
            pick(&mut r, &[0, COPY_AREA, COPY_AREA + 0x10, COPY_AREA + 0x40]),
        );

        c.g[A0][0] = sx(ev);
        c.g[A1][0] = sx(item);
    }

    fn old_path_execute_action(c: &mut Cpu) {
        ssx3_ee::s14::f_003cfc30__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_path_execute_action(c: &mut Cpu) {
        a_path_execute_action(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Boundary against the generated body: every opcode 0..17 (opcode 1 sub-selectors 0..7,
    /// block kinds, met/skip bits, comparison selectors 0..7), condition/tail skip/block paths,
    /// waits on both sides of the time compare, segment timing branches, snapshot/submit/
    /// restore, event post/enable/mark branches, debug-print error path and both return values.
    /// Unreached: the unaligned voice snapshot/restore copy branch (voice pointers are 8-aligned
    /// in the fixture and the old body's plain voice loads/stores require alignment).
    #[test]
    fn path_execute_action_boundary() {
        fakes::boundary(
            old_path_execute_action,
            new_path_execute_action,
            SEEDS,
            &|c, seed| setup(c, seed),
        );
    }
}
