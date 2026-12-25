//! `slogin_2` (dirtysock): the shared-login record callbacks, state setup and public
//! create/update/load/poll entry points, native (`docs/plans/single-loop.md`, cluster n21,
//! list `list-n21-dirtysock-slogin-2`).
//!
//! The login state block (at `*(gp+0x1ad4)`), its record block and the caller's account/output
//! buffers stay in guest RAM at their game addresses and layouts; the fields are reached through
//! the named offsets below. Calls to every other function stay `call_lanes`/`call_ptr` by address
//! (same-unit and same-file functions included) so the call logs match the generated twins'.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), and stale argument lanes for callees that ignore them. Kernel
//! services: none.

use crate::abi::{arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::slogin_10::finish_checksum;
use crate::tagsunk_2::{call_through, call_wide, request_frame};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SLOGIN_FREE_ACCT_RECORD: u32 = 0x003f_7920;
const SLOGIN_FREE_PASS_RECORD: u32 = 0x003f_7958;
const SLOGIN_MAP_STORE_ERROR: u32 = 0x003f_8178;
const SLOGIN_STORE_FREE_BLOCK: u32 = 0x003f_cf00;
const SLOGIN_END_SEQUENCE: u32 = 0x003f_7bd0;
const SLOGIN_CLEAR_STEP_FUNCS: u32 = 0x003f_7d98;
const SLOGIN_INIT_STEP_FUNCS: u32 = 0x003f_7c00;
const SLOGIN_STR_COPY_N: u32 = 0x003f_7e90;
const SLOGIN_SET_ACTIVE: u32 = 0x003f_6c50;
const SLOGIN_ALLOC_STATE: u32 = 0x003f_6c70;
const SLOGIN_INIT_STORE: u32 = 0x003f_6dc8;
const SLOGIN_SHUTDOWN_STORE: u32 = 0x003f_6e70;
const SLOGIN_FREE_STATE: u32 = 0x003f_6d98;
const SLOGIN_CLEAR_ACTIVE: u32 = 0x003f_6c60;
const SLOGIN_START_OP: u32 = 0x003f_6e98;
const SLOGIN_VERIFY_ICON_CHECKSUM: u32 = 0x003f_7de0;
const SLOGIN_SETUP_ICON_SYS: u32 = 0x003f_8258;
const CRC32_GET_INTERFACE: u32 = 0x003f_b5e8;
const SLOGIN_FINISH_OP: u32 = 0x003f_7a30;
const SLOGIN_STORE_GET_BLOCK_SIZE: u32 = 0x003f_cf98;

// --- Guest data tables and callback addresses. -----------------------------------------------

/// The size of the save icon.
pub(crate) const ICON_BYTES: u64 = 0x296e;

const DATA_PAGE: u32 = 0x0049_0000;
const STEP_DONE_TABLE: u32 = DATA_PAGE + 0x70c0;
const STEP_ERROR_TABLE: u32 = DATA_PAGE + 0x70f0;
const STEP_FUNC_TABLE: u32 = DATA_PAGE + 0x7120;
const STORE_ERROR_TABLE: u32 = DATA_PAGE + 0x7150;

const CB_OP_UPDATE: u32 = 0x003f_6ee0;
const CB_STEP_UPDATE: u32 = 0x003f_6f68;
const CB_BEGIN_SEQUENCE: u32 = 0x003f_7328;
const CB_STEP_POLL: u32 = 0x003f_7708;
const CB_STEP_NOP: u32 = 0x003f_77f0;
const CB_ON_STEP_DONE: u32 = 0x003f_7218;
const CB_ON_FINAL_DONE: u32 = 0x003f_72c8;
const CB_ON_ERROR_CLOSE_DONE: u32 = 0x003f_72f8;
const CB_ON_STEP_ERROR: u32 = 0x003f_71b8;
const CB_ON_FINAL_ERROR: u32 = 0x003f_71f8;
const CB_STEP_CREATE: u32 = 0x003f_73a8;
const CB_STEP_OPEN: u32 = 0x003f_73f0;
const CB_STEP_WRITE_ACCT: u32 = 0x003f_7478;
const CB_STEP_WRITE_PASS: u32 = 0x003f_7528;
const CB_STEP_READ_ACCT: u32 = 0x003f_75d8;
const CB_STEP_READ_PASS: u32 = 0x003f_7658;
const CB_STEP_CLOSE: u32 = 0x003f_76d8;
const CB_STEP_DELETE: u32 = 0x003f_7438;

// --- Login state offsets. ----------------------------------------------------------------------

const STATE_GP: u32 = 0x1ad4;
const RECORD: u32 = 0xcc;
const OPERATION: u32 = 0xd0;
const OP_UPDATE_CALLBACK: u32 = 0xd4;
const STEP: u32 = 0xd8;
const STEP_UPDATE_CALLBACK: u32 = 0xdc;
const STEP_DONE_CALLBACK: u32 = 0xe0;
const STEP_ERROR_CALLBACK: u32 = 0xe4;
const BEGIN_SEQUENCE_CALLBACK: u32 = 0xe8;
const STEP_PHASE: u32 = 0xec;
const STEP_FUNC: u32 = 0xf0;
const STEP_POLL_FUNC: u32 = 0xf4;
const STEP_NOP_FUNC: u32 = 0xf8;
const DONE_CALLBACK: u32 = 0xfc;
const RELEASE_CALLBACK: u32 = 0x100;
const OP_ARGUMENT: u32 = 0x104;
const STEP_SAVED_BEGIN: u32 = 0x10c;
const STEP_SAVED_STEP: u32 = 0x120;
const STORE: u32 = 0x140;
const BLOCK: u32 = 0x144;

// --- Helpers. ----------------------------------------------------------------------------------

/// The shared login state block address (`*(gp+0x1ad4)`).
#[inline]
fn login_state(c: &mut Cpu) -> u32 {
    c.lw((c.g[GP][0] as u32).wrapping_add(STATE_GP)) as u32
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Little-endian 8-byte load at any byte alignment (the old `ldl`/`ldr` pair).
fn rd64(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= c.lbu(a.wrapping_add(i)) << (8 * i);
    }
    v
}

/// Little-endian 8-byte store at any byte alignment (the old `sdl`/`sdr` pair).
fn wr64(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.sb(a.wrapping_add(i), (v >> (8 * i)) & 0xff);
    }
}

