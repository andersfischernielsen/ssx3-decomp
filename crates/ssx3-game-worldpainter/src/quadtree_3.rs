//! `quadtree_3` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-3`): the memory card's per-frame state machine,
//! `cPS2MemCard_Update` (0x002c55d8).
//!
//! The `cPS2MemCard` object stays in guest RAM at its real layout and is accessed through the named
//! offsets below; the gp-relative `sceMc` outputs (`gp + 0x848 .. 0x854`) and the two state jump
//! tables are read/written in place. Calls into code that is still register-level stay calls by
//! address with whole 64-bit `a0`..`a3` lanes. The native switch dispatches on the state value
//! directly; the check words of states 12..14 are the three real `.rodata` words.
//!
//! Accepted stack bridge: the old 0xb0-byte frame is replaced by a scratch frame of the same size,
//! used for the `sceMcSync` command word and to keep stack-lent pointers in the same window.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! cycle-driven event checks at the loop back edges, stale argument registers for callees that
//! ignore them, and incidental `v0`/`v1` leftovers of the void entry. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest function addresses. -----------------------------------------------------------------

const MEM_FILL: u32 = 0x003e_6448;
const MC_SYNC: u32 = 0x0040_a360;
const STRLEN: u32 = 0x0041_6810;
const STRCPY: u32 = 0x0041_66f4;
const SPRINTF: u32 = 0x0041_7828;
const ASYNC_IS_DONE: u32 = 0x003d_f980;
const ASYNC_RESULT: u32 = 0x003d_f9d8;

const SJIS_TO_ASCII: u32 = 0x002c_2268;
const DO_LIST_DIR: u32 = 0x002c_4210;
const DO_GET_SAVE_DIR_ENTRY: u32 = 0x002c_42b0;
const DO_FORMAT: u32 = 0x002c_4388;
const DO_DELETE_SAVE: u32 = 0x002c_4410;
const SET_STATE: u32 = 0x002c_48c0;
const GET_PORT_ERROR: u32 = 0x002c_51d0;
const CLEAR_PORT_INFO: u32 = 0x002c_5250;
const CLEAR_DIR_CACHE: u32 = 0x002c_5278;
const CLEAR_DIR_ENTRY: u32 = 0x002c_52d8;
const MARK_SAVE_INVALID: u32 = 0x002c_5570;
const MARK_SLOTS_WITHOUT_SPACE: u32 = 0x002c_6280;
const IS_MC_ERROR: u32 = 0x002c_63e8;
const DO_LIST_DIR_ALL: u32 = 0x002c_6848;
const DO_OPEN: u32 = 0x002c_69a0;
const DO_CLOSE: u32 = 0x002c_6a28;
const DO_SEEK: u32 = 0x002c_6a88;
const DO_FLUSH: u32 = 0x002c_6b00;
const DO_READ: u32 = 0x002c_6b78;
const DO_WRITE: u32 = 0x002c_6bf8;
const DO_MKDIR: u32 = 0x002c_6c88;
const DO_DELETE: u32 = 0x002c_6d18;

// --- Guest layouts and constants. ---------------------------------------------------------------

const MCU_STATE: u32 = 0x04;
const MCU_PORT: u32 = 0x0c;
const MCU_PORT2: u32 = 0x10;
const MCU_COUNT: u32 = 0x14;
const MCU_RESULT: u32 = 0x18;
const MCU_SLOT: u32 = 0x1c;
const MCU_SIZE: u32 = 0x20;
const MCU_EXPECT: u32 = 0x24;
const MCU_INDEX: u32 = 0x28;
const MCU_ASYNC_A: u32 = 0x30;
const MCU_ASYNC_B: u32 = 0x34;
const MCU_HANDLE: u32 = 0x38;
const MCU_ACTIVE: u32 = 0x3c;
const MCU_BUSY: u32 = 0x40;
const MCU_REQ_1E: u32 = 0x44;
const MCU_REQ_18: u32 = 0x48;
const MCU_DIR_COUNT: u32 = 0x50;
const MCU_LIST_RESULT: u32 = 0x54;
const MCU_NAME: u32 = 0x58;
const MCU_PATH: u32 = 0x79;
const MCU_DIR: u32 = 0xb9;
const MCU_PORTS: u32 = 0x17c;
const MCU_ENTRIES: u32 = 0x1a4;
const MCU_ICON_ID: u32 = 0x488;
const MCU_CHECK: u32 = 0x490;
const MCU_DIRBUF: u32 = 0x4e0;

const MCU_PORT_STRIDE: u32 = 0x14;
const PORTS_TYPE: u32 = 0x00;
const PORTS_FREE: u32 = 0x04;
const PORTS_STATUS: u32 = 0x08;
const PORTS_FORMATTED: u32 = 0x0c;
const PORTS_CHANGED: u32 = 0x10;

const ENTRY_STRIDE: u32 = 0x78;
const ENTRY_NAME: u32 = 0x0c;
const ENTRY_TITLE: u32 = 0x4c;
const ENTRY_ICON: u32 = 0x6e;
const DIR_STRIDE: u32 = 0x40;

const GP_TYPE: u32 = 0x848;
const GP_FREE: u32 = 0x84c;
const GP_RESULT: u32 = 0x850;
const GP_FORMAT: u32 = 0x854;

const PATH_FMT: u32 = 0x004a_3948;
const PATH_EXT: u32 = 0x0048_7460;
const SJIS_TABLE: u32 = 0x0053_77b8;
const CHECK_WORDS: [u32; 3] = [0x0001_1db8, 0, 0];

const VT_BUSY_SLOT: u32 = 0x248;
const VT_INVALID_SLOT: u32 = 0x140;
const VT_SAVE_SLOT: u32 = 0x218;

const FRAME_BYTES: u32 = 0xb0;

// The step targets of the real state table at 0x00486350.
const STEP_NOOP: u32 = 0x002c_6074;
const STEP_WAIT2: u32 = 0x002c_5914;
const STEP_TO4: u32 = 0x002c_5958;
const STEP_LIST_DIR: u32 = 0x002c_596c;
const STEP_GET_DIR_ENTRY: u32 = 0x002c_5998;
const STEP_MATCH: u32 = 0x002c_59c4;
const STEP_STORE_8: u32 = 0x002c_5a98;
const STEP_TO_B: u32 = 0x002c_5aec;
const STEP_SJIS: u32 = 0x002c_5ab4;
const STEP_CHECK_HEADER: u32 = 0x002c_5b00;
const STEP_CHECK_WORD: u32 = 0x002c_5b68;
const STEP_NEXT_SLOT: u32 = 0x002c_5be8;
const STEP_MARK_SLOTS: u32 = 0x002c_5c00;
const STEP_STATE35: u32 = 0x002c_5c10;
const STEP_FORMAT: u32 = 0x002c_5c30;
const STEP_DELETE_SAVE: u32 = 0x002c_5c5c;
const STEP_ASYNC: u32 = 0x002c_5c88;
const STEP_STORE_NEXT: u32 = 0x002c_5cbc;
const STEP_SET_24: u32 = 0x002c_5cd0;
const STEP_SET_1C: u32 = 0x002c_5d00;
const STEP_SET_3A: u32 = 0x002c_5d30;
const STEP_NEXT_STATE: u32 = 0x002c_5d44;
const STEP_SET_16: u32 = 0x002c_5d58;
const STEP_SET_34: u32 = 0x002c_5d88;
const STEP_SIZE_CHECK: u32 = 0x002c_5d9c;
const STEP_FILL_SLOT: u32 = 0x002c_5dd8;
const STEP_LIST_DIR_ALL: u32 = 0x002c_5e48;
const STEP_STORE_LIST: u32 = 0x002c_5e74;
const STEP_OPEN: u32 = 0x002c_5e80;
const STEP_CLOSE: u32 = 0x002c_5eac;
const STEP_SEEK: u32 = 0x002c_5ee4;
const STEP_FLUSH: u32 = 0x002c_5f1c;
const STEP_READ: u32 = 0x002c_5f54;
const STEP_WRITE: u32 = 0x002c_5f8c;
const STEP_MKDIR: u32 = 0x002c_5fc4;
const STEP_DELETE: u32 = 0x002c_5ff0;
const STEP_STORE_64: u32 = 0x002c_601c;
const STEP_STORE_74: u32 = 0x002c_6024;
const STEP_STATE0: u32 = 0x002c_6070;
const STEP_RETURN: u32 = 0x002c_60f8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tail {
    Return,
    Ports,
}

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

fn call(c: &mut Cpu, target: u32, ret: u32, args: [u64; 4]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, ret)?;
    Ok(c.g[V0][0])
}

fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

fn sync_polls(state: u32) -> bool {
    matches!(
        state,
        2 | 6
            | 8
            | 9
            | 10
            | 11
            | 12
            | 13
            | 14
            | 15
            | 18
            | 22
            | 23
            | 24
            | 28
            | 29
            | 30
            | 35
            | 36
            | 37
            | 38
            | 39
            | 41
            | 42
            | 43
            | 45
            | 46
            | 47
            | 49
            | 50
            | 51
            | 54
            | 55
            | 56
            | 57
            | 58
            | 59
            | 61
            | 64
            | 66
            | 68
            | 70
            | 72
            | 74
            | 76
            | 78
    )
}

