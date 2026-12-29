//! `slogin_3` (dirtysock): the memory-card request state machine's leaf helpers and step handlers,
//! native (`docs/plans/single-loop.md`, cluster n21, list `list-n21-dirtysock-slogin-3`).
//!
//! `mcReq_current` (`gp+0x1ae8`) and `mcReq_driver` (`gp+0x1aec`) stay in guest RAM at their game
//! addresses; their fields are reached through the named offsets below (`sMcReq` / `sMcDrv`).
//! Calls to every other function stay `call_regs` calls by address (same-unit callees included)
//! so the call logs match the old bodies' argument lanes.
//!
//! `SLogin_SetupIconSys` and `SLoginMc_OpenStep` build their records in Rust and lend them, in
//! their frame, to the one call that reads them.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! event back-edge delivery in the 60 Hz boundary fixtures (native code charges no cycles), and
//! the stale argument lanes of callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::slogin_2::ICON_BYTES;
use crate::slogin_5::{dir_path, sjis_text};
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const NEXT_DEVICE_IN_MASK: u32 = 0x003f_85c0;
const BUILD_FILE_PATHS: u32 = 0x003f_a818;
const STORE_SET_ICON_SYS: u32 = 0x003f_cdc8;
const MAP_STORE_ERROR: u32 = 0x003f_8178;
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

/// Where [`slogin_mc_open_step`] goes back to for the next device.
const OPEN_NEXT_DEVICE_HEAD: u32 = 0x003f_8d4c;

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

// --- Card steps. -------------------------------------------------------------------------------

/// The current request and the card driver, for the step functions. Both words are read again after
/// every call, as in the original.
pub(crate) mod card {
    use super::*;

    /// `sMcReq` fields for a step: its two file paths, the file or directory name and the direction
    /// of the search for a device.
    pub const PATH_A: u32 = 0x14;
    pub const PATH_B: u32 = 0x34;
    pub const NAME: u32 = 0x54;
    pub const DIRECTION: u32 = 0x6c;

    /// `sMcDrv`: the device mask, its functions, then the save: its icon, `icon.sys` and sizes.
    pub const DEVICES: u32 = 0x0;
    pub const FIND_DIR: u32 = 0x4;
    pub const GET_FREE: u32 = 0x8;
    pub const GET_ENTRIES: u32 = 0xc;
    pub const GET_INFO: u32 = 0x10;
    pub const FINISH: u32 = DRV_RELEASE_UNIT;
    pub const OPEN: u32 = 0x18;
    pub const CLOSE: u32 = DRV_CLOSE;
    pub const MAKE_DIR: u32 = 0x20;
    pub const DELETE: u32 = 0x24;
    pub const DELETE_DIR: u32 = 0x28;
    pub const WRITE: u32 = 0x30;
    pub const FLUSH: u32 = DRV_FLUSH;
    pub const GET_FOUND_NAME: u32 = 0x44;
    pub const SAVE: u32 = 0x50;

    /// Files in the save's directory: the icon and the browser's record.
    pub const ICON_NAME: u32 = 0x0049_7410;
    pub const ICON_SYS_NAME: u32 = 0x0049_7420;

    /// Phases that all three operations have.
    pub const PHASE_INFO: u64 = 1;
    pub const PHASE_FIND_DIR: u64 = 2;
    pub const PHASE_FINISH: u64 = 0x1a;

    /// What a step stores at `out`: it waits for the driver, or it is over.
    pub const WAITING: u64 = 1;
    pub const OVER: u64 = 2;

    /// Answers of the steps and of the driver.
    pub const NO_CARD: u64 = 3;
    pub const NOT_FOUND: u64 = 4;
    pub const BAD_ANSWER: u64 = 0xa;
    pub const BAD_STATE: u64 = 0x12;

    pub fn request(c: &mut Cpu) -> u32 {
        let at = gp(c, MC_REQ_CURRENT_GP);
        c.lw(at) as u32
    }