/// Call `f` with the four whole 64-bit argument registers `a0`..`a3` and return its whole
/// 64-bit `v0`.
fn call_lanes(c: &mut Cpu, f: u32, lanes: [u64; 4]) -> R<u64> {
    for (i, v) in lanes.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Copy the `SLogin_SetStep` snapshot: fields 0xd8..0x104 to 0x10c..0x138.
fn copy_set_step_snapshot(c: &mut Cpu, login: u32) {
    let q0 = rd64(c, login.wrapping_add(STEP));
    let q1 = rd64(c, login.wrapping_add(STEP_DONE_CALLBACK));
    let q2 = rd64(c, login.wrapping_add(BEGIN_SEQUENCE_CALLBACK));
    let q3 = rd64(c, login.wrapping_add(STEP_FUNC));
    wr64(c, login.wrapping_add(STEP_SAVED_BEGIN), q0);
    wr64(c, login.wrapping_add(STEP_SAVED_BEGIN + 8), q1);
    wr64(c, login.wrapping_add(STEP_SAVED_BEGIN + 16), q2);
    wr64(c, login.wrapping_add(STEP_SAVED_BEGIN + 24), q3);
    let q4 = rd64(c, login.wrapping_add(STEP_NOP_FUNC));
    let w = rd32(c, login.wrapping_add(RELEASE_CALLBACK));
    wr64(c, login.wrapping_add(STEP_SAVED_BEGIN + 32), q4);
    wr32(c, login.wrapping_add(0x134), w);
}

// --- Record callbacks. -------------------------------------------------------------------------

/// `void SLogin_OnReadAcctDone()` (0x3f7840): copy the 17-byte account record from the card-store
/// block into the login record and release the block.
pub fn slogin_on_read_acct_done(c: &mut Cpu) -> R<()> {
    let login = login_state(c);
    let block = rd32(c, login.wrapping_add(BLOCK));
    let record = rd32(c, login.wrapping_add(RECORD));
    let lo = rd64(c, block);
    let hi = rd64(c, block.wrapping_add(8));
    let byte = c.lb(block.wrapping_add(0x10));
    wr64(c, record, lo);
    wr64(c, record.wrapping_add(8), hi);
    c.sb(record.wrapping_add(0x10), byte);
    call_lanes(c, SLOGIN_FREE_ACCT_RECORD, [0, 0, 0, 0])?;
    Ok(())
}

/// `void SLogin_OnReadPassDone()` (0x3f7890): copy the 17-byte password record into the login
/// record at +0x11 and release the block.
pub fn slogin_on_read_pass_done(c: &mut Cpu) -> R<()> {
    let login = login_state(c);
    let block = rd32(c, login.wrapping_add(BLOCK));
    let record = rd32(c, login.wrapping_add(RECORD));
    let lo = rd64(c, block);
    let hi = rd64(c, block.wrapping_add(8));
    let byte = c.lb(block.wrapping_add(0x10));
    wr64(c, record.wrapping_add(0x11), lo);
    wr64(c, record.wrapping_add(0x19), hi);
    c.sb(record.wrapping_add(0x21), byte);
    call_lanes(c, SLOGIN_FREE_PASS_RECORD, [0, 0, 0, 0])?;
    Ok(())
}

/// `void SLogin_OnWriteAcctDone()` (0x3f78e0): release the account record block.
pub fn slogin_on_write_acct_done(c: &mut Cpu) -> R<()> {
    call_lanes(c, SLOGIN_FREE_ACCT_RECORD, [0, 0, 0, 0])?;
    Ok(())
}

/// `void SLogin_OnWritePassDone()` (0x3f7900): release the password record block.
pub fn slogin_on_write_pass_done(c: &mut Cpu) -> R<()> {
    call_lanes(c, SLOGIN_FREE_PASS_RECORD, [0, 0, 0, 0])?;
    Ok(())
}

/// Free the login's card-store block and map the store result, shared by the account and
/// password release callbacks.
fn slogin_free_record(c: &mut Cpu) -> R<u64> {
    let login = login_state(c);
    let store = rd32(c, login.wrapping_add(STORE));
    let block = rd32(c, login.wrapping_add(BLOCK));
    let first = call_lanes(c, SLOGIN_STORE_FREE_BLOCK, [sx(block), sx(store), 0x11, 0])?;
    let mapped = call_lanes(c, SLOGIN_MAP_STORE_ERROR, [first, 0, 0, 0])?;
    Ok(mapped)
}

/// `void SLogin_FreeAcctRecord()` (0x3f7920): free the account card-store block and map result.
pub fn slogin_free_acct_record(c: &mut Cpu) -> R<u64> {
    slogin_free_record(c)
}

/// `void SLogin_FreePassRecord()` (0x3f7958): free the password card-store block and map result.
pub fn slogin_free_pass_record(c: &mut Cpu) -> R<u64> {
    slogin_free_record(c)
}

// --- Operation and step control. ---------------------------------------------------------------

/// `int SLogin_ResetForOp(int operation)` (0x3f7990): start an operation (0..3), clearing its
/// saved state and pending callbacks; returns 0 or error 0xf.
pub fn slogin_reset_for_op(c: &mut Cpu, operation: u64) -> R<u32> {
    let login1 = login_state(c);
    let valid = operation < 4;
    wr32(c, login1.wrapping_add(OPERATION), operation as u32);
    wr32(c, login1.wrapping_add(OP_ARGUMENT), operation as u32);
    let mut error: u32 = 0;
    if valid {
        wr32(c, login1.wrapping_add(OP_UPDATE_CALLBACK), CB_OP_UPDATE);
    } else {
        error = 0x0f;
    }
    let login2 = login_state(c);
    wr32(c, login2.wrapping_add(STEP), 9);
    wr32(c, login2.wrapping_add(STEP_PHASE), 4);
    wr32(
        c,
        login2.wrapping_add(BEGIN_SEQUENCE_CALLBACK),
        CB_BEGIN_SEQUENCE,
    );
    wr32(c, login2.wrapping_add(STEP_UPDATE_CALLBACK), 0);
    wr32(c, login2.wrapping_add(STEP_DONE_CALLBACK), 0);
    wr32(c, login2.wrapping_add(STEP_ERROR_CALLBACK), 0);
    let mut counter: u32 = 1;
    loop {
        let cont = (sx(counter) as u64) < 3;
        counter = counter.wrapping_add(1);
        if cont {
            if event_due(c) {
                deliver_event_here(c, 0x003f_79f0);
            }
            continue;
        }
        break;
    }
    let login3 = login_state(c);
    wr32(c, login3.wrapping_add(RELEASE_CALLBACK), 0);
    wr32(c, login3.wrapping_add(STEP_FUNC), 0);
    wr32(c, login3.wrapping_add(STEP_POLL_FUNC), 0);
    wr32(c, login3.wrapping_add(STEP_NOP_FUNC), 0);
    wr32(c, login3.wrapping_add(DONE_CALLBACK), 0);
    Ok(error)
}

/// `void SLogin_FinishOp()` (0x3f7a30): mark the active operation finished (4), clear the
/// pending op callback and end the step sequence.
pub fn slogin_finish_op(c: &mut Cpu) -> R<()> {
    let login = login_state(c);
    wr32(c, login.wrapping_add(OPERATION), 4);
    wr32(c, login.wrapping_add(BEGIN_SEQUENCE_CALLBACK), 0);
    wr32(c, login.wrapping_add(OP_UPDATE_CALLBACK), 0);
    call_lanes(c, SLOGIN_END_SEQUENCE, [0, 0, 0, 0])?;
    Ok(())
}

/// `void SLogin_SetStep(int step, int keep_snapshot)` (0x3f7a60): store the step, optionally
/// snapshot the step fields, install the done/error callbacks from the two tables, then
/// install the step functions.
pub fn slogin_set_step(c: &mut Cpu, step: u64, keep: u64) -> R<()> {
    let login1 = login_state(c);
    let keep = (keep & 0xff) as u32;
    wr32(c, login1.wrapping_add(STEP), step as u32);
    let mut error: u32 = 0;
    if keep != 0 {
        copy_set_step_snapshot(c, login1);
    }
    let login2 = login_state(c);
    let saved_step = rd32(c, login2.wrapping_add(STEP));
    if (sx(saved_step) as u64) < 9 {
        wr32(c, login2.wrapping_add(STEP_UPDATE_CALLBACK), CB_STEP_UPDATE);
    } else {
        error = 0x0d;
    }
    let login3 = login_state(c);
    if error == 0 {
        let step1 = rd32(c, login3.wrapping_add(STEP));
        if (sx(step1) as u64) < 9 {
            let target = rd32(c, STEP_DONE_TABLE.wrapping_add(step1.wrapping_mul(4)));
            match target {
                0x003f_7b2c => wr32(c, login3.wrapping_add(STEP_DONE_CALLBACK), CB_ON_STEP_DONE),
                0x003f_7b3c => wr32(c, login3.wrapping_add(STEP_DONE_CALLBACK), CB_ON_FINAL_DONE),
                0x003f_7b4c => wr32(
                    c,
                    login3.wrapping_add(STEP_DONE_CALLBACK),
                    CB_ON_ERROR_CLOSE_DONE,
                ),
                0x003f_7b5c => error = 0x0d,
                _ => {
                    c.g[A0][0] = sx(target);
                    c.g[A1][0] = sx(login3);
                    c.g[A2][0] = 0;
                    c.g[A3][0] = 0;
                    c.jump_out(target, 0x003f_7a60, 0x003f_7bcc);
                    return Err(Unwound);
                }
            }
        } else {
            error = 0x0d;
        }
        let login4 = login_state(c);
        if error == 0 {
            let step2 = rd32(c, login4.wrapping_add(STEP));
            if (sx(step2) as u64) < 9 {
                let target = rd32(c, STEP_ERROR_TABLE.wrapping_add(step2.wrapping_mul(4)));
                let callback = match target {
                    0x003f_7b94 => Some(CB_ON_STEP_ERROR),
                    0x003f_7ba0 => Some(CB_ON_FINAL_ERROR),
                    0x003f_7bac => Some(CB_ON_ERROR_CLOSE_DONE),
                    _ => None,
                };
                if let Some(callback) = callback {
                    wr32(c, login4.wrapping_add(STEP_ERROR_CALLBACK), callback);
                } else {
                    c.g[A0][0] = sx(target);
                    c.g[A1][0] = sx(login4);
                    c.g[A2][0] = 0;
                    c.g[A3][0] = 0;
                    c.jump_out(target, 0x003f_7a60, 0x003f_7bcc);
                    return Err(Unwound);
                }
            }
        }
    }
    call_lanes(c, SLOGIN_INIT_STEP_FUNCS, [0, 0, 0, 0])?;
    Ok(())
}

/// `void SLogin_EndSequence()` (0x3f7bd0): set step 10, clear the step callbacks and clear all
/// step functions.
pub fn slogin_end_sequence(c: &mut Cpu) -> R<()> {
    let login = login_state(c);
    wr32(c, login.wrapping_add(STEP), 10);
    wr32(c, login.wrapping_add(STEP_ERROR_CALLBACK), 0);
    wr32(c, login.wrapping_add(STEP_UPDATE_CALLBACK), 0);
    wr32(c, login.wrapping_add(STEP_DONE_CALLBACK), 0);
    call_lanes(c, SLOGIN_CLEAR_STEP_FUNCS, [0, 0, 0, 0])?;
    Ok(())
}

/// `int SLogin_InitStepFuncs()` (0x3f7c00): snapshot the step fields, install the per-step
/// function from the table, install the poll/nop functions, clear the release/done callbacks
/// and return 0 or error 0xd.
pub fn slogin_init_step_funcs(c: &mut Cpu) -> R<u32> {
    let login1 = login_state(c);
    wr32(c, login1.wrapping_add(STEP_PHASE), 4);
    let q0 = rd64(c, login1.wrapping_add(STEP_PHASE));
    let q1 = rd64(c, login1.wrapping_add(STEP_PHASE + 8));
    let q2 = rd64(c, login1.wrapping_add(STEP_PHASE + 16));
    wr64(c, login1.wrapping_add(STEP_SAVED_STEP), q0);
    wr64(c, login1.wrapping_add(STEP_SAVED_STEP + 8), q1);
    wr64(c, login1.wrapping_add(STEP_SAVED_STEP + 16), q2);
    let mut counter: u32 = 1;
    loop {
        let cont = (sx(counter) as u64) < 3;
        counter = counter.wrapping_add(1);
        if cont {
            if event_due(c) {
                deliver_event_here(c, 0x003f_7c48);
            }
            continue;
        }
        break;
    }
    let login2 = login_state(c);
    let step1 = rd32(c, login2.wrapping_add(STEP));
    let mut error: u32 = 0;
    if (sx(step1) as u64) < 9 {
        let target = rd32(c, STEP_FUNC_TABLE.wrapping_add(step1.wrapping_mul(4)));
        let callback = match target {
            0x003f_7c90 => Some(CB_STEP_CREATE),
            0x003f_7ca4 => Some(CB_STEP_OPEN),
            0x003f_7cb8 => Some(CB_STEP_WRITE_ACCT),
            0x003f_7ccc => Some(CB_STEP_WRITE_PASS),
            0x003f_7ce0 => Some(CB_STEP_READ_ACCT),
            0x003f_7cf4 => Some(CB_STEP_READ_PASS),
            0x003f_7d08 => Some(CB_STEP_CLOSE),
            0x003f_7d1c => Some(CB_STEP_DELETE),
            _ => None,
        };
        if let Some(callback) = callback {
            let login_store = login_state(c);
            wr32(c, login_store.wrapping_add(STEP_FUNC), callback);
        } else {
            c.g[A0][0] = sx(target);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.jump_out(target, 0x003f_7c00, 0x003f_7d98);
            return Err(Unwound);
        }
    } else {
        error = 0x0d;
    }
    let mut login_v = login_state(c);
    if error == 0 {
        let step2 = rd32(c, login_v.wrapping_add(STEP));
        if (sx(step2) as u64) < 9 {
            wr32(c, login_v.wrapping_add(STEP_POLL_FUNC), CB_STEP_POLL);
        } else {
            error = 0x0d;
        }
        login_v = login_state(c);
        if error == 0 {
            let step3 = rd32(c, login_v.wrapping_add(STEP));
            if (sx(step3) as u64) < 9 {
                wr32(c, login_v.wrapping_add(STEP_NOP_FUNC), CB_STEP_NOP);
            } else {
                error = 0x0d;
            }
            login_v = login_state(c);
        }
    }
    wr32(c, login_v.wrapping_add(RELEASE_CALLBACK), 0);
    wr32(c, login_v.wrapping_add(DONE_CALLBACK), 0);
    Ok(error)
}

/// `void SLogin_ClearStepFuncs()` (0x3f7d98): set step phase 5, clear the three step callbacks
/// and pending completion handlers; returns 0.
pub fn slogin_clear_step_funcs(c: &mut Cpu) -> R<u32> {
    let login1 = login_state(c);
    wr32(c, login1.wrapping_add(STEP_PHASE), 5);
    let mut address = login1.wrapping_add(STEP_FUNC);
    let mut count: u32 = 0;
    loop {
        wr32(c, address, 0);
        count = count.wrapping_add(1);
        let cont = (sx(count) as u64) < 3;
        address = address.wrapping_add(4);
        if cont {
            if event_due(c) {
                deliver_event_here(c, 0x003f_7db0);
            }
            continue;
        }
        break;
    }
    let login2 = login_state(c);
    wr32(c, login2.wrapping_add(RELEASE_CALLBACK), 0);
    wr32(c, login2.wrapping_add(DONE_CALLBACK), 0);
    Ok(0)
}

// --- Strings and lifecycle. --------------------------------------------------------------------

/// `char* SLogin_StrCopyN(char* dst, const char* src, int n)` (0x3f7e90): bounded, NUL-terminated
/// copy; returns `dst` (and copies nothing for null pointers/zero count/self copy).
pub fn slogin_str_copy_n(c: &mut Cpu, dst: u64, src: u64, count: u64) -> R<u64> {
    if src == 0 || dst == 0 || count == 0 || src == dst {
        return Ok(dst);
    }
    let mut source = src;
    let mut dest = dst;
    let mut left = count;
    loop {
        left = sx((left as u32).wrapping_sub(1)) as u64;
        if left == 0 {
            c.sb(dest as u32, 0);
            break;
        }
        let byte = c.lbu(source as u32) as u32;
        source = sx((source as u32).wrapping_add(1)) as u64;
        c.sb(dest as u32, byte as u64);
        dest = sx((dest as u32).wrapping_add(1)) as u64;
        if byte == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x003f_7eb0);
        }
    }
    Ok(dst)
}

