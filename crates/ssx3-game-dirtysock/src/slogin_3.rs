//! `slogin_3` (dirtysock): the memory-card request state machine's leaf helpers and step handlers,
//! native (`docs/plans/single-loop.md`, cluster n21, list `list-n21-dirtysock-slogin-3`).
//!
//! `mcReq_current` (`gp+0x1ae8`) and `mcReq_driver` (`gp+0x1aec`) stay in guest RAM at their game
//! addresses; their fields are reached through the named offsets below (`sMcReq` / `sMcDrv`).
//! Calls to every other function stay `call_regs` calls by address (same-unit callees included)
//! so the call logs match the old bodies' argument lanes. The two functions that hand a legacy
//! callee's private stack scratch on to another call are held under Rule 4 (see below).
//!
//! Held out of `TYPED` under Rule 4 (the old register-level bodies stay in `ssx3-game`):
//! - `SLogin_SetupIconSys` (0x003f8258): its old `0x520`-byte frame holds the `0x40`-byte
//!   `bgcolor` block at `sp+0x3d0`, zeroed by legacy `memset` (0x416210) and later read back
//!   (together with the copied light tables at `sp+0x410..sp+0x480`) while the body assembles
//!   the record; the `0x3c4`-byte `saveDesc.icon` at `sp+8` is zeroed by a second legacy
//!   `memset`, has its title written by legacy `mcReq_asciiToSjis` (0x3fa380) at `sp+0xc8`, and
//!   the assembled `sMcSaveParam` at `sp+0..sp+0x3d0` is passed (a0 = `sp`) to legacy
//!   `saveRec_setSaveDescription` (0x3fcdc8), whose result goes to legacy
//!   `slogin_mapSaveRecordError` (0x3f8178).
//! - `SLoginMc_OpenStep` (0x003f8c38): its old `0xa0`-byte frame holds the 80-byte search
//!   pattern at `sp+0`, written by legacy `mcReq_buildSearchPattern` (0x3fa7a0) and then passed as
//!   the directory buffer to the card driver's `getDir` callback (slot `+0x04`).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! event back-edge delivery in the 60 Hz boundary fixtures (native code charges no cycles), and
//! the stale argument lanes of callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SET_ERROR: u32 = 0x003f_86f0;
const GET_ERROR: u32 = 0x003f_8710;
const ABORT_AT_FLUSH: u32 = 0x003f_8720;
const ABORT_AT_CLOSE: u32 = 0x003f_8768;
const ABORT_AT_FINISH: u32 = 0x003f_87b0;

// --- Guest state offsets. ----------------------------------------------------------------------

/// `gp` words: the current `sMcReq` and the card driver `sMcDrv`.
const MC_REQ_CURRENT_GP: u32 = 0x1ae8;
const MC_REQ_DRIVER_GP: u32 = 0x1aec;

/// `sMcReq` fields (`src/seg/seg_2F41F8.c`): operation (`+0x00`), state/phase (`+0x04`),
/// recorded error (`+0x08`), `body.port`/descriptor (`+0x0c`), `body.slot` (`+0x10`),
/// `searchDir` (`+0x6c`, not used by this list) and `expected` (`+0x70`).
const MC_OP: u32 = 0x00;
const MC_ST: u32 = 0x04;
const MC_ERROR: u32 = 0x08;
const MC_PORT: u32 = 0x0c;
const MC_SLOT: u32 = 0x10;
const MC_EXPECTED: u32 = 0x70;

/// `sMcDrv` callbacks: `releaseUnit` (`+0x14`), `close` (`+0x1c`), `flush` (`+0x38`).
const DRV_RELEASE_UNIT: u32 = 0x14;
const DRV_CLOSE: u32 = 0x1c;
const DRV_FLUSH: u32 = 0x38;