    /// The word at this offset in the driver.
    pub fn driver(c: &mut Cpu, offset: u32) -> u64 {
        let at = gp(c, MC_REQ_DRIVER_GP);
        let driver = c.lw(at) as u32;
        c.lw(driver.wrapping_add(offset))
    }

    /// The address at this offset in the driver.
    pub fn driver_at(c: &mut Cpu, offset: u32) -> u64 {
        let at = gp(c, MC_REQ_DRIVER_GP);
        let driver = c.lw(at) as u32;
        sx(driver.wrapping_add(offset))
    }

    pub fn mode(c: &mut Cpu) -> u64 {
        let request = request(c);
        c.lw(request.wrapping_add(MC_OP))
    }

    pub fn phase(c: &mut Cpu) -> u64 {
        let request = request(c);
        c.lw(request.wrapping_add(MC_ST))
    }

    /// The number of the device in use.
    pub fn device(c: &mut Cpu) -> u64 {
        let request = request(c);
        c.lw(request.wrapping_add(MC_SLOT))
    }

    /// The address of this field of the request.
    pub fn field(c: &mut Cpu, offset: u32) -> u64 {
        sx(request(c).wrapping_add(offset))
    }

    /// Enter `phase`, then have the driver do its work. The answer comes with the next poll.
    pub fn start<const N: usize>(c: &mut Cpu, phase: u64, work: u32, args: [u64; N]) -> R<u64> {
        let request = request(c);
        c.sw(request.wrapping_add(MC_ST), phase);
        let work = driver(c, work);
        call_wide(c, work as u32, args)?;
        Ok(0)
    }

    /// End the step with this answer.
    pub fn over(c: &mut Cpu, out: u32, answer: u64) -> R<u64> {
        c.sw(out, OVER);
        Ok(answer)
    }

    /// End the step with the recorded error.
    pub fn over_with_recorded(c: &mut Cpu, out: u32) -> R<u64> {
        c.sw(out, OVER);
        call_wide(c, GET_ERROR, [])
    }

    pub fn set_error(c: &mut Cpu, error: u64) -> R<()> {
        call_wide(c, SET_ERROR, [error])?;
        Ok(())
    }

    /// The recorded error.
    pub fn recorded(c: &mut Cpu) -> R<u64> {
        call_wide(c, GET_ERROR, [])
    }

    /// Record `error` and end the driver's work on the device.
    pub fn fail(c: &mut Cpu, out: u64, error: u64) -> R<u64> {
        set_error(c, error)?;
        abort(c, out)
    }

    pub fn abort(c: &mut Cpu, out: u64) -> R<u64> {
        let device = device(c);
        call_wide(c, ABORT_AT_FINISH, [device, out])
    }

    /// As [`fail`], with a file to close first.
    pub fn fail_and_close(c: &mut Cpu, out: u64, error: u64) -> R<u64> {
        set_error(c, error)?;
        let file = field(c, MC_PORT);
        call_wide(c, ABORT_AT_CLOSE, [file, out])
    }

    /// As [`fail`], with a file to flush and close first.
    pub fn fail_and_flush(c: &mut Cpu, out: u64, error: u64) -> R<u64> {
        set_error(c, error)?;
        let file = field(c, MC_PORT);
        call_wide(c, ABORT_AT_FLUSH, [file, out])
    }

    pub fn finish(c: &mut Cpu) -> R<u64> {
        let device = device(c);
        start(c, PHASE_FINISH, FINISH, [device])
    }

    /// Keep the opened file's number.
    pub fn keep_file(c: &mut Cpu, file: u64) {
        let request = request(c);
        c.sw(request.wrapping_add(MC_PORT), file);
    }

    pub fn open_file(c: &mut Cpu) -> u64 {
        let request = request(c);
        c.lw(request.wrapping_add(MC_PORT))
    }

    /// Look for the save's directory. Its path, which only the driver reads, is lent at the
    /// bottom of the caller's old `frame`-byte frame (the address the old body gave it).
    pub fn find_dir(c: &mut Cpu, frame: u32) -> R<u64> {
        let name = field(c, NAME) as u32;
        let path = dir_path(c, name);
        lend(c, frame, |c, sp| {
            for (at, byte) in (sp..).zip(path) {
                c.sb(at, byte as u64);
            }
            let device = device(c);
            start(c, PHASE_FIND_DIR, FIND_DIR, [sx(sp), device])
        })
    }