/// `int SLogin_Init(void* arg)` (0x3f7ee0): mark the login active, allocate its state and start
/// the record store; returns `SLogin_InitStore`'s result through `v0`.
pub fn slogin_init(c: &mut Cpu, arg: u64) -> R<()> {
    call_lanes(c, SLOGIN_SET_ACTIVE, [arg, 0, 0, 0])?;
    call_lanes(c, SLOGIN_ALLOC_STATE, [arg, 0, 0, 0])?;
    call_lanes(c, SLOGIN_INIT_STORE, [0, 0, 0, 0])?;
    Ok(())
}

/// `void SLogin_Shutdown()` (0x3f7f18): close the store, free the state and clear the active
/// flag.
pub fn slogin_shutdown(c: &mut Cpu) -> R<()> {
    call_lanes(c, SLOGIN_SHUTDOWN_STORE, [0, 0, 0, 0])?;
    call_lanes(c, SLOGIN_FREE_STATE, [0, 0, 0, 0])?;
    call_lanes(c, SLOGIN_CLEAR_ACTIVE, [0, 0, 0, 0])?;
    Ok(())
}

/// `int SLogin_VerifyIconChecksum(const void* icon)` (0x003f7de0): whether the save icon is the
/// game's own: 0, 0x15 for another one, 0x18 when the checksum fails.
pub fn slogin_verify_icon_checksum(c: &mut Cpu, icon: u64) -> R<u64> {
    const FRAME: u32 = 0x50;
    const RESET: u32 = 0xc;
    const UPDATE: u32 = 0x10;
    const FINISH: u32 = 0x14;
    const ICON_CHECKSUM: u32 = 0x0836_c71d;
    const WRONG_ICON: u64 = 0x15;
    const CHECKSUM_FAILED: u64 = 0x18;
    request_frame(c, FRAME, |c, sp| {
        let iface = call_wide(c, CRC32_GET_INTERFACE, [])? as u32;
        let reset = c.lw(iface.wrapping_add(RESET));
        if call_through(c, reset, [])? != 0 {
            return Ok(CHECKSUM_FAILED);
        }
        let update = c.lw(iface.wrapping_add(UPDATE));
        if call_through(c, update, [icon, ICON_BYTES])? != 0 {
            return Ok(CHECKSUM_FAILED);
        }
        let finish = c.lw(iface.wrapping_add(FINISH));
        let Ok(digest) = finish_checksum(c, finish, sp)? else {
            return Ok(CHECKSUM_FAILED);
        };
        let checksum = rd32(c, digest.wrapping_add(4));
        let same = rd32(c, checksum) == ICON_CHECKSUM;
        Ok(if same { 0 } else { WRONG_ICON })
    })
}

/// `int SLogin_Create(const void* icon, const char* account_and_password)` (0x3f7f48): copy the
/// fixed 17-byte account/password fields when either pointer is given, validate and set up the
/// icon, then start creating the account record; returns the first error.
pub fn slogin_create(c: &mut Cpu, icon: u64, fields: u64) -> R<u64> {
    let copy_fields = icon != 0 || fields != 0;
    let mut result: u64 = if copy_fields { 0 } else { 7 };
    if copy_fields {
        let login1 = login_state(c);
        call_lanes(
            c,
            SLOGIN_STR_COPY_N,
            [sx(login1.wrapping_add(0xa8)), fields, 0x11, 0],
        )?;
        let login2 = login_state(c);
        let second_src = sx((fields as u32).wrapping_add(0x11));
        call_lanes(
            c,
            SLOGIN_STR_COPY_N,
            [sx(login2.wrapping_add(0xb9)), second_src, 0x11, 0],
        )?;
    }
    if result == 0 {
        result = call_lanes(c, SLOGIN_VERIFY_ICON_CHECKSUM, [icon, 0, 0, 0])?;
        if result == 0 {
            result = call_lanes(c, SLOGIN_SETUP_ICON_SYS, [icon, 0, 0, 0])?;
            if result == 0 {
                result = call_lanes(c, SLOGIN_START_OP, [0, 0, 0, 0])?;
            }
        }
    }
    Ok(result)
}