fn step_target(state: u32) -> u32 {
    match state {
        0 | 1 | 4 | 18 | 24 | 26 | 30 | 31 | 32 | 33 | 43 | 47 | 51 | 59 | 62 | 76 | 78 => {
            STEP_NOOP
        }
        2 => STEP_WAIT2,
        3 => STEP_TO4,
        5 => STEP_LIST_DIR,
        6 => STEP_MATCH,
        7 => STEP_MARK_SLOTS,
        8 => STEP_STORE_8,
        9 => STEP_TO_B,
        10 => STEP_SJIS,
        11 => STEP_CHECK_HEADER,
        12 | 13 | 14 => STEP_CHECK_WORD,
        15 | 16 => STEP_NEXT_SLOT,
        17 => STEP_FORMAT,
        19 => STEP_DELETE_SAVE,
        20 => STEP_SET_24,
        21 => STEP_SET_16,
        22 | 28 | 37 | 41 | 45 | 49 => STEP_STORE_NEXT,
        23 => STEP_SET_34,
        25 => STEP_FILL_SLOT,
        27 => STEP_SET_1C,
        29 => STEP_SIZE_CHECK,
        34 => STEP_GET_DIR_ENTRY,
        35 => STEP_STATE35,
        36 | 38 | 39 | 42 | 46 | 50 | 54 | 57 | 58 => STEP_NEXT_STATE,
        40 | 44 | 48 => STEP_ASYNC,
        52 | 53 => STEP_RETURN,
        55 | 56 => STEP_SET_3A,
        60 => STEP_LIST_DIR_ALL,
        61 => STEP_STORE_LIST,
        63 => STEP_OPEN,
        64 => STEP_STORE_64,
        65 => STEP_SEEK,
        66 | 68 | 70 | 72 => STEP_STATE0,
        67 => STEP_READ,
        69 => STEP_WRITE,
        71 => STEP_FLUSH,
        73 => STEP_CLOSE,
        74 => STEP_STORE_74,
        75 => STEP_MKDIR,
        77 => STEP_DELETE,
        _ => STEP_NOOP,
    }
}

fn vcall_slot(c: &mut Cpu, this_full: u64, slot_off: u32, ret: u32) -> R<u64> {
    let this = this_full as u32;
    let vt = c.lw(this) as u32;
    let a1 = c.lw(this.wrapping_add(MCU_INDEX));
    let delta = c.lh(vt.wrapping_add(slot_off)) as u32;
    let target = c.lw(vt.wrapping_add(slot_off + 4)) as u32;
    let a0 = sx(this.wrapping_add(delta));
    call(c, target, ret, [a0, a1, 0, 0])
}

fn card_busy(c: &mut Cpu, this_full: u64, ret: u32) -> R<bool> {
    let this = this_full as u32;
    let vt = c.lw(this) as u32;
    let delta = c.lh(vt.wrapping_add(VT_BUSY_SLOT)) as u32;
    let target = c.lw(vt.wrapping_add(VT_BUSY_SLOT + 4)) as u32;
    let a0 = sx(this.wrapping_add(delta));
    let v0 = call(c, target, ret, [a0, 0, 0, 0])?;
    Ok(v0 != 0)
}

fn set_state(c: &mut Cpu, this_full: u64, state: u32, ret: u32) -> R<()> {
    call(c, SET_STATE, ret, [this_full, state as u64, 0, 0])?;
    Ok(())
}

// --- The update state machine. -----------------------------------------------------------------

fn collect_request(c: &mut Cpu, this_full: u64, frame: u32) -> R<bool> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    wr(c, gp.wrapping_add(GP_RESULT), 0);
    wr(c, frame, 0);
    let v0 = call(
        c,
        MC_SYNC,
        0x002c_5664,
        [1, sx(frame), sx(gp.wrapping_add(GP_RESULT)), 0],
    )?;
    let running = v0 == 0;
    let mut result = rd(c, gp.wrapping_add(GP_RESULT));
    if running {
        return Ok(true);
    }
    let changed = sx(result) == u64::MAX || sx(result) == sx(0xffff_fffe);
    let v0_after;
    if changed {
        let port2 = rd(c, this.wrapping_add(MCU_PORT2));
        let base = this.wrapping_add(port2.wrapping_mul(MCU_PORT_STRIDE));
        wr(c, base.wrapping_add(MCU_PORTS + PORTS_CHANGED), 1);
        result = rd(c, gp.wrapping_add(GP_RESULT));
        v0_after = sx(result.wrapping_add(0x13));
    } else {
        v0_after = sx(result.wrapping_add(0x13));
    }
    let mut card_error = v0_after < 9;
    if !card_error {
        for bias in [0x31u32, 0x3b, 0x4f] {
            if sx(result.wrapping_add(bias)) < 0xa {
                card_error = true;
                break;
            }
        }
    }
    if card_error {
        wr(c, gp.wrapping_add(GP_RESULT), 0xffff_fff6);
    }
    let result_word = sx(rd(c, gp.wrapping_add(GP_RESULT)));
    let v0 = call(c, IS_MC_ERROR, 0x002c_56e4, [this_full, result_word, 0, 0])?;
    if v0 == 0 {
        let typ = rd(c, gp.wrapping_add(GP_TYPE));
        if typ != 2 {
            wr(c, gp.wrapping_add(GP_RESULT), 0xffff_d8ee);
        } else {
            let format = rd(c, gp.wrapping_add(GP_FORMAT));
            if format == 0 {
                wr(c, gp.wrapping_add(GP_RESULT), 0xffff_fffe);
            }
        }
    }
    let port2_first = rd(c, this.wrapping_add(MCU_PORT2));
    let a1 = rd(c, gp.wrapping_add(GP_RESULT));
    let base_first = this.wrapping_add(port2_first.wrapping_mul(MCU_PORT_STRIDE));
    wr(c, this.wrapping_add(MCU_BUSY), 0);
    let a2 = rd(c, gp.wrapping_add(GP_TYPE));
    let a3 = rd(c, gp.wrapping_add(GP_FREE));
    let t0 = rd(c, gp.wrapping_add(GP_FORMAT));
    wr(c, base_first.wrapping_add(MCU_PORTS + PORTS_STATUS), a1);
    let p2 = rd(c, this.wrapping_add(MCU_PORT2));
    let b2 = this.wrapping_add(p2.wrapping_mul(MCU_PORT_STRIDE));
    wr(c, b2.wrapping_add(MCU_PORTS + PORTS_TYPE), a2);
    let p3 = rd(c, this.wrapping_add(MCU_PORT2));
    let b3 = this.wrapping_add(p3.wrapping_mul(MCU_PORT_STRIDE));
    wr(c, b3.wrapping_add(MCU_PORTS + PORTS_FREE), a3);
    let p4 = rd(c, this.wrapping_add(MCU_PORT2));
    let b4 = this.wrapping_add(p4.wrapping_mul(MCU_PORT_STRIDE));
    wr(c, b4.wrapping_add(MCU_PORTS + PORTS_FORMATTED), t0);
    Ok(false)
}

fn poll_request(c: &mut Cpu, this_full: u64, gp: u32) -> R<Option<Tail>> {
    let this = this_full as u32;
    wr(c, this.wrapping_add(MCU_ACTIVE), 0);
    let v0 = call(
        c,
        MC_SYNC,
        0x002c_57ac,
        [1, 0, sx(gp.wrapping_add(GP_RESULT)), 0],
    )?;
    if v0 == 0 {
        return Ok(Some(Tail::Return));
    }
    let mut result = rd(c, gp.wrapping_add(GP_RESULT));
    let changed = sx(result) == u64::MAX;
    wr(c, this.wrapping_add(MCU_ACTIVE), 1);
    if changed {
        let port = rd(c, this.wrapping_add(MCU_PORT));
        let base = this.wrapping_add(port.wrapping_mul(MCU_PORT_STRIDE));
        wr(c, base.wrapping_add(MCU_PORTS + PORTS_CHANGED), 1);
    }
    result = rd(c, gp.wrapping_add(GP_RESULT));
    if (sx(result) as i64) < 0 {
        let state = rd(c, this.wrapping_add(MCU_STATE));
        let is_36 = state == 0x24;
        let allow_missing = is_36 || sx(state.wrapping_sub(0x36)) < 6;
        if allow_missing {
            if result == 0xffff_fffc {
                wr(c, gp.wrapping_add(GP_RESULT), 0);
            }
            result = rd(c, gp.wrapping_add(GP_RESULT));
        } else {
            let reading = sx(state.wrapping_sub(8)) < 8;
            result = rd(c, gp.wrapping_add(GP_RESULT));
            if reading && sx(result) != u64::MAX {
                let v0 = call(c, IS_MC_ERROR, 0x002c_5820, [this_full, sx(result), 0, 0])?;
                result = rd(c, gp.wrapping_add(GP_RESULT));
                if v0 == 0 {
                    vcall_slot(c, this_full, VT_INVALID_SLOT, 0x002c_5840)?;
                    call(c, SET_STATE, 0x002c_5bbc, [this_full, 0x10, 0, 0])?;
                    return Ok(Some(Tail::Return));
                }
            }
        }
        if (sx(result) as i64) < 0 {
            let state = rd(c, this.wrapping_add(MCU_STATE));
            let clear = state == 0x23 || state == 7;
            let state_after = if clear {
                call(c, CLEAR_DIR_ENTRY, 0x002c_5880, [this_full, 0, 0, 0])?;
                rd(c, this.wrapping_add(MCU_STATE))
            } else {
                state
            };
            if state_after == 0x13 {
                wr(c, this.wrapping_add(MCU_SLOT), 0xffff_ffff);
            }
            call(c, SET_STATE, 0x002c_5dbc, [this_full, 1, 0, 0])?;
            return Ok(Some(Tail::Return));
        }
    }
    let port = rd(c, this.wrapping_add(MCU_PORT));
    let base = this.wrapping_add(port.wrapping_mul(MCU_PORT_STRIDE));
    wr(c, base.wrapping_add(MCU_PORTS + PORTS_STATUS), 0);
    Ok(None)
}