    /// Build the paths of the save's directory and its data file from the save's name.
    pub fn build_file_paths(c: &mut Cpu) -> R<()> {
        let [a, b, name] = [PATH_A, PATH_B, NAME].map(|at| field(c, at));
        let save = driver_at(c, SAVE);
        call_wide(c, BUILD_FILE_PATHS, [a, b, save, name])?;
        Ok(())
    }

    /// Go on to the next device of the mask, if there is one.
    pub fn next_device(c: &mut Cpu) -> R<Option<u64>> {
        const NONE: u64 = u64::MAX;
        let mask = driver_at(c, DEVICES) as u32;
        let mask = c.lhu(mask);
        let direction = field(c, DIRECTION) as u32;
        let direction = c.lw(direction);
        let device = call_wide(c, NEXT_DEVICE_IN_MASK, [mask, direction])?;
        let request = request(c);
        c.sw(request.wrapping_add(MC_SLOT), device);
        Ok((device != NONE).then_some(device))
    }

    /// Ask the driver about `device`.
    pub fn start_device(c: &mut Cpu, device: u64) -> R<u64> {
        start(c, PHASE_INFO, GET_INFO, [device])
    }
}

/// `int SLoginMc_OpenStep(int result, int* out, const int* detail)` (0x3f8c38): one phase of
/// opening the save on the first device that has it (mode 3) or on one device (mode 6). `result`
/// and `detail` are the driver's answer to the last phase.
pub fn slogin_mc_open_step(c: &mut Cpu, result: u64, out: u64, detail: u64) -> R<u64> {
    use card::*;
    const FRAME: u32 = 0xa0;
    const OPEN_ANY: u64 = 3;
    const OPEN_ONE: u64 = 6;
    const PHASE_OPEN: u64 = 0x16;
    const FOUND: u64 = 1;
    const READ_WRITE: u64 = 3;
    if out == 0 || detail == 0 || !matches!(mode(c), OPEN_ANY | OPEN_ONE) {
        return Ok(BAD_STATE);
    }
    let at = out as u32;
    c.sw(at, WAITING);
    match phase(c) {
        PHASE_INFO => match result {
            0 => find_dir(c, FRAME),
            NO_CARD if mode(c) == OPEN_ANY => match next_device(c)? {
                Some(device) => start_device(c, device),
                None => over(c, at, NO_CARD),
            },
            _ => over(c, at, result),
        },
        PHASE_FIND_DIR if result == 0 => match c.lw(detail as u32) {
            FOUND => {
                build_file_paths(c)?;
                let [path, other] = [PATH_A, PATH_B].map(|at| field(c, at));
                let device = device(c);
                start(c, PHASE_OPEN, OPEN, [path, other, device, READ_WRITE])
            }
            0 => {
                set_error(c, NOT_FOUND)?;
                finish(c)
            }
            _ => over(c, at, BAD_ANSWER),
        },
        PHASE_OPEN if result == 0 => {
            let file = c.lw(detail as u32);
            keep_file(c, file);
            over(c, at, if (file as i64) < 0 { BAD_ANSWER } else { 0 })
        }
        PHASE_FIND_DIR | PHASE_OPEN => fail(c, out, result),
        PHASE_FINISH if result != 0 => over(c, at, result),
        PHASE_FINISH => {
            if mode(c) == OPEN_ANY {
                if recorded(c)? == 0 {
                    return over(c, at, 0);
                }
                if let Some(device) = next_device(c)? {
                    if event_due(c) {
                        deliver_event_here(c, OPEN_NEXT_DEVICE_HEAD);
                    }
                    return start_device(c, device);
                }
            }
            over_with_recorded(c, at)
        }
        _ => over(c, at, BAD_STATE),
    }
}