/// The event back-edge addresses of the leaf loops.
const FIRST_DEVICE_HEAD: u32 = 0x003f_8568;
const LAST_DEVICE_HEAD: u32 = 0x003f_85a0;
const NEXT_DEVICE_UP_HEAD: u32 = 0x003f_8608;
const NEXT_DEVICE_DOWN_HEAD: u32 = 0x003f_8678;
const COUNT_DEVICES_HEAD: u32 = 0x003f_86c8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call `target` with whole 64-bit `a0..a3` and return the whole 64-bit `v0`.
fn call_regs(c: &mut Cpu, target: u32, args: [u64; 4]) -> R<u64> {
    for i in 0..4 {
        c.g[A0 + i][0] = args[i];
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Leaves. -----------------------------------------------------------------------------------

/// `int mcReq_findLowestSlot(unsigned mask)` (0x3f8550): first of the low 8 bits of `mask` set
/// (8 when none is).
pub fn slogin_mc_first_device_in_mask(c: &mut Cpu, mask: u32) -> u32 {
    let mask = mask & 0xffff;
    if (mask & 1) != 0 {
        return 0;
    }
    let mut i: u32 = 1;
    while i < 8 {
        if (mask & (1u32 << (i & 31))) != 0 {
            return i;
        }
        i = i.wrapping_add(1);
        if event_due(c) {
            deliver_event_here(c, FIRST_DEVICE_HEAD);
        }
    }
    8
}

/// `int mcReq_findHighestSlot(unsigned mask)` (0x3f8588): highest of the low 8 bits of `mask` set
/// (-1 when none is).
pub fn slogin_mc_last_device_in_mask(c: &mut Cpu, mask: u32) -> i32 {
    let mask = mask & 0xffff;
    if (mask & 0x80) != 0 {
        return 7;
    }
    let mut i: i32 = 6;
    loop {
        if i < 0 {
            return -1;
        }
        if (mask & (1u32 << ((i as u32) & 31))) != 0 {
            return i;
        }
        i -= 1;
        if event_due(c) {
            deliver_event_here(c, LAST_DEVICE_HEAD);
        }
    }
}

/// `int mcReq_findNextSlot(unsigned short slotMask, int dir)` (0x3f85c0): scan from the current
/// request slot (`mcReq_current->body.slot`, a signed short) to the next selected slot in
/// direction 0 (up) or 1 (down); -1 at either end, 18 for another direction.
pub fn slogin_mc_next_device_in_mask(c: &mut Cpu, mask: u32, direction: u64) -> i32 {
    let mask = (mask & 0xffff) as i32;
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    let slot = c.lh(state.wrapping_add(MC_SLOT)) as u16 as i16;
    let bit_at = |i: i16| ((mask >> ((i as u32) & 31)) & 1) != 0;
    if direction == 0 {
        let mut i = slot.wrapping_add(1);
        if (i as i64) >= 8 {
            return -1;
        }
        if bit_at(i) {
            return i as i32;
        }
        i = i.wrapping_add(1);
        loop {
            if (i as i64) >= 8 {
                return -1;
            }
            if bit_at(i) {
                return i as i32;
            }
            i = i.wrapping_add(1);
            if event_due(c) {
                deliver_event_here(c, NEXT_DEVICE_UP_HEAD);
            }
        }
    }
    if direction == 1 {
        let mut i = slot.wrapping_sub(1);
        if (i as i64) < 0 {
            return -1;
        }
        if bit_at(i) {
            return i as i32;
        }
        i = i.wrapping_sub(1);
        loop {
            if (i as i64) < 0 {
                return -1;
            }
            if bit_at(i) {
                return i as i32;
            }
            i = i.wrapping_sub(1);
            if event_due(c) {
                deliver_event_here(c, NEXT_DEVICE_DOWN_HEAD);
            }
        }
    }
    18
}

/// `int mcReq_countUnits(unsigned short mask)` (0x3f86b8): count the set bits among bits 0..7.
pub fn slogin_mc_count_devices_in_mask(c: &mut Cpu, mask: u32) -> u32 {
    let mask = mask & 0xffff;
    let mut count: u32 = 0;
    for i in 0..8u32 {
        if (mask & (1u32 << (i & 31))) != 0 {
            count = count.wrapping_add(1);
        }
        if i < 7 && event_due(c) {
            deliver_event_here(c, COUNT_DEVICES_HEAD);
        }
    }
    count
}

/// `void mcReq_setError(int error)` (0x3f86f0): record `error` at `mcReq_current + 8` unless the
/// operation is already one of the cleanup operations 11..13. Leaves the comparison result in
/// `v0` (1 when the write was suppressed, 0 when it happened).
pub fn slogin_mc_set_error(c: &mut Cpu, error: u32) -> u32 {
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    let op = c.lw(state.wrapping_add(MC_OP)) as u32;
    let suppressed = sx(op.wrapping_sub(0xb)) < 3u64;
    if !suppressed {
        c.sw(state.wrapping_add(MC_ERROR), error as u64);
    }
    suppressed as u32
}

/// `int mcReq_getError(void)` (0x3f8710): read the recorded error at `mcReq_current + 8`.
pub fn slogin_mc_get_error(c: &mut Cpu) -> u32 {
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    c.lw(state.wrapping_add(MC_ERROR)) as u32
}

// --- Cleanup starters. -------------------------------------------------------------------------

/// `int mcReq_startFlushCleanup(struct sMcReqBody*, int* out)` (0x3f8720): `*out = 1`, set
/// operation 11 and state 0x18, then call the driver's `flush` callback with the request's
/// descriptor; returns 0.
pub fn slogin_mc_abort_at_flush(c: &mut Cpu, out: u32) -> R<u32> {
    c.sw(out, 1);
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    let iface_at = gp(c, MC_REQ_DRIVER_GP);
    let iface = c.lw(iface_at) as u32;
    c.sw(state.wrapping_add(MC_OP), 0xb);
    c.sw(state.wrapping_add(MC_ST), 0x18);
    let target = c.lw(iface.wrapping_add(DRV_FLUSH)) as u32;
    let handle = c.lw(state.wrapping_add(MC_PORT));
    let _ = call_regs(c, target, [handle, sx(iface), 0, 0])?;
    Ok(0)
}

/// `int mcReq_startCloseCleanup(struct sMcReqBody*, int* out)` (0x3f8768): `*out = 1`, set
/// operation 12 and state 0x19, then call the driver's `close` callback with the descriptor;
/// returns 0.
pub fn slogin_mc_abort_at_close(c: &mut Cpu, out: u32) -> R<u32> {
    c.sw(out, 1);
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    let iface_at = gp(c, MC_REQ_DRIVER_GP);
    let iface = c.lw(iface_at) as u32;
    c.sw(state.wrapping_add(MC_OP), 0xc);
    c.sw(state.wrapping_add(MC_ST), 0x19);
    let target = c.lw(iface.wrapping_add(DRV_CLOSE)) as u32;
    let handle = c.lw(state.wrapping_add(MC_PORT));
    let _ = call_regs(c, target, [handle, sx(iface), 0, 0])?;
    Ok(0)
}

/// `int mcReq_startReleaseCleanup(int unit, int* out)` (0x3f87b0): `*out = 1`, set operation 13
/// and state 0x1a (state first), then call the driver's `releaseUnit` callback with the whole
/// incoming `unit` lane; returns 0.
pub fn slogin_mc_abort_at_finish(c: &mut Cpu, unit: u64, out: u32) -> R<u32> {
    c.sw(out, 1);
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    let iface_at = gp(c, MC_REQ_DRIVER_GP);
    let iface = c.lw(iface_at) as u32;
    c.sw(state.wrapping_add(MC_ST), 0x1a);
    c.sw(state.wrapping_add(MC_OP), 0xd);
    let target = c.lw(iface.wrapping_add(DRV_RELEASE_UNIT)) as u32;
    let _ = call_regs(c, target, [unit, sx(iface), 0x1a, 0xd])?;
    Ok(0)
}

// --- Step handlers. ---------------------------------------------------------------------------

/// `int mcReq_stepTransfer(int callResult, int* out, const int* reply)` (0x3f8ef8): state 27
/// (seek) finishes on success; states 28/29 (write/read) finish with 0 when `*reply` equals the
/// expected count, else 10. A non-zero result records the error and starts the flush cleanup.
/// Returns the cleanup's whole `v0` on that path.
pub fn slogin_mc_io_step(c: &mut Cpu, result: u64, out: u64, poll: u64) -> R<u64> {
    if out == 0 {
        return Ok(0x12);
    }
    if poll == 0 {
        return Ok(0x12);
    }
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state0 = c.lw(state_at) as u32;
    let op = c.lw(state0.wrapping_add(MC_OP));
    if op != 8 && op != 10 && op != 9 {
        return Ok(0x12);
    }
    c.sw(out as u32, 1);
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    let phase = c.lw(state.wrapping_add(MC_ST));
    if phase == 0x1b {
        if result != 0 {
            let _ = call_regs(c, SET_ERROR, [result, out, poll, result])?;
            let state_at = gp(c, MC_REQ_CURRENT_GP);
            let st = c.lw(state_at) as u32;
            let ret = call_regs(
                c,
                ABORT_AT_FLUSH,
                [sx(st.wrapping_add(MC_PORT)), out, poll, result],
            )?;
            return Ok(ret);
        }
        c.sw(out as u32, 2);
        return Ok(0);
    }
    if phase < 0x1b {
        c.sw(out as u32, 2);
        return Ok(0x12);
    }
    if phase >= 0x1e {
        c.sw(out as u32, 2);
        return Ok(0x12);
    }
    if result != 0 {
        let _ = call_regs(c, SET_ERROR, [result, out, poll, result])?;
        let state_at = gp(c, MC_REQ_CURRENT_GP);
        let st = c.lw(state_at) as u32;
        let ret = call_regs(
            c,
            ABORT_AT_FLUSH,
            [sx(st.wrapping_add(MC_PORT)), out, poll, result],
        )?;
        return Ok(ret);
    }
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let st = c.lw(state_at) as u32;
    let reply = c.lw(poll as u32);
    let expected = c.lw(st.wrapping_add(MC_EXPECTED));
    let ret = if expected != reply { 0xa } else { 0 };
    c.sw(out as u32, 2);
    Ok(ret)
}

/// `int mcReq_stepClose(int callResult, int* out, int pollResult)` (0x3f8ff0): state 24 (flush
/// done) closes the file and enters state 25; state 25 releases the unit and enters 26; state 26
/// finishes with 0 on success or the whole call result on failure. A failed step records the
/// error and starts the matching cleanup, returning its whole `v0`.
pub fn slogin_mc_close_step(c: &mut Cpu, result: u64, out: u64, poll: u64) -> R<u64> {
    if out == 0 {
        return Ok(0x12);
    }
    if poll == 0 {
        return Ok(0x12);
    }
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state0 = c.lw(state_at) as u32;
    let op = c.lw(state0.wrapping_add(MC_OP));
    if op != 7 {
        return Ok(0x12);
    }
    c.sw(out as u32, 1);
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    let phase = c.lw(state.wrapping_add(MC_ST));
    if phase == 0x19 {
        if result == 0 {
            let iface_at = gp(c, MC_REQ_DRIVER_GP);
            let iface = c.lw(iface_at) as u32;
            c.sw(state.wrapping_add(MC_ST), 0x1a);
            let target = c.lw(iface.wrapping_add(DRV_RELEASE_UNIT)) as u32;
            let slot = c.lw(state.wrapping_add(MC_SLOT));
            let _ = call_regs(c, target, [slot, 0x19, poll, 0])?;
            return Ok(0);
        }
        let _ = call_regs(c, SET_ERROR, [result, 0x19, poll, result])?;
        let state_at = gp(c, MC_REQ_CURRENT_GP);
        let st = c.lw(state_at) as u32;
        let slot = c.lw(st.wrapping_add(MC_SLOT));
        let ret = call_regs(c, ABORT_AT_FINISH, [slot, out, poll, result])?;
        return Ok(ret);
    }
    if phase >= 0x1a {
        if phase == 0x1a {
            c.sw(out as u32, 2);
            if result != 0 {
                return Ok(result);
            }
            return Ok(0);
        }
        c.sw(out as u32, 2);
        return Ok(0x12);
    }
    if phase == 0x18 {
        if result == 0 {
            c.sw(state.wrapping_add(MC_ST), 0x19);
            let iface_at = gp(c, MC_REQ_DRIVER_GP);
            let iface = c.lw(iface_at) as u32;
            let target = c.lw(iface.wrapping_add(DRV_CLOSE)) as u32;
            let handle = c.lw(state.wrapping_add(MC_PORT));
            let _ = call_regs(c, target, [handle, 0x19, poll, 0])?;
            return Ok(0);
        }
        let _ = call_regs(c, SET_ERROR, [result, 0x19, poll, result])?;
        let state_at = gp(c, MC_REQ_CURRENT_GP);
        let st = c.lw(state_at) as u32;
        let ret = call_regs(
            c,
            ABORT_AT_CLOSE,
            [sx(st.wrapping_add(MC_PORT)), out, poll, result],
        )?;
        return Ok(ret);
    }
    c.sw(out as u32, 2);
    Ok(0x12)
}

/// `int mcReq_stepCleanup(int callResult, int* out, int pollResult)` (0x3f9130): the cleanup
/// operations 11..13; state 24 closes, state 25 releases the unit, state 26 finishes with the
/// recorded error (whole `v0` of `mcReq_getError`, called with the old register lanes); 18 for a
/// bad state. `callResult` is not read.
pub fn slogin_mc_abort_step(c: &mut Cpu, out: u64, poll: u64) -> R<u64> {
    if out == 0 {
        return Ok(0x12);
    }
    if poll == 0 {
        return Ok(0x12);
    }
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state0 = c.lw(state_at) as u32;
    let op = c.lw(state0.wrapping_add(MC_OP)) as u32;
    if !(sx(op.wrapping_sub(0xb)) < 3u64) {
        return Ok(0x12);
    }
    c.sw(out as u32, 1);
    let state_at = gp(c, MC_REQ_CURRENT_GP);
    let state = c.lw(state_at) as u32;
    let phase = c.lw(state.wrapping_add(MC_ST));
    if phase == 0x19 {
        let iface_at = gp(c, MC_REQ_DRIVER_GP);
        let iface = c.lw(iface_at) as u32;
        c.sw(state.wrapping_add(MC_ST), 0x1a);
        let target = c.lw(iface.wrapping_add(DRV_RELEASE_UNIT)) as u32;
        let slot = c.lw(state.wrapping_add(MC_SLOT));
        let _ = call_regs(c, target, [slot, out, 0x19, 0])?;
        return Ok(0);
    }
    if phase < 0x1a {
        if phase == 0x18 {
            c.sw(state.wrapping_add(MC_ST), 0x19);
            let iface_at = gp(c, MC_REQ_DRIVER_GP);
            let iface = c.lw(iface_at) as u32;
            let target = c.lw(iface.wrapping_add(DRV_CLOSE)) as u32;
            let handle = c.lw(state.wrapping_add(MC_PORT));
            let _ = call_regs(c, target, [handle, out, 0x19, 0])?;
            return Ok(0);
        }
        c.sw(out as u32, 2);
        return Ok(0x12);
    }
    if phase == 0x1a {
        c.sw(out as u32, 2);
        let ret = call_regs(c, GET_ERROR, [sx(state), out, 0x19, 0])?;
        return Ok(ret);
    }
    c.sw(out as u32, 2);
    Ok(0x12)
}

/// `int mcReq_isOpen(void)` (0x3f9208): whether the card driver (`gp+0x1aec`) is installed.
pub fn slogin_mc_is_initialized(c: &mut Cpu) -> u32 {
    let driver_at = gp(c, MC_REQ_DRIVER_GP);
    (c.lw(driver_at) != 0) as u32
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_slogin_mc_first_device_in_mask(c: &mut Cpu) {
    let v = slogin_mc_first_device_in_mask(c, arg(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_mc_last_device_in_mask(c: &mut Cpu) {
    let v = slogin_mc_last_device_in_mask(c, arg(c, 0));
    set_ret(c, v as u32);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_mc_next_device_in_mask(c: &mut Cpu) {
    let v = slogin_mc_next_device_in_mask(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v as u32);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_mc_count_devices_in_mask(c: &mut Cpu) {
    let v = slogin_mc_count_devices_in_mask(c, arg(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_mc_set_error(c: &mut Cpu) {
    let v = slogin_mc_set_error(c, arg(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_mc_get_error(c: &mut Cpu) {
    let v = slogin_mc_get_error(c);
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_mc_abort_at_flush(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_abort_at_flush(c, arg(c, 1));
    done_u32(c, ra, r);
}

fn a_slogin_mc_abort_at_close(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_abort_at_close(c, arg(c, 1));
    done_u32(c, ra, r);
}

fn a_slogin_mc_abort_at_finish(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_abort_at_finish(c, arg64(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_slogin_mc_io_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_io_step(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_mc_close_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_close_step(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_mc_abort_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_abort_step(c, arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_mc_is_initialized(c: &mut Cpu) {
    let v = slogin_mc_is_initialized(c);
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003f_8550,
        a_slogin_mc_first_device_in_mask,
        "SLoginMc_FirstDeviceInMask",
    ),
    (
        0x003f_8588,
        a_slogin_mc_last_device_in_mask,
        "SLoginMc_LastDeviceInMask",
    ),
    (
        0x003f_85c0,
        a_slogin_mc_next_device_in_mask,
        "SLoginMc_NextDeviceInMask",
    ),
    (
        0x003f_86b8,
        a_slogin_mc_count_devices_in_mask,
        "SLoginMc_CountDevicesInMask",
    ),
    (0x003f_86f0, a_slogin_mc_set_error, "SLoginMc_SetError"),
    (0x003f_8710, a_slogin_mc_get_error, "SLoginMc_GetError"),
    (
        0x003f_8720,
        a_slogin_mc_abort_at_flush,
        "SLoginMc_AbortAtFlush",
    ),
    (
        0x003f_8768,
        a_slogin_mc_abort_at_close,
        "SLoginMc_AbortAtClose",
    ),
    (
        0x003f_87b0,
        a_slogin_mc_abort_at_finish,
        "SLoginMc_AbortAtFinish",
    ),
    (0x003f_8ef8, a_slogin_mc_io_step, "SLoginMc_IoStep"),
    (0x003f_8ff0, a_slogin_mc_close_step, "SLoginMc_CloseStep"),
    (0x003f_9130, a_slogin_mc_abort_step, "SLoginMc_AbortStep"),
    (
        0x003f_9208,
        a_slogin_mc_is_initialized,
        "SLoginMc_IsInitialized",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n21/` assignment).
    const GATE: u32 = DATA + 0x28b0;
    const MAGIC: u32 = 0x5e21_001c;

    const CFG: u32 = DATA + 0x10000;
    const RESULT: u32 = DATA + 0x10400;
    const CFG_SET_RET: u32 = CFG + 0x00;
    const CFG_FLUSH_LO: u32 = CFG + 0x04;
    const CFG_FLUSH_HI: u32 = CFG + 0x08;
    const CFG_CLOSE_LO: u32 = CFG + 0x0c;
    const CFG_CLOSE_HI: u32 = CFG + 0x10;
    const CFG_FINISH_LO: u32 = CFG + 0x14;
    const CFG_FINISH_HI: u32 = CFG + 0x18;
    const CFG_GET_LO: u32 = CFG + 0x1c;
    const CFG_GET_HI: u32 = CFG + 0x20;

    const STATE: u32 = DATA + 0x20000;
    const IFACE: u32 = DATA + 0x21000;
    const OUT: u32 = DATA + 0x30000;

    fn set_cfg64(c: &mut Cpu, lo: u32, hi: u32, v: u64) {
        c.bus.write32(lo, v as u32);
        c.bus.write32(hi, (v >> 32) as u32);
    }

    fn read_cfg64(c: &mut Cpu, lo: u32, hi: u32) -> u64 {
        ((c.bus.read32(hi) as u64) << 32) | c.bus.read32(lo) as u64
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_set_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_error),
                ssx3_ee::s14::f_003f86f0__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(CFG_SET_RET) as i32 as i64 as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_abort_at_flush(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_abort_at_flush),
                ssx3_ee::s14::f_003f8720__generated,
            );
        }
        c.g[V0][0] = read_cfg64(c, CFG_FLUSH_LO, CFG_FLUSH_HI);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_abort_at_close(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_abort_at_close),
                ssx3_ee::s14::f_003f8768__generated,
            );
        }
        c.g[V0][0] = read_cfg64(c, CFG_CLOSE_LO, CFG_CLOSE_HI);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_abort_at_finish(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_abort_at_finish),
                ssx3_ee::s14::f_003f87b0__generated,
            );
        }
        c.g[V0][0] = read_cfg64(c, CFG_FINISH_LO, CFG_FINISH_HI);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_error),
                ssx3_ee::s14::f_003f8710__generated,
            );
        }
        c.g[V0][0] = read_cfg64(c, CFG_GET_LO, CFG_GET_HI);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F86F0),
                fake_set_error,
                prev_cell(fake_set_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F8720),
                fake_abort_at_flush,
                prev_cell(fake_abort_at_flush),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F8768),
                fake_abort_at_close,
                prev_cell(fake_abort_at_close),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F87B0),
                fake_abort_at_finish,
                prev_cell(fake_abort_at_finish),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F8710),
                fake_get_error,
                prev_cell(fake_get_error),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..0x10u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn run_calls(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = start(c, seed, entry);
            fix(c, &mut r, seed);
        });
    }

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- SLoginMc_FirstDeviceInMask. -----------------------------------------------------------
    // Leaf: mask bits 0..7, bit 0 set (no loop), a set bit at each index 1..7, no low-8 bit
    // (bit 8 + bit 15 ignored -> 8), and upper bits above 16 masked off.

    result_pair!(
        old_first_device,
        new_first_device,
        ssx3_ee::s14::f_003f8550__generated,
        a_slogin_mc_first_device_in_mask,
    );

    #[test]
    fn slogin_mc_first_device_in_mask_boundary() {
        fakes::boundary_mapped(
            old_first_device,
            new_first_device,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f85_5000, 0);
                c.pc = 0x003f_8550;
                c.bus.write64(RESULT, 0);
                let mask: u32 = match seed % 12 {
                    0 => 0,
                    1 => 1,
                    2 => 0x80,
                    3 => 0x100,
                    4 => 0xffff,
                    5 => 0xaaaa,
                    6 => 0x5555,
                    7 => 1 << (seed % 8),
                    8 => (1 << (seed % 8)) | 0x100,
                    9 => r.next_u32() | 1,
                    10 => r.next_u32() & 0xfe,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = sx(mask);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_LastDeviceInMask. ------------------------------------------------------------
    // Leaf: bit 7 set (no loop), each set bit 0..6, no low-8 bit (bit 8 ignored -> -1), and upper
    // bits above 16 masked off.

    result_pair!(
        old_last_device,
        new_last_device,
        ssx3_ee::s14::f_003f8588__generated,
        a_slogin_mc_last_device_in_mask,
    );

    #[test]
    fn slogin_mc_last_device_in_mask_boundary() {
        fakes::boundary_mapped(
            old_last_device,
            new_last_device,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f85_8800, 0);
                c.pc = 0x003f_8588;
                c.bus.write64(RESULT, 0);
                let mask: u32 = match seed % 12 {
                    0 => 0,
                    1 => 0x80,
                    2 => 0x100,
                    3 => 0xffff,
                    4 => 0x7f,
                    5 => 0xaaaa,
                    6 => 0x5555,
                    7 => 1 << (seed % 8),
                    8 => (1 << (seed % 8)) | 0x100,
                    9 => r.next_u32() | 0x80,
                    10 => r.next_u32() & 0x7f,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = sx(mask);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_NextDeviceInMask. ------------------------------------------------------------
    // Leaf. Branches: direction 0 (up) and 1 (down) and other (including high-word-only 2^32 and
    // 2^32+1 -> 18); current slot -2,-1,0,3,6,7,8,9,0x7fff,-32768; mask 0, 1, 0x80, 0xff, 0x55,
    // 0xaa, random (with upper bits ignored); found at first/next candidate, wrapped to -32768
    // scanning low bits, and exhausted at either end.

    result_pair!(
        old_next_device,
        new_next_device,
        ssx3_ee::s14::f_003f85c0__generated,
        a_slogin_mc_next_device_in_mask,
    );

    #[test]
    fn slogin_mc_next_device_in_mask_boundary() {
        fakes::boundary_mapped(
            old_next_device,
            new_next_device,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f85_c000, 0);
                c.pc = 0x003f_85c0;
                c.bus.write64(RESULT, 0);
                c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
                fill(c, &mut r, STATE, 0x20);
                let slot: i16 = match seed % 12 {
                    0 => -2,
                    1 => -1,
                    2 => 0,
                    3 => 3,
                    4 => 6,
                    5 => 7,
                    6 => 8,
                    7 => 9,
                    8 => 0x7fff,
                    9 => -32768,
                    10 => (r.next_u32() & 0xf) as i16,
                    _ => r.next_u32() as i16,
                };
                c.bus.write16(STATE + MC_SLOT, slot as u16);
                let mask: u32 = match seed % 9 {
                    0 => 0,
                    1 => 1,
                    2 => 0x80,
                    3 => 0xff,
                    4 => 0x55,
                    5 => 0xaa,
                    6 => 0x100,
                    7 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32(),
                };
                let dir: u64 = match seed % 9 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0,
                    4 => 1,
                    5 => 0,
                    6 => 1,
                    7 => 0x1_0000_0000,
                    8 => 0x1_0000_0001,
                    _ => r.next_u32() as u64,
                };
                c.g[A0][0] = sx(mask);
                c.g[A1][0] = dir;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_CountDevicesInMask. ----------------------------------------------------------
    // Leaf: popcounts 0, 1, 8 (0xff/0xffff low 8), 4 (0x55/0xaa), bit 8 ignored (0x100 -> 0), and
    // random masks.

    result_pair!(
        old_count_devices,
        new_count_devices,
        ssx3_ee::s14::f_003f86b8__generated,
        a_slogin_mc_count_devices_in_mask,
    );

    #[test]
    fn slogin_mc_count_devices_in_mask_boundary() {
        fakes::boundary_mapped(
            old_count_devices,
            new_count_devices,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f86_b800, 0);
                c.pc = 0x003f_86b8;
                c.bus.write64(RESULT, 0);
                let mask: u32 = match seed % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 0xff,
                    3 => 0xffff,
                    4 => 0x55,
                    5 => 0xaa,
                    6 => 0x100,
                    7 => 0x00ff_00ff,
                    8 => r.next_u32() & 0xff,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = sx(mask);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_SetError. --------------------------------------------------------------------
    // Leaf: op 11/12/13 suppress the write (v0=1); every other op (0, 10, 14, 0xffffffff and random)
    // writes the error (v0=0), including error value 0 and sign-bit words.

    result_pair!(
        old_set_error,
        new_set_error,
        ssx3_ee::s14::f_003f86f0__generated,
        a_slogin_mc_set_error,
    );

    #[test]
    fn slogin_mc_set_error_boundary() {
        fakes::boundary_mapped(
            old_set_error,
            new_set_error,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f86_f000, 0);
                c.pc = 0x003f_86f0;
                c.bus.write64(RESULT, 0);
                c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
                fill(c, &mut r, STATE, 0x20);
                let op: u32 = match seed % 10 {
                    0 => 0,
                    1 => 10,
                    2 => 11,
                    3 => 12,
                    4 => 13,
                    5 => 14,
                    6 => 0xffff_ffff,
                    7 => 0xffff_fff0,
                    8 => r.next_u32(),
                    _ => 0,
                };
                c.bus.write32(STATE + MC_OP, op);
                let err: u32 = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    4 => 4,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = sx(err);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_GetError. --------------------------------------------------------------------
    // Leaf: returned error word sign-extended into the 64-bit v0 (0, positive, 0x7fffffff,
    // 0x80000000, 0xffffffff and random).

    result_pair!(
        old_get_error,
        new_get_error,
        ssx3_ee::s14::f_003f8710__generated,
        a_slogin_mc_get_error,
    );

    #[test]
    fn slogin_mc_get_error_boundary() {
        fakes::boundary_mapped(
            old_get_error,
            new_get_error,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f87_1000, 0);
                c.pc = 0x003f_8710;
                c.bus.write64(RESULT, 0);
                c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
                fill(c, &mut r, STATE, 0x20);
                let err: u32 = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    5 => 0,
                    _ => r.next_u32(),
                };
                c.bus.write32(STATE + MC_ERROR, err);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_AbortAtFlush. ----------------------------------------------------------------
    // Branches: descriptor 0/1/0xffffffff/0x80000000/random; *out targeting OUT, the state's op,
    // phase, descriptor or error word (aliasing proves the *out write precedes the state stores
    // and the descriptor reads); the driver flush callback is the FAKE miss target and receives
    // the descriptor sign-extended in a0 (and the driver pointer in a1).

    result_pair!(
        old_abort_at_flush,
        new_abort_at_flush,
        ssx3_ee::s14::f_003f8720__generated,
        a_slogin_mc_abort_at_flush,
    );

    fn abort_at_flush_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, STATE, 0x40);
        fill(c, r, IFACE, 0x40);
        fill(c, r, OUT, 0x40);
        c.bus.write32(IFACE + DRV_FLUSH, FAKE);
        c.bus.write32(IFACE + DRV_CLOSE, FAKE);
        c.bus.write32(IFACE + DRV_RELEASE_UNIT, FAKE);
        c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
        c.bus.write32(GAME_GP + MC_REQ_DRIVER_GP, IFACE);
        let handle: u32 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => 0xffff_fffe,
            _ => r.next_u32(),
        };
        c.bus.write32(STATE + MC_PORT, handle);
        let out: u32 = match seed % 8 {
            0 => OUT,
            1 => STATE,
            2 => STATE + MC_ST,
            3 => STATE + MC_PORT,
            4 => OUT + 4,
            5 => OUT + 4 * (seed % 8),
            6 => STATE + MC_ERROR,
            _ => OUT + 0x20,
        };
        c.g[A0][0] = sx(r.next_u32());
        c.g[A1][0] = sx(out);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    #[test]
    fn slogin_mc_abort_at_flush_boundary() {
        run_calls(
            old_abort_at_flush,
            new_abort_at_flush,
            0x003f_8720,
            120,
            &abort_at_flush_fixture,
        );
    }

    // --- SLoginMc_AbortAtClose. ----------------------------------------------------------------
    // Same branches as flush for operation 12 / state 0x19 and the driver close callback (+0x1c).

    result_pair!(
        old_abort_at_close,
        new_abort_at_close,
        ssx3_ee::s14::f_003f8768__generated,
        a_slogin_mc_abort_at_close,
    );

    fn abort_at_close_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, STATE, 0x40);
        fill(c, r, IFACE, 0x40);
        fill(c, r, OUT, 0x40);
        c.bus.write32(IFACE + DRV_FLUSH, FAKE);
        c.bus.write32(IFACE + DRV_CLOSE, FAKE);
        c.bus.write32(IFACE + DRV_RELEASE_UNIT, FAKE);
        c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
        c.bus.write32(GAME_GP + MC_REQ_DRIVER_GP, IFACE);
        let handle: u32 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => 0xffff_fffe,
            _ => r.next_u32(),
        };
        c.bus.write32(STATE + MC_PORT, handle);
        let out: u32 = match seed % 8 {
            0 => OUT,
            1 => STATE,
            2 => STATE + MC_ST,
            3 => STATE + MC_PORT,
            4 => OUT + 4,
            5 => OUT + 4 * (seed % 8),
            6 => STATE + MC_ERROR,
            _ => OUT + 0x20,
        };
        c.g[A0][0] = sx(r.next_u32());
        c.g[A1][0] = sx(out);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    #[test]
    fn slogin_mc_abort_at_close_boundary() {
        run_calls(
            old_abort_at_close,
            new_abort_at_close,
            0x003f_8768,
            120,
            &abort_at_close_fixture,
        );
    }

    // --- SLoginMc_AbortAtFinish. ---------------------------------------------------------------
    // Branches: whole-64-bit unit lane 0, 1, -1, high-word-only, 2^32+3 and random (forwarded to
    // the FAKE releaseUnit target with state 0x1a then op 13 written after *out; releaseUnit gets
    // a0 = unit, a1 = driver, a2 = 0x1a, a3 = 13); *out aliasing the state op/phase/descriptor.

    result_pair!(
        old_abort_at_finish,
        new_abort_at_finish,
        ssx3_ee::s14::f_003f87b0__generated,
        a_slogin_mc_abort_at_finish,
    );

    fn abort_at_finish_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, STATE, 0x40);
        fill(c, r, IFACE, 0x40);
        fill(c, r, OUT, 0x40);
        c.bus.write32(IFACE + DRV_FLUSH, FAKE);
        c.bus.write32(IFACE + DRV_CLOSE, FAKE);
        c.bus.write32(IFACE + DRV_RELEASE_UNIT, FAKE);
        c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
        c.bus.write32(GAME_GP + MC_REQ_DRIVER_GP, IFACE);
        let unit: u64 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => 0x0000_0001_0000_0000,
            4 => 0x0000_0002_0000_0003,
            _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        };
        let out: u32 = match seed % 8 {
            0 => OUT,
            1 => STATE,
            2 => STATE + MC_ST,
            3 => STATE + MC_PORT,
            4 => OUT + 4,
            5 => OUT + 4 * (seed % 8),
            6 => STATE + MC_ERROR,
            _ => OUT + 0x20,
        };
        c.g[A0][0] = unit;
        c.g[A1][0] = sx(out);
        c.g[A2][0] = sx(r.next_u32());
        c.g[A3][0] = sx(r.next_u32());
    }

    #[test]
    fn slogin_mc_abort_at_finish_boundary() {
        run_calls(
            old_abort_at_finish,
            new_abort_at_finish,
            0x003f_87b0,
            120,
            &abort_at_finish_fixture,
        );
    }

    // --- SLoginMc_IoStep. ----------------------------------------------------------------------
    // Branches: null out (18), high-word-only out, null reply (18), high-word-only reply; op 8/9/10
    // valid and 0/7/11/0xffffffff rejected (18 without touching *out); phase 0x1b success and
    // result-driven SetError + AbortAtFlush cleanup (returning the fake's whole 64-bit v0, with
    // low, -1 and non-canonical results); phase 0x1c/0x1d success (expected == reply), mismatch
    // (10), and cleanup; phase 0x1a and 0x1e/0xffffffff rejected; *out aliasing the phase,
    // descriptor, state op or the reply word (proving the *out = 1 write occurs before the state
    // and reply reads).

    result_pair!(
        old_io_step,
        new_io_step,
        ssx3_ee::s14::f_003f8ef8__generated,
        a_slogin_mc_io_step,
    );

    fn io_step_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let nz1: u64 = match seed % 5 {
            0 => 1,
            1 => u64::MAX,
            2 => 0x0000_0001_0000_0000,
            3 => 0xffff_ffff_0000_0001,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        let nz2: u64 = match seed % 4 {
            0 => 0x0000_0002_0000_0003,
            1 => 0xffff_ffff_8000_0000,
            2 => 1,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        let nz3: u64 = match seed % 3 {
            0 => 0x0000_0003_0000_0005,
            1 => 0xffff_ffff_ffff_fffe,
            _ => u64::MAX,
        };
        fill(c, r, STATE, 0x40);
        fill(c, r, IFACE, 0x40);
        fill(c, r, OUT, 0x40);
        c.bus.write32(IFACE + DRV_FLUSH, FAKE);
        c.bus.write32(IFACE + DRV_CLOSE, FAKE);
        c.bus.write32(IFACE + DRV_RELEASE_UNIT, FAKE);
        c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
        c.bus.write32(GAME_GP + MC_REQ_DRIVER_GP, IFACE);
        let abort_ret: u64 = match seed % 5 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => 0x0000_0002_0000_0003,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        set_cfg64(c, CFG_FLUSH_LO, CFG_FLUSH_HI, abort_ret);
        c.bus.write32(CFG_SET_RET, r.next_u32());
        let out_addr = OUT + 4 * (seed % 8);
        let poll_addr = OUT + 0x80 + 4 * (seed % 8);
        let poll_base = r.next_u32();
        let expected_ne = poll_base.wrapping_add(1);
        let (result, op, phase, expected, poll_val, out, poll) = match seed % 22 {
            0 => (0, 8u32, 0x1bu32, 0u32, poll_base, 0u64, poll_addr as u64),
            1 => (
                0,
                8,
                0x1b,
                0,
                poll_base,
                0x0000_0001_0000_0000u64,
                poll_addr as u64,
            ),
            2 => (0, 9, 0x1b, 0, poll_base, out_addr as u64, 0u64),
            3 => (
                0,
                10,
                0x1b,
                0,
                poll_base,
                out_addr as u64,
                0x0000_0001_0000_0000u64,
            ),
            4 => (0, 0, 0x1b, 0, poll_base, out_addr as u64, poll_addr as u64),
            5 => (0, 7, 0x1b, 0, poll_base, out_addr as u64, poll_addr as u64),
            6 => (0, 11, 0x1b, 0, poll_base, out_addr as u64, poll_addr as u64),
            7 => (
                0,
                0xffff_ffff,
                0x1b,
                0,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            8 => (0, 8, 0x1b, 0, poll_base, out_addr as u64, poll_addr as u64),
            9 => (
                nz1,
                9,
                0x1b,
                0,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            10 => (
                0,
                10,
                0x1c,
                poll_base,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            11 => (
                0,
                8,
                0x1d,
                expected_ne,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            12 => (
                nz2,
                9,
                0x1c,
                poll_base,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            13 => (
                0,
                8,
                0x1a,
                poll_base,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            14 => (
                0,
                9,
                0x1e,
                poll_base,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            15 => (
                0,
                10,
                0xffff_ffff,
                poll_base,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            16 => (
                nz3,
                8,
                0x1b,
                poll_base,
                poll_base,
                out_addr as u64,
                poll_addr as u64,
            ),
            17 => (
                0,
                9,
                0x1b,
                poll_base,
                poll_base,
                (STATE + MC_ST) as u64,
                poll_addr as u64,
            ),
            18 => (0, 9, 0x1c, 1, poll_base, poll_addr as u64, poll_addr as u64),
            19 => (
                0,
                10,
                0x1c,
                0,
                poll_base,
                poll_addr as u64,
                poll_addr as u64,
            ),
            20 => (
                0,
                8,
                0x1b,
                poll_base,
                poll_base,
                STATE as u64,
                poll_addr as u64,
            ),
            _ => (
                nz1,
                8,
                0x1c,
                poll_base,
                poll_base,
                (STATE + MC_PORT) as u64,
                poll_addr as u64,
            ),
        };
        c.bus.write32(STATE + MC_OP, op);
        c.bus.write32(STATE + MC_ST, phase);
        c.bus.write32(STATE + MC_EXPECTED, expected);
        c.bus.write32(poll_addr, poll_val);
        c.g[A0][0] = result;
        c.g[A1][0] = out;
        c.g[A2][0] = poll;
        c.g[A3][0] = 0;
    }

    #[test]
    fn slogin_mc_io_step_boundary() {
        run_calls(old_io_step, new_io_step, 0x003f_8ef8, 264, &io_step_fixture);
    }

    // --- SLoginMc_CloseStep. -------------------------------------------------------------------
    // Branches: null out, high-word-only out, null value, high-word-only poll value; op 0/6/8/
    // 0xffffffff rejected (18 without touching *out); phase 0x19 success (releaseUnit) and error
    // (SetError + AbortAtFinish returning its whole 64-bit v0, including non-canonical results);
    // phase 0x18 success (close) and error (SetError + AbortAtClose with non-canonical v0); phase
    // 0x1a terminal success (0) and failure returning the whole non-canonical callResult; phases
    // 0x17, 0x1b and 0xffffffff rejected with *out = 2; *out aliasing the state op, phase,
    // descriptor or error word.

    result_pair!(
        old_close_step,
        new_close_step,
        ssx3_ee::s14::f_003f8ff0__generated,
        a_slogin_mc_close_step,
    );

    fn close_step_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let nz1: u64 = match seed % 5 {
            0 => 1,
            1 => u64::MAX,
            2 => 0x0000_0001_0000_0000,
            3 => 0xffff_ffff_8000_0000,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        let nz2: u64 = match seed % 4 {
            0 => 0x0000_0002_0000_0003,
            1 => 0xffff_ffff_ffff_fffe,
            2 => 1,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        let nz3: u64 = match seed % 6 {
            0 => 0x0000_0001_0000_002a,
            1 => 0xffff_ffff_ffff_fffe,
            2 => 0x8000_0000_0000_0001,
            3 => 1,
            4 => u64::MAX,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        let nz4: u64 = match seed % 4 {
            0 => 0x0000_0003_0000_0007,
            1 => 0xffff_ffff_0000_0001,
            2 => 0x0000_0000_8000_0000,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        fill(c, r, STATE, 0x40);
        fill(c, r, IFACE, 0x40);
        fill(c, r, OUT, 0x40);
        c.bus.write32(IFACE + DRV_FLUSH, FAKE);
        c.bus.write32(IFACE + DRV_CLOSE, FAKE);
        c.bus.write32(IFACE + DRV_RELEASE_UNIT, FAKE);
        c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
        c.bus.write32(GAME_GP + MC_REQ_DRIVER_GP, IFACE);
        let handle: u32 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => 0xffff_fffe,
            _ => r.next_u32(),
        };
        c.bus.write32(STATE + MC_PORT, handle);
        let slot: u32 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => 0x7fff,
            _ => r.next_u32(),
        };
        c.bus.write32(STATE + MC_SLOT, slot);
        let close_ret: u64 = match seed % 5 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => 0x0000_0002_0000_0003,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        let finish_ret: u64 = match seed % 5 {
            0 => 0,
            1 => 0xffff_ffff_ffff_fffe,
            2 => 0x0000_0001_0000_0000,
            3 => 0x0000_0004_0000_0005,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        set_cfg64(c, CFG_CLOSE_LO, CFG_CLOSE_HI, close_ret);
        set_cfg64(c, CFG_FINISH_LO, CFG_FINISH_HI, finish_ret);
        c.bus.write32(CFG_SET_RET, r.next_u32());
        let poll_base: u64 = match seed % 4 {
            0 => 1,
            1 => 0xffff_ffff_ffff_ffff,
            2 => 0x0000_0000_8000_0000,
            _ => (r.next_u32() as u64) | 0x0000_0001_0000_0001,
        };
        let out_base = OUT + 4 * (seed % 8);
        let (result, op, phase, out, poll) = match seed % 24 {
            0 => (0, 7u32, 0x1au32, 0u64, poll_base),
            1 => (0, 7, 0x1a, 0x0000_0001_0000_0000, poll_base),
            2 => (0, 7, 0x1a, out_base as u64, 0u64),
            3 => (0, 7, 0x18, out_base as u64, 0x0000_0001_0000_0000),
            4 => (0, 0, 0x18, out_base as u64, poll_base),
            5 => (0, 6, 0x18, out_base as u64, poll_base),
            6 => (0, 8, 0x18, out_base as u64, poll_base),
            7 => (0, 0xffff_ffff, 0x18, out_base as u64, poll_base),
            8 => (0, 7, 0x19, out_base as u64, poll_base),
            9 => (nz1, 7, 0x19, out_base as u64, poll_base),
            10 => (0, 7, 0x18, out_base as u64, poll_base),
            11 => (nz2, 7, 0x18, out_base as u64, poll_base),
            12 => (0, 7, 0x1a, out_base as u64, poll_base),
            13 => (nz3, 7, 0x1a, out_base as u64, poll_base),
            14 => (0, 7, 0x17, out_base as u64, poll_base),
            15 => (0, 7, 0x1b, out_base as u64, poll_base),
            16 => (0, 7, 0xffff_ffff, out_base as u64, poll_base),
            17 => (0x0000_0001_0000_0000, 7, 0x19, out_base as u64, poll_base),
            18 => (nz4, 7, 0x18, out_base as u64, poll_base),
            19 => (0, 7, 0x18, STATE as u64, poll_base),
            20 => (0, 7, 0x18, (STATE + MC_ST) as u64, poll_base),
            21 => (0, 7, 0x18, (STATE + MC_PORT) as u64, poll_base),
            22 => (nz4, 7, 0x1a, out_base as u64, poll_base),
            _ => (0, 7, 0x19, (STATE + MC_ERROR) as u64, poll_base),
        };
        c.bus.write32(STATE + MC_OP, op);
        c.bus.write32(STATE + MC_ST, phase);
        c.g[A0][0] = result;
        c.g[A1][0] = out;
        c.g[A2][0] = poll;
        c.g[A3][0] = 0;
    }

    #[test]
    fn slogin_mc_close_step_boundary() {
        run_calls(
            old_close_step,
            new_close_step,
            0x003f_8ff0,
            288,
            &close_step_fixture,
        );
    }

    // --- SLoginMc_AbortStep. -------------------------------------------------------------------
    // Branches: null out, high-word-only out, null value, high-word-only poll value; op 0/10/14/
    // 0xffffffff rejected (18 without touching *out); op 11/12/13 with phase 0x19 (releaseUnit)
    // and 0x18 (close), each returning 0; phase 0x1a terminal calling GetError and returning its
    // whole non-canonical 64-bit v0 after *out = 2; phases 0x17, 0x1b and 0xffffffff rejected with
    // *out = 2; *out aliasing the phase word.

    result_pair!(
        old_abort_step,
        new_abort_step,
        ssx3_ee::s14::f_003f9130__generated,
        a_slogin_mc_abort_step,
    );

    fn abort_step_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, STATE, 0x40);
        fill(c, r, IFACE, 0x40);
        fill(c, r, OUT, 0x40);
        c.bus.write32(IFACE + DRV_FLUSH, FAKE);
        c.bus.write32(IFACE + DRV_CLOSE, FAKE);
        c.bus.write32(IFACE + DRV_RELEASE_UNIT, FAKE);
        c.bus.write32(GAME_GP + MC_REQ_CURRENT_GP, STATE);
        c.bus.write32(GAME_GP + MC_REQ_DRIVER_GP, IFACE);
        let handle: u32 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => 0xffff_fffe,
            _ => r.next_u32(),
        };
        c.bus.write32(STATE + MC_PORT, handle);
        let slot: u32 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => 0x7fff,
            _ => r.next_u32(),
        };
        c.bus.write32(STATE + MC_SLOT, slot);
        let get_ret: u64 = match seed % 5 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => 0x0000_0002_0000_0003,
            _ => ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64,
        };
        set_cfg64(c, CFG_GET_LO, CFG_GET_HI, get_ret);
        let poll_base: u64 = match seed % 4 {
            0 => 1,
            1 => 0xffff_ffff_ffff_ffff,
            2 => 0x0000_0000_8000_0000,
            _ => (r.next_u32() as u64) | 0x0000_0001_0000_0001,
        };
        let out_base = OUT + 4 * (seed % 8);
        let (op, phase, out, poll) = match seed % 18 {
            0 => (11u32, 0x1au32, 0u64, poll_base),
            1 => (11, 0x1a, 0x0000_0001_0000_0000, poll_base),
            2 => (11, 0x1a, out_base as u64, 0u64),
            3 => (11, 0x1a, out_base as u64, 0x0000_0001_0000_0000),
            4 => (0, 0x1a, out_base as u64, poll_base),
            5 => (10, 0x1a, out_base as u64, poll_base),
            6 => (14, 0x1a, out_base as u64, poll_base),
            7 => (0xffff_ffff, 0x1a, out_base as u64, poll_base),
            8 => (11, 0x19, out_base as u64, poll_base),
            9 => (12, 0x19, out_base as u64, poll_base),
            10 => (13, 0x18, out_base as u64, poll_base),
            11 => (11, 0x18, out_base as u64, poll_base),
            12 => (12, 0x1a, out_base as u64, poll_base),
            13 => (13, 0x1a, out_base as u64, poll_base),
            14 => (11, 0x17, out_base as u64, poll_base),
            15 => (11, 0x1b, out_base as u64, poll_base),
            16 => (11, 0xffff_ffff, out_base as u64, poll_base),
            _ => (11, 0x1a, (STATE + MC_ST) as u64, poll_base),
        };
        c.bus.write32(STATE + MC_OP, op);
        c.bus.write32(STATE + MC_ST, phase);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A1][0] = out;
        c.g[A2][0] = poll;
        c.g[A3][0] = 0;
    }

    #[test]
    fn slogin_mc_abort_step_boundary() {
        run_calls(
            old_abort_step,
            new_abort_step,
            0x003f_9130,
            288,
            &abort_step_fixture,
        );
    }

    // --- SLoginMc_IsInitialized. ---------------------------------------------------------------
    // Leaf: driver word 0 -> 0; nonzero pointers including sign-bit words -> 1.

    result_pair!(
        old_is_initialized,
        new_is_initialized,
        ssx3_ee::s14::f_003f9208__generated,
        a_slogin_mc_is_initialized,
    );

    #[test]
    fn slogin_mc_is_initialized_boundary() {
        fakes::boundary_mapped(
            old_is_initialized,
            new_is_initialized,
            160,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f92_0800, 0);
                c.pc = 0x003f_9208;
                c.bus.write64(RESULT, 0);
                let driver: u32 = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => IFACE,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    5 => 0,
                    _ => r.next_u32() | 0x8000_0000,
                };
                c.bus.write32(GAME_GP + MC_REQ_DRIVER_GP, driver);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