/// `int SLogin_Load(void* account)` (0x3f8000): save the account record pointer and begin the
/// load operation (2); returns 7 for a null pointer, else the start result.
pub fn slogin_load(c: &mut Cpu, account: u64) -> R<u64> {
    if account == 0 {
        return Ok(7);
    }
    let login = login_state(c);
    wr32(c, login.wrapping_add(RECORD), account as u32);
    call_lanes(c, SLOGIN_START_OP, [2, 0, 0, 0])
}

/// `int SLogin_Update(const char* account_and_password)` (0x3f8048): copy the fixed 17-byte
/// fields and begin the update operation (1); returns 7 when null, else the start result.
pub fn slogin_update(c: &mut Cpu, fields: u64) -> R<u64> {
    if fields == 0 {
        return Ok(7);
    }
    let login1 = login_state(c);
    call_lanes(
        c,
        SLOGIN_STR_COPY_N,
        [sx(login1.wrapping_add(0xa8)), fields, 0x11, 0],
    )?;
    let login2 = login_state(c);
    let second_src = sx((fields as u32).wrapping_add(0x11));
    call_lanes(
        c,
        SLOGIN_STR_COPY_N,
        [sx(login2.wrapping_add(0xb9)), second_src, 0x11, 0],
    )?;
    call_lanes(c, SLOGIN_START_OP, [1, 0, 0, 0])
}

/// `int SLogin_Delete()` (0x3f80c0): begin the delete operation (3); returns the start result.
pub fn slogin_delete(c: &mut Cpu) -> R<u64> {
    call_lanes(c, SLOGIN_START_OP, [3, 0, 0, 0])
}

/// `int SLogin_Poll(int* out_state)` (0x3f80e0): clear the caller's state word, run the current
/// step callback and finish the operation when the step reports completion; returns 7 for a
/// null pointer or the callback's status.
pub fn slogin_poll(c: &mut Cpu, out_state: u64) -> R<u64> {
    if out_state == 0 {
        return Ok(7);
    }
    let out = out_state as u32;
    wr32(c, out, 0);
    let login = login_state(c);
    if rd32(c, login.wrapping_add(OPERATION)) == 4 {
        return Ok(0);
    }
    let callback = rd32(c, login.wrapping_add(OP_UPDATE_CALLBACK));
    let result = call_lanes(c, callback, [out_state, 0, 0, 0])?;
    if result != 0 {
        call_lanes(c, SLOGIN_FINISH_OP, [0, 0, 0, 0])?;
        return Ok(result);
    }
    let state_value = rd32(c, out);
    if state_value != 2 {
        return Ok(0);
    }
    call_lanes(c, SLOGIN_FINISH_OP, [0, 0, 0, 0])?;
    wr32(c, out, state_value);
    Ok(0)
}

/// `int SLogin_MapStoreError(int store_error)` (0x3f8178): translate a store error code through
/// the game's dispatch table; out of range maps to 0x18.
pub fn slogin_map_store_error(c: &mut Cpu, store_error: u64) -> R<u32> {
    if store_error >= 0x73 {
        return Ok(0x18);
    }
    let index = store_error as u32;
    let target = rd32(c, STORE_ERROR_TABLE.wrapping_add(index.wrapping_mul(4)));
    let result = match target {
        0x003f_819c => 0,
        0x003f_81a4 => 1,
        0x003f_81ac => 2,
        0x003f_81b4 => 3,
        0x003f_81bc => 4,
        0x003f_81c4 => 5,
        0x003f_81cc => 6,
        0x003f_81d4 => 0x13,
        0x003f_81dc => 0x14,
        0x003f_81e4 => 7,
        0x003f_81ec => 0x0b,
        0x003f_81f4 => 0x18,
        _ => {
            c.g[A0][0] = sx(target);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.jump_out(target, 0x003f_8178, 0x003f_81fc);
            return Err(Unwound);
        }
    };
    Ok(result)
}

/// `int SLogin_GetRecordAllocSize(int* out)` (0x3f8230): ask the store for the record block
/// size of block type 0x22; returns 0.
pub fn slogin_get_record_alloc_size(c: &mut Cpu, out: u64) -> R<u32> {
    call_lanes(c, SLOGIN_STORE_GET_BLOCK_SIZE, [0x22, out, 0, 0])?;
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_slogin_on_read_acct_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_read_acct_done(c);
    done_void(c, ra, r);
}

fn a_slogin_on_read_pass_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_read_pass_done(c);
    done_void(c, ra, r);
}

fn a_slogin_on_write_acct_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_write_acct_done(c);
    done_void(c, ra, r);
}

fn a_slogin_on_write_pass_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_write_pass_done(c);
    done_void(c, ra, r);
}

fn a_slogin_free_acct_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_free_acct_record(c);
    done_u64(c, ra, r);
}

fn a_slogin_free_pass_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_free_pass_record(c);
    done_u64(c, ra, r);
}