// --- Browser record. ---------------------------------------------------------------------------

/// `int SLogin_SetupIconSys(const void* icon)` (0x3f8258): hand the store the save's icon and its
/// `icon.sys`, the record that the console's browser reads.
pub fn slogin_setup_icon_sys(c: &mut Cpu, icon: u64) -> R<u64> {
    const FRAME: u32 = 0x520;
    const NO_ICON: u64 = 7;
    if icon == 0 {
        return Ok(NO_ICON);
    }
    // The description is lent to the store (at the old frame's address).
    let description = save_description(c, icon as u32);
    let error = lend(c, FRAME, |c, sp| {
        for (at, byte) in (sp..).zip(description) {
            c.sb(at, byte as u64);
        }
        call_wide(c, STORE_SET_ICON_SYS, [sx(sp)])
    })?;
    call_wide(c, MAP_STORE_ERROR, [error])
}

/// The save's description: the icon, its size, `icon.sys` and the number of KiB for the icon.
fn save_description(c: &mut Cpu, icon: u32) -> [u8; 0x3d0] {
    /// `"PS2D"` and a NUL.
    const MAGIC: u32 = 0x004a_4bd0;
    /// Three light directions, three light colours and the ambient colour, each of four floats.
    const LIGHTS: u32 = 0x0049_7320;
    const LIGHTS_SIZE: u32 = 0x70;
    const TITLE: u32 = 0x0049_7390;
    const ICON_FILE: u32 = 0x0049_73a0;
    const ICON_FILE_SIZE: u32 = 9;
    const ICON_SYS: usize = 8;
    /// Where the title's second line starts, in bytes.
    const SECOND_LINE: u16 = 0x10;
    const TRANSPARENCY: u32 = 0x60;
    const BLUE: u32 = 0x80;
    const ICON_KIB: u32 = 0x22;

    let mut out = [0; 0x3d0];
    let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &icon.to_le_bytes());
    put(4, &(ICON_BYTES as u32).to_le_bytes());
    put(0x3cc, &ICON_KIB.to_le_bytes());
    // The rest is `icon.sys`.
    put(ICON_SYS, &guest_bytes(c, MAGIC, 5));
    put(ICON_SYS + 0x6, &SECOND_LINE.to_le_bytes());
    put(ICON_SYS + 0xc, &TRANSPARENCY.to_le_bytes());
    // Four background colours, the first two of them blue.
    put(ICON_SYS + 0x18, &BLUE.to_le_bytes());
    put(ICON_SYS + 0x28, &BLUE.to_le_bytes());
    put(ICON_SYS + 0x50, &guest_bytes(c, LIGHTS, LIGHTS_SIZE));
    put(ICON_SYS + 0xc0, &sjis_text(c, TITLE));
    for icon_name in [0x104, 0x144, 0x184] {
        let name = guest_bytes(c, ICON_FILE, ICON_FILE_SIZE);
        put(ICON_SYS + icon_name, &name);
    }
    out
}