fn match_slots(c: &mut Cpu, this_full: u64, gp: u32) -> R<Tail> {
    let this = this_full as u32;
    let count = rd(c, this.wrapping_add(MCU_COUNT));
    wr(c, this.wrapping_add(MCU_DIR_COUNT), count);
    call(
        c,
        MEM_FILL,
        0x002c_59dc,
        [sx(this.wrapping_add(MCU_ENTRIES)), 0, 0x2d0, 0],
    )?;
    let count = rd(c, this.wrapping_add(MCU_COUNT));
    if (count as i32) > 0 {
        let mut a0: u32 = 0;
        let mut v0 = sx(a0.wrapping_add(0x31));
        loop {
            let dir_count = rd(c, this.wrapping_add(MCU_DIR_COUNT));
            let digit = (v0 & 0xff) as u64;
            let mut s2: u32 = 0;
            let empty = (dir_count as i32) <= 0;
            let s7 = a0.wrapping_add(1);
            if empty {
                v0 = sx(rd(c, this.wrapping_add(MCU_COUNT)));
            } else {
                let s4 = this.wrapping_add(MCU_DIRBUF);
                let mut s3: u32 = 0xffff_ffff;
                let mut s0: u32 = s4;
                let entry = this
                    .wrapping_add(a0.wrapping_mul(ENTRY_STRIDE))
                    .wrapping_add(MCU_ENTRIES);
                loop {
                    let len_v = call(c, STRLEN, 0x002c_5a28, [sx(s0), 0, 0, 0])?;
                    let blank = len_v == 0;
                    let mut matched = false;
                    if blank {
                        v0 = sx(rd(c, this.wrapping_add(MCU_COUNT)));
                    } else {
                        let at = s4.wrapping_add((len_v as u32).wrapping_add(s3));
                        let ch = c.bus.read8(at) as u64;
                        if ch != digit {
                            v0 = sx(rd(c, this.wrapping_add(MCU_COUNT)));
                        } else {
                            call(
                                c,
                                STRCPY,
                                0x002c_5a4c,
                                [sx(entry.wrapping_add(ENTRY_NAME)), sx(s0), 0, 0],
                            )?;
                            v0 = sx(rd(c, this.wrapping_add(MCU_COUNT)));
                            matched = true;
                        }
                    }
                    if matched {
                        break;
                    }
                    s2 = s2.wrapping_add(1);
                    s3 = s3.wrapping_add(DIR_STRIDE);
                    let more = (sx(s2) as i64) < (v0 as i64);
                    s0 = s0.wrapping_add(DIR_STRIDE);
                    if !more {
                        v0 = sx(rd(c, this.wrapping_add(MCU_COUNT)));
                        break;
                    }
                }
            }
            a0 = s7;
            let more = (sx(a0) as i64) < (v0 as i64);
            v0 = sx(a0.wrapping_add(0x31));
            if !more {
                break;
            }
        }
    }
    wr(c, gp.wrapping_add(GP_RESULT), 0);
    call(c, SET_STATE, 0x002c_5a90, [this_full, 7, 0, 0])?;
    Ok(Tail::Return)
}

fn build_path(c: &mut Cpu, this_full: u64, index: u32) -> R<Tail> {
    let this = this_full as u32;
    let entry = this
        .wrapping_add(index.wrapping_mul(ENTRY_STRIDE))
        .wrapping_add(MCU_ENTRIES);
    call(
        c,
        SPRINTF,
        0x002c_605c,
        [
            sx(this.wrapping_add(MCU_PATH)),
            PATH_FMT as u64,
            sx(entry.wrapping_add(ENTRY_NAME)),
            PATH_EXT as u64,
        ],
    )?;
    set_state(c, this_full, 8, 0x002c_6068)?;
    Ok(Tail::Return)
}

fn next_slot(c: &mut Cpu, this_full: u64, mut index: u32) -> R<Tail> {
    let this = this_full as u32;
    loop {
        let count = rd(c, this.wrapping_add(MCU_COUNT));
        index = index.wrapping_add(1);
        let more = (sx(index) as i64) < (sx(count) as i64);
        wr(c, this.wrapping_add(MCU_INDEX), index);
        if !more {
            call(
                c,
                MARK_SLOTS_WITHOUT_SPACE,
                0x002c_5c08,
                [this_full, 0, 0, 0],
            )?;
            return Ok(Tail::Ports);
        }
        let v0 = vcall_slot(c, this_full, VT_SAVE_SLOT, 0x002c_5be0)?;
        let new_index = rd(c, this.wrapping_add(MCU_INDEX));
        if v0 != 0 {
            return build_path(c, this_full, new_index);
        }
        index = new_index;
    }
}

fn fill_slot(c: &mut Cpu, this_full: u64) -> R<Tail> {
    let this = this_full as u32;
    let slot0 = rd(c, this.wrapping_add(MCU_SLOT));
    wr(c, this.wrapping_add(MCU_ACTIVE), 0);
    let dir_src = sx(this.wrapping_add(MCU_DIR));
    let e0 = this
        .wrapping_add(slot0.wrapping_mul(ENTRY_STRIDE))
        .wrapping_add(MCU_ENTRIES);
    wr(c, e0.wrapping_add(4), 0);
    let slot1 = rd(c, this.wrapping_add(MCU_SLOT));
    let e1 = this
        .wrapping_add(slot1.wrapping_mul(ENTRY_STRIDE))
        .wrapping_add(MCU_ENTRIES);
    wr(c, e1, 0);
    let slot2 = rd(c, this.wrapping_add(MCU_SLOT));
    let e2 = this
        .wrapping_add(slot2.wrapping_mul(ENTRY_STRIDE))
        .wrapping_add(MCU_ENTRIES);
    wr(c, e2.wrapping_add(8), 0);
    let slot3 = rd(c, this.wrapping_add(MCU_SLOT));
    let e3 = this
        .wrapping_add(slot3.wrapping_mul(ENTRY_STRIDE))
        .wrapping_add(MCU_ENTRIES);
    call(
        c,
        STRCPY,
        0x002c_5e28,
        [sx(e3.wrapping_add(ENTRY_NAME)), dir_src, 0, 0],
    )?;
    let slot4 = rd(c, this.wrapping_add(MCU_SLOT));
    let name_src = sx(this.wrapping_add(MCU_NAME));
    let e4 = this
        .wrapping_add(slot4.wrapping_mul(ENTRY_STRIDE))
        .wrapping_add(MCU_ENTRIES);
    call(
        c,
        STRCPY,
        0x002c_5e40,
        [sx(e4.wrapping_add(ENTRY_TITLE)), name_src, 0, 0],
    )?;
    Ok(Tail::Ports)
}

fn when_idle_do(c: &mut Cpu, this_full: u64, busy_ret: u32, f: u32, ret: u32) -> R<Tail> {
    if card_busy(c, this_full, busy_ret)? {
        return Ok(Tail::Ports);
    }
    call(c, f, ret, [this_full, 0, 0, 0])?;
    Ok(Tail::Return)
}

fn when_idle_ok_do(c: &mut Cpu, this_full: u64, busy_ret: u32, f: u32, ret: u32) -> R<Tail> {
    let this = this_full as u32;
    if card_busy(c, this_full, busy_ret)? {
        return Ok(Tail::Ports);
    }
    let result = rd(c, this.wrapping_add(MCU_RESULT));
    if (sx(result) as i64) < 0 {
        return Ok(Tail::Ports);
    }
    call(c, f, ret, [this_full, 0, 0, 0])?;
    Ok(Tail::Return)
}

fn when_idle_set(c: &mut Cpu, this_full: u64, busy_ret: u32, state: u32, ret: u32) -> R<Tail> {
    if card_busy(c, this_full, busy_ret)? {
        return Ok(Tail::Ports);
    }
    set_state(c, this_full, state, ret)?;
    Ok(Tail::Return)
}