fn a_slogin_reset_for_op(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_reset_for_op(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_slogin_finish_op(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_finish_op(c);
    done_void(c, ra, r);
}

fn a_slogin_set_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_set_step(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_slogin_end_sequence(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_end_sequence(c);
    done_void(c, ra, r);
}

fn a_slogin_init_step_funcs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_init_step_funcs(c);
    done_u32(c, ra, r);
}

fn a_slogin_clear_step_funcs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_clear_step_funcs(c);
    done_u32(c, ra, r);
}

fn a_slogin_str_copy_n(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_str_copy_n(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_init(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_slogin_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_shutdown(c);
    done_void(c, ra, r);
}

fn a_slogin_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_create(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_slogin_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_load(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_slogin_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_update(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_slogin_delete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_delete(c);
    done_u64(c, ra, r);
}

fn a_slogin_poll(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_poll(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_slogin_map_store_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_map_store_error(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_slogin_get_record_alloc_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_get_record_alloc_size(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_slogin_verify_icon_checksum(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_verify_icon_checksum(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003f_7840,
        a_slogin_on_read_acct_done,
        "SLogin_OnReadAcctDone",
    ),
    (
        0x003f_7890,
        a_slogin_on_read_pass_done,
        "SLogin_OnReadPassDone",
    ),
    (
        0x003f_78e0,
        a_slogin_on_write_acct_done,
        "SLogin_OnWriteAcctDone",
    ),
    (
        0x003f_7900,
        a_slogin_on_write_pass_done,
        "SLogin_OnWritePassDone",
    ),
    (
        0x003f_7920,
        a_slogin_free_acct_record,
        "SLogin_FreeAcctRecord",
    ),
    (
        0x003f_7958,
        a_slogin_free_pass_record,
        "SLogin_FreePassRecord",
    ),
    (0x003f_7990, a_slogin_reset_for_op, "SLogin_ResetForOp"),
    (0x003f_7a30, a_slogin_finish_op, "SLogin_FinishOp"),
    (0x003f_7a60, a_slogin_set_step, "SLogin_SetStep"),
    (0x003f_7bd0, a_slogin_end_sequence, "SLogin_EndSequence"),
    (
        0x003f_7c00,
        a_slogin_init_step_funcs,
        "SLogin_InitStepFuncs",
    ),
    (
        0x003f_7d98,
        a_slogin_clear_step_funcs,
        "SLogin_ClearStepFuncs",
    ),
    (
        0x003f_7de0,
        a_slogin_verify_icon_checksum,
        "SLogin_VerifyIconChecksum",
    ),
    (0x003f_7e90, a_slogin_str_copy_n, "SLogin_StrCopyN"),
    (0x003f_7ee0, a_slogin_init, "SLogin_Init"),
    (0x003f_7f18, a_slogin_shutdown, "SLogin_Shutdown"),
    (0x003f_7f48, a_slogin_create, "SLogin_Create"),
    (0x003f_8000, a_slogin_load, "SLogin_Load"),
    (0x003f_8048, a_slogin_update, "SLogin_Update"),
    (0x003f_80c0, a_slogin_delete, "SLogin_Delete"),
    (0x003f_80e0, a_slogin_poll, "SLogin_Poll"),
    (
        0x003f_8178,
        a_slogin_map_store_error,
        "SLogin_MapStoreError",
    ),
    (
        0x003f_8230,
        a_slogin_get_record_alloc_size,
        "SLogin_GetRecordAllocSize",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `slogin_2`).
    const GATE: u32 = DATA + 0x28a0;
    const MAGIC: u32 = 0x5e21_001b;

    const RESULT: u32 = DATA + 0x10f00;

    // Script/answer cells: DATA + 0x10000 .. 0x10200.
    const RET_FREEACCT: u32 = DATA + 0x10000;
    const RET_FREEPASS: u32 = DATA + 0x10004;
    const RET_FREEBLOCK: u32 = DATA + 0x10008;
    const RET_MAP: u32 = DATA + 0x1000c;
    const RET_ENDSEQ: u32 = DATA + 0x10010;
    const RET_CLEAR: u32 = DATA + 0x10014;
    const RET_INITSTEP: u32 = DATA + 0x10018;
    const RET_STRCOPY: u32 = DATA + 0x1001c;
    const RET_SETACTIVE: u32 = DATA + 0x10020;
    const RET_ALLOC: u32 = DATA + 0x10024;
    const RET_INITSTORE: u32 = DATA + 0x10028;
    const RET_SHUTDOWNSTORE: u32 = DATA + 0x1002c;
    const RET_FREESTATE: u32 = DATA + 0x10030;
    const RET_CLEARACTIVE: u32 = DATA + 0x10034;
    const RET_STARTOP: u32 = DATA + 0x10038;
    const RET_VERIFY: u32 = DATA + 0x1003c;
    const RET_SETUP: u32 = DATA + 0x10040;
    const RET_FINISH: u32 = DATA + 0x10044;
    const RET_CALLBACK: u32 = DATA + 0x10048;
    const CB_MODE: u32 = DATA + 0x1004c;
    const RET_GETBLOCK: u32 = DATA + 0x10050;

    // Fixture objects: DATA + 0x20000 .. 0x30000.
    const STATE: u32 = DATA + 0x20000;
    const BLOCK_AT: u32 = DATA + 0x21000;
    const RECORD_AT: u32 = DATA + 0x22000;
    const STORE_AT: u32 = DATA + 0x23000;
    const FIELDS: u32 = DATA + 0x24000;
    const ICON: u32 = DATA + 0x25000;
    const OUT: u32 = DATA + 0x26000;
    const STR_DST: u32 = DATA + 0x27000;
    const STR_SRC: u32 = DATA + 0x28000;

    /// A real function the fixture patches into a dispatch table to drive the generated twins'
    /// unknown-target `jump_out` branches (its body ignores its incoming argument lanes).
    const UNKNOWN_TARGET: u32 = 0x003f_7840;

    fn reset_script(c: &mut Cpu) {
        for i in 0..0x60u32 / 4 {
            c.bus.write32(DATA + 0x10000 + 4 * i, 0);
        }
    }

    fn setup_common(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        reset_script(c);
        arm(c);
        r
    }

    fn login_fixture(c: &mut Cpu, r: &mut Rng) -> u32 {
        fill(c, r, STATE, 0x160 / 4);
        c.bus.write32(GAME_GP + super::STATE_GP, STATE);
        STATE
    }

    fn set_cell(c: &mut Cpu, cell: u32, value: u32) {
        c.bus.write32(cell, value);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! cell_fake {
        ($name:ident, $gen:path, $cell:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let v = c.bus.read32($cell);
                c.g[V0][0] = sx(v);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    cell_fake!(
        fake_003f7920,
        ssx3_ee::s14::f_003f7920__generated,
        RET_FREEACCT
    );
    cell_fake!(
        fake_003f7958,
        ssx3_ee::s14::f_003f7958__generated,
        RET_FREEPASS
    );
    cell_fake!(
        fake_003fcf00,
        ssx3_ee::s15::f_003fcf00__generated,
        RET_FREEBLOCK
    );
    cell_fake!(fake_003f8178, ssx3_ee::s14::f_003f8178__generated, RET_MAP);
    cell_fake!(
        fake_003f7bd0,
        ssx3_ee::s14::f_003f7bd0__generated,
        RET_ENDSEQ
    );
    cell_fake!(
        fake_003f7c00,
        ssx3_ee::s14::f_003f7c00__generated,
        RET_INITSTEP
    );
    cell_fake!(
        fake_003f7d98,
        ssx3_ee::s14::f_003f7d98__generated,
        RET_CLEAR
    );
    cell_fake!(
        fake_003f7e90,
        ssx3_ee::s14::f_003f7e90__generated,
        RET_STRCOPY
    );
    cell_fake!(
        fake_003f6c50,
        ssx3_ee::s14::f_003f6c50__generated,
        RET_SETACTIVE
    );
    cell_fake!(
        fake_003f6c70,
        ssx3_ee::s14::f_003f6c70__generated,
        RET_ALLOC
    );
    cell_fake!(
        fake_003f6dc8,
        ssx3_ee::s14::f_003f6dc8__generated,
        RET_INITSTORE
    );
    cell_fake!(
        fake_003f6e70,
        ssx3_ee::s14::f_003f6e70__generated,
        RET_SHUTDOWNSTORE
    );
    cell_fake!(
        fake_003f6d98,
        ssx3_ee::s14::f_003f6d98__generated,
        RET_FREESTATE
    );
    cell_fake!(
        fake_003f6c60,
        ssx3_ee::s14::f_003f6c60__generated,
        RET_CLEARACTIVE
    );
    cell_fake!(
        fake_003f6e98,
        ssx3_ee::s14::f_003f6e98__generated,
        RET_STARTOP
    );
    cell_fake!(
        fake_003f7de0,
        ssx3_ee::s14::f_003f7de0__generated,
        RET_VERIFY
    );
    cell_fake!(
        fake_003f8258,
        ssx3_ee::s14::f_003f8258__generated,
        RET_SETUP
    );
    cell_fake!(
        fake_003f7a30,
        ssx3_ee::s14::f_003f7a30__generated,
        RET_FINISH
    );

    /// The poll callback (`SLogin_OpUpdate`): mode 1 writes 2 into the caller's state word and
    /// returns 0; mode 2 returns the scripted error; otherwise returns 0 untouched.
    fn fake_003f6ee0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_003f6ee0),
                ssx3_ee::s14::f_003f6ee0__generated,
            );
        }
        let result = match c.bus.read32(CB_MODE) {
            1 => {
                let out = c.g[A0][0] as u32;
                c.sw(out, 2);
                0
            }
            2 => c.bus.read32(RET_CALLBACK),
            _ => 0,
        };
        c.g[V0][0] = sx(result);
        c.pc = c.g[RA][0] as u32;
    }

    /// The store block-size query: null out-pointer answers 4, otherwise writes the scripted
    /// size through the pointer and answers 0.
    fn fake_003fcf98(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_003fcf98),
                ssx3_ee::s15::f_003fcf98__generated,
            );
        }
        let out = c.g[A1][0];
        let result = if out == 0 {
            4
        } else {
            let value = c.bus.read32(RET_GETBLOCK);
            c.sw(out as u32, value as u64);
            0
        };
        c.g[V0][0] = sx(result);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F7920),
                fake_003f7920,
                prev_cell(fake_003f7920),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F7958),
                fake_003f7958,
                prev_cell(fake_003f7958),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FCF00),
                fake_003fcf00,
                prev_cell(fake_003fcf00),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F8178),
                fake_003f8178,
                prev_cell(fake_003f8178),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F7BD0),
                fake_003f7bd0,
                prev_cell(fake_003f7bd0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F7C00),
                fake_003f7c00,
                prev_cell(fake_003f7c00),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F7D98),
                fake_003f7d98,
                prev_cell(fake_003f7d98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F7E90),
                fake_003f7e90,
                prev_cell(fake_003f7e90),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6C50),
                fake_003f6c50,
                prev_cell(fake_003f6c50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6C70),
                fake_003f6c70,
                prev_cell(fake_003f6c70),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6DC8),
                fake_003f6dc8,
                prev_cell(fake_003f6dc8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6E70),
                fake_003f6e70,
                prev_cell(fake_003f6e70),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6D98),
                fake_003f6d98,
                prev_cell(fake_003f6d98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6C60),
                fake_003f6c60,
                prev_cell(fake_003f6c60),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6E98),
                fake_003f6e98,
                prev_cell(fake_003f6e98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F7DE0),
                fake_003f7de0,
                prev_cell(fake_003f7de0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F8258),
                fake_003f8258,
                prev_cell(fake_003f8258),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F7A30),
                fake_003f7a30,
                prev_cell(fake_003f7a30),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6EE0),
                fake_003f6ee0,
                prev_cell(fake_003f6ee0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FCF98),
                fake_003fcf98,
                prev_cell(fake_003fcf98),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Result wrappers. ----------------------------------------------------------------------

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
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

    result_pair!(
        old_on_read_acct_done,
        new_on_read_acct_done,
        ssx3_ee::s14::f_003f7840__generated,
        a_slogin_on_read_acct_done
    );
    result_pair!(
        old_on_read_pass_done,
        new_on_read_pass_done,
        ssx3_ee::s14::f_003f7890__generated,
        a_slogin_on_read_pass_done
    );
    result_pair!(
        old_on_write_acct_done,
        new_on_write_acct_done,
        ssx3_ee::s14::f_003f78e0__generated,
        a_slogin_on_write_acct_done
    );
    result_pair!(
        old_on_write_pass_done,
        new_on_write_pass_done,
        ssx3_ee::s14::f_003f7900__generated,
        a_slogin_on_write_pass_done
    );
    result_pair!(
        old_free_acct_record,
        new_free_acct_record,
        ssx3_ee::s14::f_003f7920__generated,
        a_slogin_free_acct_record
    );
    result_pair!(
        old_free_pass_record,
        new_free_pass_record,
        ssx3_ee::s14::f_003f7958__generated,
        a_slogin_free_pass_record
    );
    result_pair!(
        old_reset_for_op,
        new_reset_for_op,
        ssx3_ee::s14::f_003f7990__generated,
        a_slogin_reset_for_op
    );
    result_pair!(
        old_finish_op,
        new_finish_op,
        ssx3_ee::s14::f_003f7a30__generated,
        a_slogin_finish_op
    );
    result_pair!(
        old_set_step,
        new_set_step,
        ssx3_ee::s14::f_003f7a60__generated,
        a_slogin_set_step
    );
    result_pair!(
        old_end_sequence,
        new_end_sequence,
        ssx3_ee::s14::f_003f7bd0__generated,
        a_slogin_end_sequence
    );
    result_pair!(
        old_init_step_funcs,
        new_init_step_funcs,
        ssx3_ee::s14::f_003f7c00__generated,
        a_slogin_init_step_funcs
    );
    result_pair!(
        old_clear_step_funcs,
        new_clear_step_funcs,
        ssx3_ee::s14::f_003f7d98__generated,
        a_slogin_clear_step_funcs
    );
    result_pair!(
        old_str_copy_n,
        new_str_copy_n,
        ssx3_ee::s14::f_003f7e90__generated,
        a_slogin_str_copy_n
    );
    result_pair!(
        old_init,
        new_init,
        ssx3_ee::s14::f_003f7ee0__generated,
        a_slogin_init
    );
    result_pair!(
        old_shutdown,
        new_shutdown,
        ssx3_ee::s14::f_003f7f18__generated,
        a_slogin_shutdown
    );
    result_pair!(
        old_create,
        new_create,
        ssx3_ee::s14::f_003f7f48__generated,
        a_slogin_create
    );
    result_pair!(
        old_load,
        new_load,
        ssx3_ee::s14::f_003f8000__generated,
        a_slogin_load
    );
    result_pair!(
        old_update,
        new_update,
        ssx3_ee::s14::f_003f8048__generated,
        a_slogin_update
    );
    result_pair!(
        old_delete,
        new_delete,
        ssx3_ee::s14::f_003f80c0__generated,
        a_slogin_delete
    );
    result_pair!(
        old_poll,
        new_poll,
        ssx3_ee::s14::f_003f80e0__generated,
        a_slogin_poll
    );
    result_pair!(
        old_map_store_error,
        new_map_store_error,
        ssx3_ee::s14::f_003f8178__generated,
        a_slogin_map_store_error
    );
    result_pair!(
        old_get_record_alloc_size,
        new_get_record_alloc_size,
        ssx3_ee::s14::f_003f8230__generated,
        a_slogin_get_record_alloc_size
    );

    // --- Boundary tests. -----------------------------------------------------------------------

    // Branches: state/block/record loads, the two 8-byte reads and byte read from the block, the
    // two 8-byte stores + byte store into the record, then FreeAcctRecord (gated fake, three
    // scripted answers); result is the callee's answer.
    #[test]
    fn slogin_on_read_acct_done_boundary() {
        fakes::boundary(
            old_on_read_acct_done,
            new_on_read_acct_done,
            36,
            &|c, seed| {
                let mut r = setup_common(c, seed, 0x003f_7840);
                let login = login_fixture(c, &mut r);
                fill(c, &mut r, BLOCK_AT, 0x40 / 4);
                fill(c, &mut r, RECORD_AT, 0x40 / 4);
                c.bus.write32(login + BLOCK, BLOCK_AT);
                c.bus.write32(login + RECORD, RECORD_AT);
                set_cell(c, RET_FREEACCT, [0, 0x15, 0xffff_ff80][(seed % 3) as usize]);
                c.g[A0][0] = sx(0x1234_5678);
                c.g[A1][0] = sx(0x2345_6789);
            },
        );
    }

    // Branches: as OnReadAcctDone, with the password record copied unaligned at record+0x11
    // (+0x19, byte +0x21) and FreePassRecord called instead.
    #[test]
    fn slogin_on_read_pass_done_boundary() {
        fakes::boundary(
            old_on_read_pass_done,
            new_on_read_pass_done,
            36,
            &|c, seed| {
                let mut r = setup_common(c, seed, 0x003f_7890);
                let login = login_fixture(c, &mut r);
                fill(c, &mut r, BLOCK_AT, 0x40 / 4);
                fill(c, &mut r, RECORD_AT, 0x40 / 4);
                c.bus.write32(login + BLOCK, BLOCK_AT);
                c.bus.write32(login + RECORD, RECORD_AT);
                set_cell(c, RET_FREEPASS, [0, 0x15, 0xffff_ff80][(seed % 3) as usize]);
                c.g[A0][0] = sx(0x1234_5678);
                c.g[A1][0] = sx(0x2345_6789);
            },
        );
    }

    // Branches: the single FreeAcctRecord call with null arguments; result is its answer.
    #[test]
    fn slogin_on_write_acct_done_boundary() {
        fakes::boundary(
            old_on_write_acct_done,
            new_on_write_acct_done,
            24,
            &|c, seed| {
                let _r = setup_common(c, seed, 0x003f_78e0);
                set_cell(c, RET_FREEACCT, [0, 0x15, 0x18][(seed % 3) as usize]);
            },
        );
    }

    // Branches: the single FreePassRecord call with null arguments; result is its answer.
    #[test]
    fn slogin_on_write_pass_done_boundary() {
        fakes::boundary(
            old_on_write_pass_done,
            new_on_write_pass_done,
            24,
            &|c, seed| {
                let _r = setup_common(c, seed, 0x003f_7900);
                set_cell(c, RET_FREEPASS, [0, 0x15, 0x18][(seed % 3) as usize]);
            },
        );
    }

    // Branches: state store/block loads, FreeBlock with its four argument lanes (scripted
    // answers including zero and a non-canonical high word), the full v0 forwarded to the gated
    // MapStoreError, and the mapped result returned.
    #[test]
    fn slogin_free_acct_record_boundary() {
        fakes::boundary(
            old_free_acct_record,
            new_free_acct_record,
            40,
            &|c, seed| {
                let mut r = setup_common(c, seed, 0x003f_7920);
                let login = login_fixture(c, &mut r);
                c.bus.write32(login + STORE, STORE_AT);
                c.bus.write32(login + BLOCK, BLOCK_AT);
                set_cell(
                    c,
                    RET_FREEBLOCK,
                    [0, 1, 0x11, 0xffff_ff80][(seed % 4) as usize],
                );
                set_cell(c, RET_MAP, seed % 5);
                c.g[A0][0] = sx(0x1111_2222);
            },
        );
    }

    // Branches: as FreeAcctRecord with the password callback path (the callee twin shares the
    // same store/block fields).
    #[test]
    fn slogin_free_pass_record_boundary() {
        fakes::boundary(
            old_free_pass_record,
            new_free_pass_record,
            40,
            &|c, seed| {
                let mut r = setup_common(c, seed, 0x003f_7958);
                let login = login_fixture(c, &mut r);
                c.bus.write32(login + STORE, STORE_AT);
                c.bus.write32(login + BLOCK, BLOCK_AT);
                set_cell(
                    c,
                    RET_FREEBLOCK,
                    [0, 1, 0x11, 0xffff_ff80][(seed % 4) as usize],
                );
                set_cell(c, RET_MAP, seed % 5);
                c.g[A0][0] = sx(0x1111_2222);
            },
        );
    }

    // Leaf (no guest calls). Branches: operation 0..3 (valid: writes +0xd4 callback), 4 and
    // full-64-bit non-canonical values (invalid: error 0xf, no +0xd4 write); the two-iteration
    // counter loop; the state snapshot stores and the five cleared callback words; result 0/0xf.
    #[test]
    fn slogin_reset_for_op_boundary() {
        fakes::boundary_mapped(
            old_reset_for_op,
            new_reset_for_op,
            64,
            &|c, seed| {
                let mut r = setup_common(c, seed, 0x003f_7990);
                let _ = login_fixture(c, &mut r);
                c.g[A0][0] = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => u64::MAX,
                    6 => 1u64 << 32,
                    _ => 0xffff_ffff_0000_0002,
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the three state stores (+0xd0, +0xe8, +0xd4) and the EndSequence call; result is
    // EndSequence's scripted answer.
    #[test]
    fn slogin_finish_op_boundary() {
        fakes::boundary(old_finish_op, new_finish_op, 24, &|c, seed| {
            let mut r = setup_common(c, seed, 0x003f_7a30);
            let _ = login_fixture(c, &mut r);
            set_cell(c, RET_ENDSEQ, [0, 1, 0x13][(seed % 3) as usize]);
        });
    }

    // Branches: keep flag 0/1/0x100/0x1ff (low-byte mask, snapshot copy of 0xd8..0x104), step
    // 0..10 (invalid 9/10 -> error 0xd; valid -> +0xdc store), table targets 0x3f7b2c/3c/4c/5c
    // and unknown targets in both tables via fixture patches (jump_out hook), second table
    // targets 0x3f7b94/a0/ac, error skipping the table dispatches, and the InitStepFuncs call.
    #[test]
    fn slogin_set_step_boundary() {
        fakes::boundary(old_set_step, new_set_step, 264, &|c, seed| {
            elf_image(c);
            let mut r = setup_common(c, seed, 0x003f_7a60);
            let _login = login_fixture(c, &mut r);
            let variant = (seed / 44) % 6;
            let keep = [0u64, 1, 0x100, 0x1ff][((seed / 11) % 4) as usize];
            let step = if matches!(variant, 1 | 2 | 3) {
                seed % 9
            } else {
                seed % 11
            };
            let a0 = if seed % 17 == 0 {
                step as u64 | (1u64 << 32)
            } else {
                step as u64
            };
            let a1 = keep | if seed % 23 == 0 { 1u64 << 32 } else { 0 };
            c.g[A0][0] = a0;
            c.g[A1][0] = a1;
            match variant {
                1 => c.bus.write32(STEP_DONE_TABLE + 4 * step, 0x003f_7b5c),
                2 => c.bus.write32(STEP_DONE_TABLE + 4 * step, UNKNOWN_TARGET),
                3 => c.bus.write32(STEP_ERROR_TABLE + 4 * step, UNKNOWN_TARGET),
                _ => {}
            }
            set_cell(c, RET_INITSTEP, [0, 0x0d, 0xffff_fffe][(seed % 3) as usize]);
        });
    }

    // Branches: state load, the four zeroed step callbacks (+0xe4, +0xdc, +0xe0) and step 10
    // store at +0xd8, then ClearStepFuncs (gated fake); result is its scripted answer.
    #[test]
    fn slogin_end_sequence_boundary() {
        fakes::boundary(old_end_sequence, new_end_sequence, 24, &|c, seed| {
            let mut r = setup_common(c, seed, 0x003f_7bd0);
            let _ = login_fixture(c, &mut r);
            set_cell(c, RET_CLEAR, [0, 1, 0x13][(seed % 3) as usize]);
        });
    }

    // Leaf except the unknown-table jump_out. Branches: the 24-byte snapshot at +0xec..+0x104
    // to +0x120..+0x138; the two-iteration event-check loop; step 0..10 (valid table targets all
    // eight, invalid 9/10 -> error 0xd); patched unknown table target -> jump_out; poll/nop
    // checks writing +0xf4/+0xf8; clearing +0x100/+0xfc; result 0/0xd.
    #[test]
    fn slogin_init_step_funcs_boundary() {
        fakes::boundary_mapped(
            old_init_step_funcs,
            new_init_step_funcs,
            143,
            &|c, seed| {
                elf_image(c);
                let mut r = setup_common(c, seed, 0x003f_7c00);
                let login = login_fixture(c, &mut r);
                let patch = seed % 13 == 0;
                let step = if patch { seed % 9 } else { seed % 11 };
                c.bus.write32(login + STEP, step);
                if patch {
                    c.bus.write32(STEP_FUNC_TABLE + 4 * step, UNKNOWN_TARGET);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Leaf (no guest calls). Branches: phase 5 store at +0xec, the three-step clear loop at
    // +0xf0/+0xf4/+0xf8, then the state reload clearing +0x100/+0xfc; result 0.
    #[test]
    fn slogin_clear_step_funcs_boundary() {
        fakes::boundary_mapped(
            old_clear_step_funcs,
            new_clear_step_funcs,
            32,
            &|c, seed| {
                let mut r = setup_common(c, seed, 0x003f_7d98);
                let _ = login_fixture(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Leaf (no guest calls). Branches: null src, null dst, zero count, src == dst, count 1
    // (terminator only), 4, 16 over a NUL-terminated name (NUL copy/stop), count exhaustion
    // without a NUL writing the terminator, source starting with NUL, exact-length string with
    // count exhausted; returns dst.
    #[test]
    fn slogin_str_copy_n_boundary() {
        fakes::boundary_mapped(
            old_str_copy_n,
            new_str_copy_n,
            110,
            &|c, seed| {
                let mut r = setup_common(c, seed, 0x003f_7e90);
                fill(c, &mut r, STR_DST, 0x40 / 4);
                fill(c, &mut r, STR_SRC, 0x40 / 4);
                let name = b"alice42\0";
                for (i, b) in name.iter().enumerate() {
                    c.bus.write8(STR_SRC + i as u32, *b);
                }
                let (dst, src, count) = match seed % 11 {
                    0 => (STR_DST, 0, 8),
                    1 => (0, STR_SRC, 8),
                    2 => (STR_DST, STR_SRC, 0),
                    3 => (STR_DST, STR_DST, 8),
                    4 => (STR_DST, STR_SRC, 1),
                    5 => (STR_DST, STR_SRC, 4),
                    6 => (STR_DST, STR_SRC, 16),
                    7 => {
                        for i in 0..16u32 {
                            c.bus.write8(STR_SRC + i, b'x');
                        }
                        (STR_DST, STR_SRC, 8)
                    }
                    8 => {
                        c.bus.write8(STR_SRC, 0);
                        (STR_DST, STR_SRC, 8)
                    }
                    9 => (STR_DST, STR_SRC, 8),
                    _ => (STR_DST, STR_SRC, 0x20),
                };
                c.g[A0][0] = dst as u64;
                c.g[A1][0] = src as u64;
                c.g[A2][0] = count as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: SetActive with the forwarded arg (full 64-bit), AllocState with the same arg,
    // InitStore with no lanes; result is InitStore's scripted answer through v0.
    #[test]
    fn slogin_init_boundary() {
        fakes::boundary(old_init, new_init, 32, &|c, seed| {
            let _r = setup_common(c, seed, 0x003f_7ee0);
            c.g[A0][0] = if seed % 2 == 0 {
                (DATA + 0x2a000) as u64
            } else {
                0xffff_ffff_0000_0001
            };
            set_cell(c, RET_SETACTIVE, seed % 4);
            set_cell(c, RET_ALLOC, seed % 3);
            set_cell(c, RET_INITSTORE, [0, 0x13, 0x14, 0x16][(seed % 4) as usize]);
        });
    }

    // Branches: the ShutdownStore, FreeState and ClearActive calls in order (gated fakes);
    // result is ClearActive's scripted answer through v0.
    #[test]
    fn slogin_shutdown_boundary() {
        fakes::boundary(old_shutdown, new_shutdown, 32, &|c, seed| {
            let _r = setup_common(c, seed, 0x003f_7f18);
            set_cell(c, RET_SHUTDOWNSTORE, seed % 3);
            set_cell(c, RET_FREESTATE, seed % 5);
            set_cell(c, RET_CLEARACTIVE, [0, 1, 0x13][(seed % 3) as usize]);
        });
    }

    // Branches: no icon/no fields (error 7, no calls); fields only / icon only / both (two
    // StrCopyN calls with the computed destination pointers and fields lanes); checksum error
    // (0x15/0x18), icon setup error (0x14), StartOp result 0x16/0 and full-64-bit fields with a
    // zero low word; returns the first error/result.
    #[test]
    fn slogin_create_boundary() {
        fakes::boundary(old_create, new_create, 70, &|c, seed| {
            let mut r = setup_common(c, seed, 0x003f_7f48);
            let _ = login_fixture(c, &mut r);
            fill(c, &mut r, FIELDS, 0x40 / 4);
            let (icon, fields, verify, setup, start) = match seed % 7 {
                0 => (0u64, 0u64, 0, 0, 0),
                1 => (0, FIELDS as u64, 0x15, 0, 0),
                2 => (ICON as u64, 0, 0, 0x14, 0),
                3 => (ICON as u64, FIELDS as u64, 0, 0, 0x16),
                4 => (ICON as u64, FIELDS as u64, 0, 0, 0),
                5 => (0, FIELDS as u64, 0x18, 0, 0),
                _ => (0, 1u64 << 32, 0, 0, 0),
            };
            set_cell(c, RET_STRCOPY, seed);
            set_cell(c, RET_VERIFY, verify);
            set_cell(c, RET_SETUP, setup);
            set_cell(c, RET_STARTOP, start);
            c.g[A0][0] = icon;
            c.g[A1][0] = fields;
        });
    }

    // Branches: null account (returns 7, no state write, no call), nonzero account (writes
    // record pointer +0xcc low word and calls StartOp with operation 2), including a full-64-bit
    // nonzero account with a zero low word; returns StartOp's scripted answer.
    #[test]
    fn slogin_load_boundary() {
        fakes::boundary(old_load, new_load, 48, &|c, seed| {
            let mut r = setup_common(c, seed, 0x003f_8000);
            let _ = login_fixture(c, &mut r);
            fill(c, &mut r, RECORD_AT, 0x20 / 4);
            c.g[A0][0] = match seed % 4 {
                0 => 0,
                1 => RECORD_AT as u64,
                2 => 1u64 << 32,
                _ => OUT as u64,
            };
            set_cell(c, RET_STARTOP, [0, 0x16, 0x12, 0x13][(seed % 4) as usize]);
        });
    }

    // Branches: null fields (returns 7, no calls); nonzero fields (two StrCopyN calls with the
    // computed destination pointers and +0x11 second source, including a full-64-bit high-only
    // fields pointer), then StartOp with operation 1; returns the start result.
    #[test]
    fn slogin_update_boundary() {
        fakes::boundary(old_update, new_update, 48, &|c, seed| {
            let mut r = setup_common(c, seed, 0x003f_8048);
            let _ = login_fixture(c, &mut r);
            fill(c, &mut r, FIELDS, 0x40 / 4);
            c.g[A0][0] = match seed % 4 {
                0 => 0,
                1 => FIELDS as u64,
                2 => 1u64 << 32,
                _ => STR_SRC as u64,
            };
            set_cell(c, RET_STRCOPY, seed);
            set_cell(c, RET_STARTOP, [0, 0x16, 0x13][(seed % 3) as usize]);
        });
    }

    // Branches: the single StartOp call with operation 3 and its scripted answer.
    #[test]
    fn slogin_delete_boundary() {
        fakes::boundary(old_delete, new_delete, 40, &|c, seed| {
            let _r = setup_common(c, seed, 0x003f_80c0);
            set_cell(c, RET_STARTOP, [0, 0x16, 0x13][(seed % 3) as usize]);
        });
    }

    // Branches: null out (returns 7); operation 4 (writes 0 to out, returns 0, no callback);
    // callback error (FinishOp call, returns the callback answer); callback writes 0/1
    // (returns 0, no finish); callback writes 2 (FinishOp call, writes 2 back, returns 0).
    #[test]
    fn slogin_poll_boundary() {
        fakes::boundary(old_poll, new_poll, 60, &|c, seed| {
            let mut r = setup_common(c, seed, 0x003f_80e0);
            let login = login_fixture(c, &mut r);
            fill(c, &mut r, OUT, 0x20 / 4);
            set_cell(c, RET_FINISH, seed % 3);
            set_cell(c, RET_CALLBACK, 0x18);
            match seed % 5 {
                0 => {
                    c.g[A0][0] = 0;
                }
                1 => {
                    c.bus.write32(login + OPERATION, 4);
                    c.g[A0][0] = OUT as u64;
                }
                2 => {
                    c.bus.write32(login + OPERATION, (seed / 5) % 4);
                    c.bus.write32(login + OP_UPDATE_CALLBACK, 0x003f_6ee0);
                    set_cell(c, CB_MODE, 2);
                    c.g[A0][0] = OUT as u64;
                }
                3 => {
                    c.bus.write32(login + OPERATION, (seed / 5) % 4);
                    c.bus.write32(login + OP_UPDATE_CALLBACK, 0x003f_6ee0);
                    set_cell(c, CB_MODE, 1);
                    c.g[A0][0] = OUT as u64;
                }
                _ => {
                    c.bus.write32(login + OPERATION, (seed / 5) % 4);
                    c.bus.write32(login + OP_UPDATE_CALLBACK, 0x003f_6ee0);
                    set_cell(c, CB_MODE, 0);
                    c.g[A0][0] = OUT as u64;
                }
            }
        });
    }

    // Leaf except the unknown-table jump_out. Branches: every error index 0..0x72 through the
    // game's store-error table (all twelve target mappings), out-of-range 0x73..0x77, the upper
    // word set on in-range and out-of-range values (full 64-bit range check), and patched
    // unknown table targets leaving through jump_out.
    #[test]
    fn slogin_map_store_error_boundary() {
        fakes::boundary_mapped(
            old_map_store_error,
            new_map_store_error,
            360,
            &|c, seed| {
                elf_image(c);
                let _r = setup_common(c, seed, 0x003f_8178);
                let cycle = seed / 0x78;
                let error = seed % 0x78;
                let value = match cycle {
                    0 => error as u64,
                    1 => (error as u64) | 0xffff_ffff_0000_0000,
                    _ => {
                        let index = seed % 0x73;
                        if seed % 7 == 0 {
                            c.bus.write32(STORE_ERROR_TABLE + 4 * index, UNKNOWN_TARGET);
                        }
                        index as u64
                    }
                };
                c.g[A0][0] = value;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the GetBlockSize call with type 0x22 and the full out-pointer lane (null,
    // pointer, high-only nonzero, another pointer); the gated fake writes the scripted value
    // through non-null pointers; result is 0.
    #[test]
    fn slogin_get_record_alloc_size_boundary() {
        fakes::boundary(
            old_get_record_alloc_size,
            new_get_record_alloc_size,
            48,
            &|c, seed| {
                let mut r = setup_common(c, seed, 0x003f_8230);
                fill(c, &mut r, OUT, 0x20 / 4);
                set_cell(c, RET_GETBLOCK, seed as u32);
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => OUT as u64,
                    2 => 1u64 << 32,
                    _ => (DATA + 0x27100) as u64,
                };
            },
        );
    }
}

#[cfg(all(test, feature = "ee-reference"))]
mod icon_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::login_fakes::*;
    use crate::slogin_10::CRC32_FINAL;
    use crate::ssx3_ee::s14;

    const DIGEST: u32 = SPARE;
    const CHECKSUM_AT: u32 = SPARE + 0x10;
    const GAME_CHECKSUM: u32 = 0x0836_c71d;
    /// The running checksum: its table and its value before the last inversion.
    const RUNNING: u32 = 0x0045_1518;

    fn verify_icon(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        s.always(CRC32_GET_INTERFACE, pointer(r, CHECKSUM));
        let failures = [0, 5, 0x1_0000_0000];
        let shape = seed as usize % 9;
        for (n, call) in (0..).zip([CHECKSUM_RESET, CHECKSUM_UPDATE, CHECKSUM_FINAL]) {
            s.always(
                call,
                if shape / 2 == n {
                    failures[shape % 2 + 1]
                } else {
                    0
                },
            );
        }
        let checksum = [GAME_CHECKSUM, GAME_CHECKSUM ^ 1, GAME_CHECKSUM ^ 1 << 31];
        let checksum = checksum[seed as usize / 9 % 3];
        c.bus.write32(DIGEST + 4, CHECKSUM_AT);
        c.bus.write32(CHECKSUM_AT, checksum);
        s.effect(CHECKSUM_FINAL, |c, _| {
            let at = c.g[A0][0] as u32;
            c.bus.write32(at, DIGEST);
        });
        if seed >= 27 {
            // The game's own checksum, with and without its table.
            c.bus.write32(CHECKSUM + 0x14, CRC32_FINAL);
            c.bus.write32(RUNNING, u32::from(seed % 2 == 0));
            c.bus.write32(RUNNING + 0xc, !checksum);
        }
        args(c, &[rand64(r)]);
    }

    #[test]
    fn slogin_verify_icon_checksum_boundary() {
        const GET: u32 = CRC32_GET_INTERFACE;
        check(Row {
            entry: 0x003f_7de0,
            old: s14::f_003f7de0__generated,
            table: TYPED,
            seeds: 54,
            fixture: verify_icon,
            exits: &[
                (&[GET, CHECKSUM_RESET], Some(0x18)),
                (&[GET, CHECKSUM_RESET, CHECKSUM_UPDATE], Some(0x18)),
                (&[GET, CHECKSUM_RESET, CHECKSUM_UPDATE], Some(0x15)),
                (&[GET, CHECKSUM_RESET, CHECKSUM_UPDATE], Some(0)),
                (
                    &[GET, CHECKSUM_RESET, CHECKSUM_UPDATE, CHECKSUM_FINAL],
                    Some(0x18),
                ),
                (
                    &[GET, CHECKSUM_RESET, CHECKSUM_UPDATE, CHECKSUM_FINAL],
                    Some(0x15),
                ),
                (
                    &[GET, CHECKSUM_RESET, CHECKSUM_UPDATE, CHECKSUM_FINAL],
                    Some(0),
                ),
            ],
        });
    }
}