fn guest_bytes(c: &mut Cpu, at: u32, size: u32) -> Vec<u8> {
    (at..at + size).map(|at| c.lbu(at) as u8).collect()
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

fn a_slogin_setup_icon_sys(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_setup_icon_sys(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_slogin_mc_open_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_open_step(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_8258, a_slogin_setup_icon_sys, "SLogin_SetupIconSys"),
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
    (0x003f_8c38, a_slogin_mc_open_step, "SLoginMc_OpenStep"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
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

#[cfg(test)]
pub(crate) mod step_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::login_fakes::{GET_ERROR, *};
    use crate::ssx3_ee::s14;

    const OUT: u32 = SPARE;
    const DETAIL: u32 = SPARE + 0x10;
    const INFO: u32 = DRIVER_CALL + card::GET_INFO;
    const FIND_DIR: u32 = DRIVER_CALL + card::FIND_DIR;
    const OPEN: u32 = DRIVER_CALL + card::OPEN;
    const FINISH: u32 = DRIVER_CALL + card::FINISH;

    /// The card's answers: none of the errors that a step looks for, then those.
    const RESULTS: [u64; 6] = [0, 3, 4, 7, u64::MAX, 0x1_0000_0000];

    pub(crate) const ANSWERS: u32 = 12;

    /// One call of a step: the phase, the request's mode, the driver's answer and its detail, and
    /// what `SLoginMc_GetError` and `SLoginMc_NextDeviceInMask` answer.
    pub(crate) fn step(c: &mut Cpu, r: &mut Rng, s: &mut Script, phase: u32, mode: u32, n: u32) {
        // Each answer comes with a next device and without one.
        let (n, last) = (n % ANSWERS, n / ANSWERS % 2 == 1);
        c.bus.write32(REQUEST + MC_OP, mode);
        c.bus.write32(REQUEST + MC_ST, phase);
        let direction = r.next_u32();
        c.bus.write32(SPARE + 0x20, direction);
        c.bus.write32(REQUEST + card::DIRECTION, SPARE + 0x20);
        let details = [0, 1, 0xffff_ffff, 2, 0x7fff_ffff];
        let (result, detail) = if n < 6 {
            (RESULTS[n as usize], pick(r, &details))
        } else {
            (0, details[n as usize % 5])
        };
        c.bus.write32(DETAIL, detail);
        s.always(GET_ERROR, [0, 5, 0x1_0000_0000][n as usize % 3]);
        s.always(
            NEXT_DEVICE_IN_MASK,
            if last {
                u64::MAX
            } else {
                [1, 0xffff_ffff][n as usize % 2]
            },
        );
        dirty_stack(c);
        args(c, &[result, pointer(r, OUT), pointer(r, DETAIL)]);
    }

    const CALLS: u32 = 16 * 2 * ANSWERS;
    const NO_DETAIL: u32 = CALLS + 1;
    const MODES: u32 = CALLS + 2;

    fn open_step(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let phase = [1, 2, 0x16, 0x1a, 0, 3, 0x17, 0xffff_ffff][seed as usize % 8];
        let mode = [3, 6][seed as usize / 8 % 2];
        step(c, r, s, phase, mode, seed / 16);
        match seed {
            CALLS => c.g[A1][0] = 0,
            NO_DETAIL => c.g[A2][0] = 0,
            MODES.. => c.bus.write32(REQUEST + MC_OP, seed - MODES),
            _ => {}
        }
    }

    #[test]
    fn slogin_mc_open_step_boundary() {
        const NEXT: u32 = NEXT_DEVICE_IN_MASK;
        check(Row {
            entry: 0x003f_8c38,
            old: s14::f_003f8c38__generated,
            table: TYPED,
            seeds: MODES + 10,
            fixture: open_step,
            exits: &[
                (&[], Some(0x12)),
                (&[], Some(3)),
                (&[], Some(0)),
                (&[], Some(0xa)),
                (&[FIND_DIR], Some(0)),
                (&[NEXT], Some(3)),
                (&[NEXT, INFO], Some(0)),
                (&[BUILD_FILE_PATHS, OPEN], Some(0)),
                (&[SET_ERROR, FINISH], Some(0)),
                (&[SET_ERROR, ABORT_AT_FINISH], None),
                (&[GET_ERROR], Some(0)),
                (&[GET_ERROR], Some(5)),
                (&[GET_ERROR, NEXT, INFO], Some(0)),
                (&[GET_ERROR, NEXT, GET_ERROR], None),
            ],
        });
    }

    fn setup_icon_sys(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        dirty_stack(c);
        let icon = pointer(r, OBJECT);
        args(c, &[[icon, 0, 0x1_0000_0000][seed as usize % 3]]);
    }

    #[test]
    fn slogin_setup_icon_sys_boundary() {
        check(Row {
            entry: 0x003f_8258,
            old: s14::f_003f8258__generated,
            table: TYPED,
            seeds: 6,
            fixture: setup_icon_sys,
            exits: &[
                (&[], Some(7)),
                (&[STORE_SET_ICON_SYS, MAP_STORE_ERROR], None),
            ],
        });
    }
}