fn run_step(c: &mut Cpu, this_full: u64, gp: u32, state: u32, target: u32) -> R<Tail> {
    let this = this_full as u32;
    match target {
        STEP_WAIT2 => {
            wr(c, gp.wrapping_add(GP_RESULT), 0);
            let v0 = call(
                c,
                MC_SYNC,
                0x002c_5928,
                [1, 0, sx(gp.wrapping_add(GP_RESULT)), 0],
            )?;
            let result = rd(c, gp.wrapping_add(GP_RESULT));
            if v0 == 0 {
                return Ok(Tail::Return);
            }
            if sx(result) != u64::MAX {
                return Ok(Tail::Ports);
            }
            let port = rd(c, this.wrapping_add(MCU_PORT));
            let base = this.wrapping_add(port.wrapping_mul(MCU_PORT_STRIDE));
            wr(c, base.wrapping_add(MCU_PORTS + PORTS_CHANGED), 1);
            Ok(Tail::Ports)
        }
        STEP_TO4 => {
            set_state(c, this_full, 4, 0x002c_5964)?;
            Ok(Tail::Ports)
        }
        STEP_LIST_DIR => when_idle_do(c, this_full, 0x002c_5980, DO_LIST_DIR, 0x002c_5990),
        STEP_GET_DIR_ENTRY => when_idle_do(
            c,
            this_full,
            0x002c_59ac,
            DO_GET_SAVE_DIR_ENTRY,
            0x002c_59bc,
        ),
        STEP_MATCH => match_slots(c, this_full, gp),
        STEP_MARK_SLOTS => {
            call(
                c,
                MARK_SLOTS_WITHOUT_SPACE,
                0x002c_5c08,
                [this_full, 0, 0, 0],
            )?;
            Ok(Tail::Ports)
        }
        STEP_STORE_8 => {
            let v0 = rd(c, gp.wrapping_add(GP_RESULT));
            wr(c, this.wrapping_add(MCU_RESULT), v0);
            set_state(c, this_full, 0xa, 0x002c_5aac)?;
            Ok(Tail::Return)
        }
        STEP_TO_B => {
            set_state(c, this_full, 0xb, 0x002c_5af8)?;
            Ok(Tail::Return)
        }
        STEP_SJIS => {
            let index = rd(c, this.wrapping_add(MCU_INDEX));
            let title = this
                .wrapping_add(index.wrapping_mul(ENTRY_STRIDE))
                .wrapping_add(MCU_ENTRIES + ENTRY_TITLE);
            call(
                c,
                SJIS_TO_ASCII,
                0x002c_5ad8,
                [this_full, sx(title), SJIS_TABLE as u64, 0],
            )?;
            set_state(c, this_full, 9, 0x002c_5ae4)?;
            Ok(Tail::Return)
        }
        STEP_CHECK_HEADER => {
            let check = rd(c, this.wrapping_add(MCU_CHECK));
            let expect = rd(c, this.wrapping_add(MCU_EXPECT));
            if check != expect {
                vcall_slot(c, this_full, VT_INVALID_SLOT, 0x002c_5b28)?;
                set_state(c, this_full, 0x10, 0x002c_5b34)?;
            }
            let index = rd(c, this.wrapping_add(MCU_INDEX));
            let dst = this.wrapping_add(index.wrapping_mul(ENTRY_STRIDE));
            let icon = Addr(this.wrapping_add(MCU_ICON_ID)).read_u64_unaligned(c);
            Addr(dst.wrapping_add(MCU_ENTRIES + ENTRY_ICON)).write_u64_unaligned(c, icon);
            set_state(c, this_full, 0xc, 0x002c_5b60)?;
            Ok(Tail::Return)
        }
        STEP_CHECK_WORD => {
            let is_13 = state == 0xd;
            let xor = state ^ 0xe;
            let index = if is_13 {
                1
            } else if xor != 0 {
                0
            } else {
                2
            };
            let check = rd(c, this.wrapping_add(MCU_CHECK));
            if check == CHECK_WORDS[index] {
                let idx = rd(c, this.wrapping_add(MCU_INDEX));
                next_slot(c, this_full, idx)
            } else {
                let idx = rd(c, this.wrapping_add(MCU_INDEX));
                call(
                    c,
                    MARK_SAVE_INVALID,
                    0x002c_5bb0,
                    [this_full, sx(idx), 0, 0],
                )?;
                call(c, SET_STATE, 0x002c_5bbc, [this_full, 0x10, 0, 0])?;
                Ok(Tail::Return)
            }
        }
        STEP_NEXT_SLOT => {
            let idx = rd(c, this.wrapping_add(MCU_INDEX));
            next_slot(c, this_full, idx)
        }
        STEP_STATE35 => {
            let result = rd(c, gp.wrapping_add(GP_RESULT));
            if result != 1 {
                call(c, CLEAR_DIR_ENTRY, 0x002c_5c28, [this_full, 0, 0, 0])?;
            }
            wr(c, gp.wrapping_add(GP_RESULT), 0);
            Ok(Tail::Ports)
        }
        STEP_FORMAT => {
            let port = rd(c, this.wrapping_add(MCU_PORT));
            let base = this.wrapping_add(port.wrapping_mul(MCU_PORT_STRIDE));
            let formatted = rd(c, base.wrapping_add(MCU_PORTS + PORTS_FORMATTED));
            if formatted != 0 {
                return Ok(Tail::Ports);
            }
            call(c, DO_FORMAT, 0x002c_5c54, [this_full, 0, 0, 0])?;
            Ok(Tail::Return)
        }
        STEP_DELETE_SAVE => when_idle_do(c, this_full, 0x002c_5c70, DO_DELETE_SAVE, 0x002c_5c80),
        STEP_ASYNC => {
            let handle = rd(c, this.wrapping_add(MCU_HANDLE));
            let v0 = call(c, ASYNC_IS_DONE, 0x002c_5c90, [sx(handle), 0, 0, 0])?;
            if v0 != 1 {
                return Ok(Tail::Return);
            }
            let handle = rd(c, this.wrapping_add(MCU_HANDLE));
            let a1 = sx(this.wrapping_add(MCU_ASYNC_A));
            wr(c, this.wrapping_add(MCU_ASYNC_A), 0);
            let a2 = sx(this.wrapping_add(MCU_ASYNC_B));
            wr(c, this.wrapping_add(MCU_ASYNC_B), 0);
            call(c, ASYNC_RESULT, 0x002c_5cb4, [sx(handle), a1, a2, 0])?;
            let cur = rd(c, this.wrapping_add(MCU_STATE));
            set_state(c, this_full, cur.wrapping_add(1), 0x002c_5d50)?;
            Ok(Tail::Return)
        }
        STEP_STORE_NEXT => {
            let v0 = rd(c, gp.wrapping_add(GP_RESULT));
            let cur = rd(c, this.wrapping_add(MCU_STATE));
            wr(c, this.wrapping_add(MCU_RESULT), v0);
            set_state(c, this_full, cur.wrapping_add(1), 0x002c_5d50)?;
            Ok(Tail::Return)
        }
        STEP_SET_24 => when_idle_set(c, this_full, 0x002c_5ce4, 0x24, 0x002c_5cf8),
        STEP_SET_1C => when_idle_set(c, this_full, 0x002c_5d14, 0x1c, 0x002c_5d28),
        STEP_SET_3A => {
            set_state(c, this_full, 0x3a, 0x002c_5d3c)?;
            Ok(Tail::Return)
        }
        STEP_NEXT_STATE => {
            set_state(c, this_full, state.wrapping_add(1), 0x002c_5d50)?;
            Ok(Tail::Return)
        }
        STEP_SET_16 => when_idle_set(c, this_full, 0x002c_5d6c, 0x16, 0x002c_5d80),
        STEP_SET_34 => {
            set_state(c, this_full, 0x34, 0x002c_5d94)?;
            Ok(Tail::Return)
        }
        STEP_SIZE_CHECK => {
            let result = rd(c, gp.wrapping_add(GP_RESULT));
            let size = rd(c, this.wrapping_add(MCU_SIZE));
            if result == size {
                set_state(c, this_full, 0x35, 0x002c_5dd0)?;
            } else {
                wr(c, gp.wrapping_add(GP_RESULT), 0xffff_d8ef);
                set_state(c, this_full, 1, 0x002c_5dbc)?;
            }
            Ok(Tail::Return)
        }
        STEP_FILL_SLOT => fill_slot(c, this_full),
        STEP_LIST_DIR_ALL => when_idle_do(c, this_full, 0x002c_5e5c, DO_LIST_DIR_ALL, 0x002c_5e6c),
        STEP_STORE_LIST => {
            let v0 = rd(c, gp.wrapping_add(GP_RESULT));
            wr(c, this.wrapping_add(MCU_LIST_RESULT), v0);
            Ok(Tail::Ports)
        }
        STEP_OPEN => when_idle_do(c, this_full, 0x002c_5e94, DO_OPEN, 0x002c_5ea4),
        STEP_CLOSE => when_idle_ok_do(c, this_full, 0x002c_5ec0, DO_CLOSE, 0x002c_5edc),
        STEP_SEEK => when_idle_ok_do(c, this_full, 0x002c_5ef8, DO_SEEK, 0x002c_5f14),
        STEP_FLUSH => when_idle_ok_do(c, this_full, 0x002c_5f30, DO_FLUSH, 0x002c_5f4c),
        STEP_READ => when_idle_ok_do(c, this_full, 0x002c_5f68, DO_READ, 0x002c_5f84),
        STEP_WRITE => when_idle_ok_do(c, this_full, 0x002c_5fa0, DO_WRITE, 0x002c_5fbc),
        STEP_MKDIR => when_idle_do(c, this_full, 0x002c_5fd8, DO_MKDIR, 0x002c_5fe8),
        STEP_DELETE => when_idle_do(c, this_full, 0x002c_6004, DO_DELETE, 0x002c_6014),
        STEP_STORE_64 => {
            let v0 = rd(c, gp.wrapping_add(GP_RESULT));
            wr(c, this.wrapping_add(MCU_STATE), 0);
            wr(c, this.wrapping_add(MCU_RESULT), v0);
            Ok(Tail::Ports)
        }
        STEP_STORE_74 => {
            wr(c, this.wrapping_add(MCU_STATE), 0);
            wr(c, this.wrapping_add(MCU_RESULT), 0xffff_ffff);
            Ok(Tail::Ports)
        }
        STEP_STATE0 => {
            wr(c, this.wrapping_add(MCU_STATE), 0);
            Ok(Tail::Ports)
        }
        STEP_RETURN => Ok(Tail::Return),
        _ => Ok(Tail::Ports),
    }
}

fn body(c: &mut Cpu, this_full: u64, frame: u32) -> R<Tail> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let port = rd(c, this.wrapping_add(MCU_PORT));
    let port_base = this.wrapping_add(port.wrapping_mul(MCU_PORT_STRIDE));
    let formatted = rd(c, port_base.wrapping_add(MCU_PORTS + PORTS_FORMATTED));
    if formatted == 0 {
        wr(c, this.wrapping_add(MCU_DIR_COUNT), 0);
        wr(c, this.wrapping_add(MCU_LIST_RESULT), 0);
        call(
            c,
            MEM_FILL,
            0x002c_563c,
            [sx(this.wrapping_add(MCU_ENTRIES)), 0, 0x2d0, 0],
        )?;
    }
    let busy = c.lw(this.wrapping_add(MCU_BUSY)) != 0;
    wr(c, this.wrapping_add(MCU_ACTIVE), 1);
    if busy && collect_request(c, this_full, frame)? {
        return Ok(Tail::Return);
    }
    let state = rd(c, this.wrapping_add(MCU_STATE));
    if sx(state.wrapping_sub(2)) < 0x4d && sync_polls(state) {
        if let Some(tail) = poll_request(c, this_full, gp)? {
            return Ok(tail);
        }
    }
    if rd(c, this.wrapping_add(MCU_REQ_1E)) != 0 {
        wr(c, this.wrapping_add(MCU_REQ_1E), 0);
        set_state(c, this_full, 0x1e, 0x002c_58c4)?;
        return Ok(Tail::Return);
    }
    if rd(c, this.wrapping_add(MCU_REQ_18)) != 0 {
        wr(c, this.wrapping_add(MCU_REQ_18), 0);
        set_state(c, this_full, 0x18, 0x002c_58e4)?;
        return Ok(Tail::Return);
    }
    let state = rd(c, this.wrapping_add(MCU_STATE));
    if !(sx(state) < 0x4f) {
        return Ok(Tail::Ports);
    }
    run_step(c, this_full, gp, state, step_target(state))
}

fn tail_checks(c: &mut Cpu, this_full: u64, tail: Tail) -> R<()> {
    if tail == Tail::Ports {
        let this = this_full as u32;
        let mut port_arg = sx(rd(c, this.wrapping_add(MCU_PORT)));
        let v0 = call(c, GET_PORT_ERROR, 0x002c_6080, [this_full, port_arg, 0, 0])?;
        let mut hit = v0 == sx(0xffff_fff6);
        if !hit {
            port_arg = sx(rd(c, this.wrapping_add(MCU_PORT)));
            let v0 = call(c, GET_PORT_ERROR, 0x002c_6098, [this_full, port_arg, 0, 0])?;
            hit = v0 == sx(0xffff_ffff);
        }
        if hit {
            call(c, CLEAR_PORT_INFO, 0x002c_60ac, [this_full, 0, 0, 0])?;
        }
        port_arg = sx(rd(c, this.wrapping_add(MCU_PORT)));
        let v0 = call(c, GET_PORT_ERROR, 0x002c_60b8, [this_full, port_arg, 0, 0])?;
        let mut hit = v0 == sx(0xffff_fff6);
        if !hit {
            port_arg = sx(rd(c, this.wrapping_add(MCU_PORT)));
            let v0 = call(c, GET_PORT_ERROR, 0x002c_60d0, [this_full, port_arg, 0, 0])?;
            hit = v0 == sx(0xffff_fffe);
        }
        if hit {
            call(c, CLEAR_DIR_CACHE, 0x002c_60e4, [this_full, 0, 0, 0])?;
        }
        let state = rd(c, this.wrapping_add(MCU_STATE));
        if state != 0 {
            call(c, SET_STATE, 0x002c_60f8, [this_full, 0, 0, 0])?;
        }
    }
    Ok(())
}

/// `void cPS2MemCard_Update(cPS2MemCard* self)` (0x002c55d8): collect a finished request,
/// poll a waiting state's request, honour the two request flags, step the current state, then
/// run the port-error checks.
pub fn cps2_mem_card_update(c: &mut Cpu, this_full: u64) -> R<()> {
    with_frame(c, FRAME_BYTES, |c, frame| {
        let tail = body(c, this_full, frame)?;
        tail_checks(c, this_full, tail)
    })
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_cps2_mem_card_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_mem_card_update(c, arg64(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x002c_55d8, a_cps2_mem_card_update, "cPS2MemCard_Update")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{put_words, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_3`).
    const GATE: u32 = DATA + 0x3b50;
    const MAGIC: u32 = 0x5e26_0003;

    /// Private fixture range: `0x0174_0000 .. 0x0178_0000` (within RAM, below the stack).
    const BASE: u32 = 0x0174_0000;
    const SELF: u32 = BASE + 0x1000;
    const VT: u32 = BASE + 0x4000;
    const CTRL: u32 = BASE + 0x5000;

    const VT_BUSY: u32 = 0x0000_5000;
    const VT_INVALID: u32 = 0x0000_5100;
    const VT_HAS_SAVE: u32 = 0x0000_5200;

    const C_SYNC: u32 = CTRL;
    const C_PORT: u32 = CTRL + 4;
    const C_ISMERR: u32 = CTRL + 8;
    const C_ISDONE: u32 = CTRL + 12;
    const C_BUSY: u32 = CTRL + 16;
    const C_HASSAVE: u32 = CTRL + 20;
    const S_SYNC_MODE: u32 = CTRL + 0x80;
    const S_SYNC_RES: u32 = CTRL + 0x100;
    const S_PORT: u32 = CTRL + 0x140;
    const S_ISMERR: u32 = CTRL + 0x1c0;
    const S_ISDONE: u32 = CTRL + 0x1f0;
    const S_BUSY: u32 = CTRL + 0x220;
    const S_HASSAVE: u32 = CTRL + 0x260;
    const SCRIPT_LEN: u32 = 16;

    const NEG_1: u32 = 0xffff_ffff;
    const NEG_2: u32 = 0xffff_fffe;
    const NEG_4: u32 = 0xffff_fffc;
    const NEG_5: u32 = 0xffff_fffb;
    const NEG_10: u32 = 0xffff_fff6;
    const NEG_11: u32 = 0xffff_fff5;
    const NEG_19: u32 = 0xffff_ffed;
    const NEG_20: u32 = 0xffff_ffec;
    const NEG_40: u32 = 0xffff_ffd8;
    const NEG_49: u32 = 0xffff_ffcf;
    const NEG_50: u32 = 0xffff_ffce;
    const NEG_59: u32 = 0xffff_ffc5;
    const NEG_70: u32 = 0xffff_ffba;
    const NEG_79: u32 = 0xffff_ffb1;
    const NEG_80: u32 = 0xffff_ffb0;
    const NEG_39: u32 = 0xffff_ffd9;

    const SYNC_TABLE: [u32; 77] = [
        0x002c5794, 0x002c58ac, 0x002c58ac, 0x002c58ac, 0x002c5794, 0x002c58ac, 0x002c5794,
        0x002c5794, 0x002c5794, 0x002c5794, 0x002c5794, 0x002c5794, 0x002c5794, 0x002c5794,
        0x002c58ac, 0x002c58ac, 0x002c5794, 0x002c58ac, 0x002c58ac, 0x002c58ac, 0x002c5794,
        0x002c5794, 0x002c5794, 0x002c58ac, 0x002c58ac, 0x002c58ac, 0x002c5794, 0x002c5794,
        0x002c5794, 0x002c58ac, 0x002c58ac, 0x002c58ac, 0x002c58ac, 0x002c5794, 0x002c5794,
        0x002c5794, 0x002c5794, 0x002c5794, 0x002c58ac, 0x002c5794, 0x002c5794, 0x002c5794,
        0x002c58ac, 0x002c5794, 0x002c5794, 0x002c5794, 0x002c58ac, 0x002c5794, 0x002c5794,
        0x002c5794, 0x002c58ac, 0x002c58ac, 0x002c5794, 0x002c5794, 0x002c5794, 0x002c5794,
        0x002c5794, 0x002c5794, 0x002c58ac, 0x002c5794, 0x002c58ac, 0x002c58ac, 0x002c5794,
        0x002c58ac, 0x002c5794, 0x002c58ac, 0x002c5794, 0x002c58ac, 0x002c5794, 0x002c58ac,
        0x002c5794, 0x002c58ac, 0x002c5794, 0x002c58ac, 0x002c5794, 0x002c58ac, 0x002c5794,
    ];
    const STATE_TABLE: [u32; 79] = [
        0x002c6074, 0x002c6074, 0x002c5914, 0x002c5958, 0x002c6074, 0x002c596c, 0x002c59c4,
        0x002c5c00, 0x002c5a98, 0x002c5aec, 0x002c5ab4, 0x002c5b00, 0x002c5b68, 0x002c5b68,
        0x002c5b68, 0x002c5be8, 0x002c5be8, 0x002c5c30, 0x002c6074, 0x002c5c5c, 0x002c5cd0,
        0x002c5d58, 0x002c5cbc, 0x002c5d88, 0x002c6074, 0x002c5dd8, 0x002c6074, 0x002c5d00,
        0x002c5cbc, 0x002c5d9c, 0x002c6074, 0x002c6074, 0x002c6074, 0x002c6074, 0x002c5998,
        0x002c5c10, 0x002c5d44, 0x002c5cbc, 0x002c5d44, 0x002c5d44, 0x002c5c88, 0x002c5cbc,
        0x002c5d44, 0x002c6074, 0x002c5c88, 0x002c5cbc, 0x002c5d44, 0x002c6074, 0x002c5c88,
        0x002c5cbc, 0x002c5d44, 0x002c6074, 0x002c60f8, 0x002c60f8, 0x002c5d44, 0x002c5d30,
        0x002c5d30, 0x002c5d44, 0x002c5d44, 0x002c6074, 0x002c5e48, 0x002c5e74, 0x002c6074,
        0x002c5e80, 0x002c601c, 0x002c5ee4, 0x002c6070, 0x002c5f54, 0x002c6070, 0x002c5f8c,
        0x002c6070, 0x002c5f1c, 0x002c6070, 0x002c5eac, 0x002c6024, 0x002c5fc4, 0x002c6074,
        0x002c5ff0, 0x002c6074,
    ];
    const CHECK_TABLE: [u32; 3] = [0x0001_1db8, 0, 0];

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(s.len() as u32), 0);
    }

    fn set_script(c: &mut Cpu, base: u32, vals: &[u32]) {
        for (i, v) in vals.iter().enumerate() {
            put32(c, base.wrapping_add(4 * i as u32), *v);
        }
    }

    fn next_index(c: &mut Cpu, counter: u32) -> u32 {
        let i = c.bus.read32(counter);
        c.bus.write32(counter, i.wrapping_add(1));
        i
    }

    fn script_at(c: &mut Cpu, base: u32, i: u32) -> u32 {
        if i < SCRIPT_LEN {
            c.bus.read32(base.wrapping_add(4 * i))
        } else {
            0
        }
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! void_fake {
        ($name:ident, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    void_fake!(fake_sjis, ssx3_ee::s08::f_002c2268__generated);
    void_fake!(fake_list_dir, ssx3_ee::s08::f_002c4210__generated);
    void_fake!(fake_get_dir_entry, ssx3_ee::s08::f_002c42b0__generated);
    void_fake!(fake_format, ssx3_ee::s08::f_002c4388__generated);
    void_fake!(fake_delete_save, ssx3_ee::s08::f_002c4410__generated);
    void_fake!(fake_clear_dir_entry, ssx3_ee::s08::f_002c52d8__generated);
    void_fake!(fake_mark_invalid, ssx3_ee::s08::f_002c5570__generated);
    void_fake!(fake_mark_slots, ssx3_ee::s08::f_002c6280__generated);
    void_fake!(fake_list_dir_all, ssx3_ee::s08::f_002c6848__generated);
    void_fake!(fake_open, ssx3_ee::s08::f_002c69a0__generated);
    void_fake!(fake_close, ssx3_ee::s08::f_002c6a28__generated);
    void_fake!(fake_seek, ssx3_ee::s08::f_002c6a88__generated);
    void_fake!(fake_flush, ssx3_ee::s08::f_002c6b00__generated);
    void_fake!(fake_read, ssx3_ee::s08::f_002c6b78__generated);
    void_fake!(fake_write, ssx3_ee::s08::f_002c6bf8__generated);
    void_fake!(fake_mkdir, ssx3_ee::s08::f_002c6c88__generated);
    void_fake!(fake_delete, ssx3_ee::s08::f_002c6d18__generated);
    void_fake!(fake_clear_port_info, ssx3_ee::s08::f_002c5250__generated);
    void_fake!(fake_clear_dir_cache, ssx3_ee::s08::f_002c5278__generated);
    void_fake!(fake_async_result, ssx3_ee::s14::f_003df9d8__generated);

    fn fake_set_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_state),
                ssx3_ee::s08::f_002c48c0__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let state = c.g[A1][0] as u32;
        c.bus.write32(this.wrapping_add(MCU_STATE), state);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_mc_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_mc_error),
                ssx3_ee::s08::f_002c63e8__generated,
            );
        }
        let i = next_index(c, C_ISMERR);
        let v = script_at(c, S_ISMERR, i);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_port_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_port_error),
                ssx3_ee::s08::f_002c51d0__generated,
            );
        }
        let i = next_index(c, C_PORT);
        let v = script_at(c, S_PORT, i);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mc_sync(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mc_sync),
                ssx3_ee::s15::f_0040a360__generated,
            );
        }
        let i = next_index(c, C_SYNC);
        let mode = script_at(c, S_SYNC_MODE, i);
        let res = script_at(c, S_SYNC_RES, i);
        if mode == 0 {
            let a2 = c.g[A2][0] as u32;
            if a2 != 0 {
                c.bus.write32(a2, res);
            }
            c.g[V0][0] = sx(1);
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_fill(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_fill),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let len = c.g[A2][0] as u32;
        for i in 0..len.min(0x2000) {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let p = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x100 && c.bus.read8(p.wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = sx(n);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strcpy),
                ssx3_ee::s15::f_004166f4__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let mut i = 0u32;
        while i < 0x100 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            i += 1;
            if b == 0 {
                break;
            }
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        if dst != 0 {
            c.bus.write8(dst, 0);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_async_is_done(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_async_is_done),
                ssx3_ee::s14::f_003df980__generated,
            );
        }
        let i = next_index(c, C_ISDONE);
        let v = script_at(c, S_ISDONE, i);
        c.g[V0][0] = v as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn miss_handler(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        let v = match target {
            VT_BUSY => {
                let i = next_index(c, C_BUSY);
                script_at(c, S_BUSY, i)
            }
            VT_HAS_SAVE => {
                let i = next_index(c, C_HASSAVE);
                script_at(c, S_HASSAVE, i)
            }
            _ => 0,
        };
        c.g[V0][0] = v as u64;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2268),
                fake_sjis,
                prev_cell(fake_sjis),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4210),
                fake_list_dir,
                prev_cell(fake_list_dir),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C42B0),
                fake_get_dir_entry,
                prev_cell(fake_get_dir_entry),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4388),
                fake_format,
                prev_cell(fake_format),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4410),
                fake_delete_save,
                prev_cell(fake_delete_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C48C0),
                fake_set_state,
                prev_cell(fake_set_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C51D0),
                fake_get_port_error,
                prev_cell(fake_get_port_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5250),
                fake_clear_port_info,
                prev_cell(fake_clear_port_info),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5278),
                fake_clear_dir_cache,
                prev_cell(fake_clear_dir_cache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C52D8),
                fake_clear_dir_entry,
                prev_cell(fake_clear_dir_entry),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5570),
                fake_mark_invalid,
                prev_cell(fake_mark_invalid),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6280),
                fake_mark_slots,
                prev_cell(fake_mark_slots),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C63E8),
                fake_is_mc_error,
                prev_cell(fake_is_mc_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6848),
                fake_list_dir_all,
                prev_cell(fake_list_dir_all),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C69A0),
                fake_open,
                prev_cell(fake_open),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6A28),
                fake_close,
                prev_cell(fake_close),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6A88),
                fake_seek,
                prev_cell(fake_seek),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6B00),
                fake_flush,
                prev_cell(fake_flush),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6B78),
                fake_read,
                prev_cell(fake_read),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6BF8),
                fake_write,
                prev_cell(fake_write),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6C88),
                fake_mkdir,
                prev_cell(fake_mkdir),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6D18),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF980),
                fake_async_is_done,
                prev_cell(fake_async_is_done),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF9D8),
                fake_async_result,
                prev_cell(fake_async_result),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_mem_fill,
                prev_cell(fake_mem_fill),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040A360),
                fake_mc_sync,
                prev_cell(fake_mc_sync),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002c_55d8, 0);
        arm(c);
        c.pc = 0x002c_55d8;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.hooks.miss = miss_handler;
        put_words(c, 0x0048_6210, &SYNC_TABLE);
        put_words(c, 0x0048_6350, &STATE_TABLE);
        put_words(c, 0x0048_7450, &CHECK_TABLE);
        for i in 0..(0x800 / 4) {
            c.bus.write32(SELF.wrapping_add(4 * i), 0);
        }
        for i in 0..(0x300 / 4) {
            c.bus.write32(VT.wrapping_add(4 * i), 0);
        }
        for i in 0..(0x400 / 4) {
            c.bus.write32(CTRL.wrapping_add(4 * i), 0);
        }
        r
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed);
        put32(c, SELF, VT);
        let d_busy = [0i16, 4, -4, 8, -8][((seed / 7) % 5) as usize];
        let d_inv = [0i16, -8, 12][((seed / 3) % 3) as usize];
        let d_save = [0i16, 16, -12][((seed / 5) % 3) as usize];
        put16(c, VT + 0x248, d_busy as u16);
        put32(c, VT + 0x248 + 4, VT_BUSY);
        put16(c, VT + 0x140, d_inv as u16);
        put32(c, VT + 0x140 + 4, VT_INVALID);
        put16(c, VT + 0x218, d_save as u16);
        put32(c, VT + 0x218 + 4, VT_HAS_SAVE);
        let port = (seed % 2) as u32;
        put32(c, SELF + MCU_PORT, port);
        let port_base = SELF + MCU_PORTS + port * MCU_PORT_STRIDE;
        put32(c, port_base + PORTS_FORMATTED, 1);
        put32(c, SELF + MCU_PORT2, ((seed / 5) % 2) as u32);
        put32(c, GAME_GP + GP_TYPE, 2);
        put32(c, GAME_GP + GP_FREE, 0x1234_5678);
        put32(c, GAME_GP + GP_RESULT, 0);
        put32(c, GAME_GP + GP_FORMAT, 1);
        let hi = high_bits(&mut r, seed);
        c.g[A0][0] = hi | SELF as u64;
        let case = seed % 256;
        if case <= 78 {
            let state = case;
            put32(c, SELF + MCU_STATE, state);
            match state {
                8 => set_script(c, S_SYNC_RES, &[0x1234]),
                10 => put32(c, SELF + MCU_INDEX, 1),
                11 => {
                    put32(c, SELF + MCU_INDEX, 1);
                    put32(c, SELF + MCU_CHECK, 0x1234);
                    put32(c, SELF + MCU_EXPECT, 0x1234);
                    put32(c, SELF + MCU_ICON_ID, 0x5566_7788);
                    put32(c, SELF + MCU_ICON_ID + 4, 0x1122_3344);
                }
                12 => {
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 0);
                    put32(c, SELF + MCU_CHECK, CHECK_TABLE[0]);
                }
                13 => {
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 0);
                    put32(c, SELF + MCU_CHECK, CHECK_TABLE[1]);
                }
                14 => {
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 0);
                    put32(c, SELF + MCU_CHECK, CHECK_TABLE[2]);
                }
                15 | 16 => {
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 0);
                }
                25 => {
                    put32(c, SELF + MCU_SLOT, (seed % 2) as u32);
                    put_str(c, SELF + MCU_DIR, b"dirfile");
                    put_str(c, SELF + MCU_NAME, b"titleX");
                }
                29 => put32(c, SELF + MCU_SIZE, 0),
                61 => {
                    set_script(c, S_SYNC_RES, &[0xabcd]);
                }
                64 => {
                    set_script(c, S_SYNC_RES, &[0x55]);
                }
                _ => {}
            }
        } else {
            match case {
                79..=86 => {
                    let states = [
                        0x4f,
                        0x50,
                        0x7f,
                        0xffff_ffff,
                        0x8000_0000,
                        0x100,
                        0x4f,
                        0xffff_fffe,
                    ];
                    put32(c, SELF + MCU_STATE, states[(case - 79) as usize]);
                    if case == 80 {
                        set_script(c, S_PORT, &[NEG_10]);
                    }
                    if case == 81 {
                        set_script(c, S_PORT, &[0, NEG_1]);
                    }
                }
                87 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_MODE, &[1]);
                }
                88 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_1]);
                }
                89 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_2]);
                }
                90 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    put32(c, GAME_GP + GP_TYPE, 3);
                }
                91 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    put32(c, GAME_GP + GP_FORMAT, 0);
                }
                92 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_19]);
                }
                93 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_49]);
                }
                94 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_59]);
                }
                95 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_79]);
                    set_script(c, S_ISMERR, &[1]);
                }
                96 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_20]);
                }
                97 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[0x42]);
                    set_script(c, S_ISMERR, &[1]);
                }
                98 => {
                    put32(c, SELF + MCU_STATE, 2);
                    set_script(c, S_SYNC_MODE, &[1]);
                }
                99 => {
                    put32(c, SELF + MCU_STATE, 2);
                    set_script(c, S_SYNC_RES, &[NEG_1]);
                }
                100 => {
                    put32(c, SELF + MCU_STATE, 2);
                    set_script(c, S_SYNC_MODE, &[0, 1]);
                }
                101 => {
                    put32(c, SELF + MCU_STATE, 2);
                    set_script(c, S_SYNC_RES, &[0, NEG_1]);
                }
                102 => put32(c, SELF + MCU_STATE, 2),
                103 => {
                    put32(c, SELF + MCU_STATE, 9);
                    set_script(c, S_SYNC_RES, &[NEG_5]);
                }
                104 => {
                    put32(c, SELF + MCU_STATE, 9);
                    set_script(c, S_SYNC_RES, &[NEG_5]);
                    set_script(c, S_ISMERR, &[1]);
                }
                105 => {
                    put32(c, SELF + MCU_STATE, 9);
                    set_script(c, S_SYNC_RES, &[NEG_1]);
                }
                106 => {
                    put32(c, SELF + MCU_STATE, 0x24);
                    set_script(c, S_SYNC_RES, &[NEG_4]);
                }
                107 => {
                    put32(c, SELF + MCU_STATE, 0x24);
                    set_script(c, S_SYNC_RES, &[NEG_5]);
                }
                108 => {
                    put32(c, SELF + MCU_STATE, 0x37);
                    set_script(c, S_SYNC_RES, &[NEG_4]);
                }
                109 => {
                    put32(c, SELF + MCU_STATE, 0x37);
                    set_script(c, S_SYNC_RES, &[NEG_5]);
                }
                110 => {
                    put32(c, SELF + MCU_STATE, 0x23);
                    set_script(c, S_SYNC_RES, &[NEG_5]);
                }
                111 => {
                    put32(c, SELF + MCU_STATE, 0x16);
                    set_script(c, S_SYNC_RES, &[NEG_5]);
                }
                112 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_REQ_1E, 1);
                }
                113 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_REQ_18, 1);
                }
                114 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_REQ_1E, 1);
                    put32(c, SELF + MCU_REQ_18, 1);
                }
                115 => {
                    put32(c, SELF + MCU_STATE, 6);
                    put32(c, SELF + MCU_COUNT, 1);
                    put_str(c, SELF + MCU_DIRBUF, b"SAVE1");
                }
                116 => {
                    put32(c, SELF + MCU_STATE, 6);
                    put32(c, SELF + MCU_COUNT, 2);
                    put_str(c, SELF + MCU_DIRBUF, b"SAVE1");
                    put_str(c, SELF + MCU_DIRBUF + 0x40, b"SAVE2");
                }
                117 => {
                    put32(c, SELF + MCU_STATE, 6);
                    put32(c, SELF + MCU_COUNT, 1);
                    put_str(c, SELF + MCU_DIRBUF, b"");
                }
                118 => {
                    put32(c, SELF + MCU_STATE, 6);
                    put32(c, SELF + MCU_COUNT, 1);
                    put_str(c, SELF + MCU_DIRBUF, b"ABCD");
                }
                119 => {
                    put32(c, SELF + MCU_STATE, 6);
                    put32(c, SELF + MCU_COUNT, 3);
                    put_str(c, SELF + MCU_DIRBUF, b"A");
                    put_str(c, SELF + MCU_DIRBUF + 0x40, b"B2");
                    put_str(c, SELF + MCU_DIRBUF + 0x80, b"C3");
                }
                120 => {
                    put32(c, SELF + MCU_STATE, 6);
                    put32(c, SELF + MCU_COUNT, 2);
                    put_str(c, SELF + MCU_DIRBUF, b"SAVE2");
                    put_str(c, SELF + MCU_DIRBUF + 0x40, b"SAVE1");
                }
                121 => {
                    put32(c, SELF + MCU_STATE, 11);
                    put32(c, SELF + MCU_INDEX, 1);
                    put32(c, SELF + MCU_CHECK, 0x55);
                    put32(c, SELF + MCU_EXPECT, 0xaa);
                    put32(c, SELF + MCU_ICON_ID, 0x89ab_cdef);
                    put32(c, SELF + MCU_ICON_ID + 4, 0x0123_4567);
                }
                122 => {
                    put32(c, SELF + MCU_STATE, 12);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 1);
                    put32(c, SELF + MCU_CHECK, 0);
                }
                123 => {
                    put32(c, SELF + MCU_STATE, 13);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 1);
                    put32(c, SELF + MCU_CHECK, 5);
                }
                124 => {
                    put32(c, SELF + MCU_STATE, 14);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 1);
                    put32(c, SELF + MCU_CHECK, 5);
                }
                125 => {
                    put32(c, SELF + MCU_STATE, 15);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 3);
                    set_script(c, S_HASSAVE, &[0, 1]);
                }
                126 => {
                    put32(c, SELF + MCU_STATE, 16);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 0);
                }
                127 => {
                    put32(c, SELF + MCU_STATE, 15);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 2);
                    set_script(c, S_HASSAVE, &[0, 0]);
                }
                128 => {
                    put32(c, SELF + MCU_STATE, 12);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 2);
                    put32(c, SELF + MCU_CHECK, CHECK_TABLE[0]);
                    set_script(c, S_HASSAVE, &[1]);
                }
                129 => {
                    put32(c, SELF + MCU_STATE, 17);
                    let pb = SELF + MCU_PORTS + port * MCU_PORT_STRIDE;
                    put32(c, pb + PORTS_FORMATTED, 0);
                }
                130 => busy_state(c, 5),
                131 => busy_state(c, 34),
                132 => busy_state(c, 19),
                133 => busy_state(c, 20),
                134 => busy_state(c, 21),
                135 => busy_state(c, 27),
                136 => busy_state(c, 60),
                137 => busy_state(c, 63),
                138 => busy_state(c, 75),
                139 => busy_state(c, 77),
                140 => busy_state(c, 65),
                141 => negative_result(c, 65),
                142 => negative_result(c, 67),
                143 => negative_result(c, 69),
                144 => negative_result(c, 71),
                145 => negative_result(c, 73),
                146 => {
                    put32(c, SELF + MCU_STATE, 40);
                    set_script(c, S_ISDONE, &[1]);
                }
                147 => {
                    put32(c, SELF + MCU_STATE, 44);
                    set_script(c, S_ISDONE, &[1]);
                }
                148 => {
                    put32(c, SELF + MCU_STATE, 48);
                    set_script(c, S_ISDONE, &[1]);
                }
                149 => {
                    put32(c, SELF + MCU_STATE, 40);
                    set_script(c, S_ISDONE, &[0]);
                }
                150 => {
                    put32(c, SELF + MCU_STATE, 29);
                    put32(c, SELF + MCU_SIZE, 1);
                }
                151 => {
                    put32(c, SELF + MCU_STATE, 29);
                    put32(c, SELF + MCU_SIZE, 0x1234);
                    set_script(c, S_SYNC_RES, &[0x1234]);
                }
                152 => {
                    put32(c, SELF + MCU_STATE, 35);
                    set_script(c, S_SYNC_RES, &[1]);
                }
                153 => {
                    put32(c, SELF + MCU_STATE, 25);
                    put32(c, SELF + MCU_SLOT, 1);
                    put_str(c, SELF + MCU_DIR, b"other");
                    put_str(c, SELF + MCU_NAME, b"second");
                }
                154 => {
                    put32(c, SELF + MCU_STATE, 10);
                    put32(c, SELF + MCU_INDEX, 2);
                }
                155 => {
                    put32(c, SELF + MCU_STATE, 52);
                    set_script(c, S_PORT, &[NEG_10]);
                }
                156 => {
                    put32(c, SELF + MCU_STATE, 61);
                    set_script(c, S_SYNC_RES, &[0xabcd]);
                }
                157 => {
                    put32(c, SELF + MCU_STATE, 64);
                    set_script(c, S_SYNC_RES, &[0x55]);
                }
                158 => {
                    put32(c, SELF + MCU_STATE, 8);
                    set_script(c, S_SYNC_RES, &[0x777]);
                }
                159 => {
                    put32(c, SELF + MCU_STATE, 74);
                    set_script(c, S_SYNC_RES, &[0x99]);
                }
                160 => {
                    put32(c, SELF + MCU_STATE, 0);
                    set_script(c, S_PORT, &[NEG_10]);
                }
                161 => {
                    put32(c, SELF + MCU_STATE, 0);
                    set_script(c, S_PORT, &[0, NEG_1]);
                }
                162 => {
                    put32(c, SELF + MCU_STATE, 0);
                    set_script(c, S_PORT, &[0, 0, NEG_10]);
                }
                163 => {
                    put32(c, SELF + MCU_STATE, 0);
                    set_script(c, S_PORT, &[0, 0, 0, NEG_2]);
                }
                164 => put32(c, SELF + MCU_STATE, 0),
                165 => {
                    put32(c, SELF + MCU_STATE, 0);
                    set_script(c, S_PORT, &[NEG_10, NEG_10]);
                }
                166 => {
                    put32(c, SELF + MCU_STATE, 24);
                    set_script(c, S_PORT, &[0, 0, NEG_10]);
                }
                167 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_1]);
                    put32(c, SELF + MCU_PORT2, 0);
                }
                168 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[0x777]);
                    put32(c, GAME_GP + GP_FREE, 0xabc);
                    put32(c, GAME_GP + GP_FORMAT, 3);
                }
                169 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_40]);
                }
                170 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_50]);
                }
                171 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_70]);
                }
                172 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_11]);
                }
                173 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_39]);
                }
                174 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_80]);
                }
                175 => {
                    put32(c, SELF + MCU_STATE, 0);
                    put32(c, SELF + MCU_BUSY, 1);
                    set_script(c, S_SYNC_RES, &[NEG_10]);
                }
                176 => {
                    put32(c, SELF + MCU_STATE, 9);
                    set_script(c, S_SYNC_RES, &[5]);
                }
                177 => {
                    put32(c, SELF + MCU_STATE, 11);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_CHECK, 0x10);
                    put32(c, SELF + MCU_EXPECT, 0x10);
                    put32(c, SELF + MCU_ICON_ID, 0xaabb_ccdd);
                    put32(c, SELF + MCU_ICON_ID + 4, 0xeeff_0011);
                }
                178 => {
                    put32(c, SELF + MCU_STATE, 15);
                    put32(c, SELF + MCU_INDEX, 0);
                    put32(c, SELF + MCU_COUNT, 2);
                    set_script(c, S_HASSAVE, &[1]);
                }
                179 => {
                    put32(c, SELF + MCU_STATE, 16);
                    put32(c, SELF + MCU_INDEX, 2);
                    put32(c, SELF + MCU_COUNT, 5);
                    set_script(c, S_HASSAVE, &[0, 0]);
                }
                180 => {
                    put32(c, SELF + MCU_STATE, 25);
                    put32(c, SELF + MCU_SLOT, 0);
                    put_str(c, SELF + MCU_DIR, b"");
                    put_str(c, SELF + MCU_NAME, b"");
                }
                181 => {
                    put32(c, SELF + MCU_STATE, 10);
                    put32(c, SELF + MCU_INDEX, 0);
                }
                182 => {
                    put32(c, SELF + MCU_STATE, 17);
                    let pb = SELF + MCU_PORTS + port * MCU_PORT_STRIDE;
                    put32(c, pb + PORTS_FORMATTED, 0);
                    set_script(c, S_PORT, &[0, NEG_1]);
                }
                _ => {}
            }
        }
    }

    fn busy_state(c: &mut Cpu, state: u32) {
        put32(c, SELF + MCU_STATE, state);
        set_script(c, S_BUSY, &[1]);
    }

    fn negative_result(c: &mut Cpu, state: u32) {
        put32(c, SELF + MCU_STATE, state);
        put32(c, SELF + MCU_RESULT, NEG_1);
    }

    // --- cPS2MemCard_Update (0x002c55d8). ------------------------------------------------------

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s08::f_002c55d8__generated(c);
    }

    fn new_update(c: &mut Cpu) {
        a_cps2_mem_card_update(c);
    }

    /// Branches: every state 0..78 of the real state table and out-of-range states; the initial
    /// unformatted-card fill; busy-request collection (still running, done with -1/-2 changing the
    /// port, -10 error-range mapping for all four ranges and non-range results, `IsMcError` true
    /// and false, non-PS2 type and unformatted card, port-info recording with re-read port2);
    /// request polling (running, -1 changed, negative allow-missing -4 and other, reading states
    /// with/without card error and slot-0x140 call, fail path with and without directory-entry
    /// clear); both request flags; every state step, including directory matching loops (empty,
    /// blank, mismatch, multiple slots/entries), header check equal/mismatch and the unaligned icon
    /// copy, check words 12/13/14 equal/mismatch, next-slot scan (found/skip/exhausted), fill-slot,
    /// format check, async done/pending, size check equal/different, and when-idle busy/negative
    /// result paths; the four port-error checks with -10/-1/-2 hits and no hit; final state reset.
    /// Not reached: the dir-count-empty branch inside state 6 (the step itself sets the directory
    /// count equal to the positive slot count), and the state 7 / state 0x13 special fail branches
    /// of the poll step (the real sync table does not poll those states). The old cycle-driven
    /// event checks at loop back edges are never due at 60 Hz.
    #[test]
    fn cps2_mem_card_update_boundary() {
        fakes::boundary(old_update, new_update, 512, &|c, seed| setup(c, seed));
    }
}
