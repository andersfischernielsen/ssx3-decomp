//! `slogin` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-slogin-1`): the shared-login state allocation, its record store setup and
//! shutdown, the operation starter and the step/done/error callbacks for the create/open/delete/
//! write/read/close sequence.
//!
//! The shared-login state and the store configuration stay in guest RAM at their layout (the
//! register-level `SLogin_*` bodies still read them), through the named offsets below. Calls into
//! code that is still register-level stay `gcall`-by-address through [`call_regs`] with the whole
//! 64-bit argument lanes the old bodies set (and leave passing through): the allocator/free
//! wrappers, `memset`, the store interface wrappers and `SLogin_MapStoreError`. `SLogin_InitStore`
//! lays out its `0x1a`-byte configuration header copy and its seven-word store configuration in
//! the old `0x50`-byte frame below `sp` and lends the configuration to `SLoginStore_Init` (typed
//! code fills the buffer; the callee only reads it). That is the accepted Rule 4 bridge.
//!
//! The update functions hold their callbacks' answers in Rust. A callback that takes the address
//! of a word gets one in the function's frame, for that call only.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from `SLogin_InitStore`'s configuration frame), event delivery in the copy loops (the
//! 60 Hz boundary fixtures never make an event due), and stale argument registers for callees
//! that ignore them. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::tagsunk_2::{call_through, call_wide, request_frame};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TIB_EXT_MEM_ALLOC: u32 = 0x0026_6728;
const TIB_EXT_MEM_FREE: u32 = 0x0026_6760;
const MEMSET: u32 = 0x0041_6210;
const SLOGIN_STORE_GET_CIPHER_IFACE: u32 = 0x003f_b800;
const SLOGIN_STORE_INIT: u32 = 0x003f_c0e8;
const SLOGIN_MAP_STORE_ERROR: u32 = 0x003f_8178;
const SLOGIN_STORE_SHUTDOWN: u32 = 0x003f_c260;
const SLOGIN_RESET_FOR_OP: u32 = 0x003f_7990;
const SLOGIN_SET_STEP: u32 = 0x003f_7a60;
const SLOGIN_END_SEQUENCE: u32 = 0x003f_7bd0;
const SLOGIN_STORE_POLL: u32 = 0x003f_ca40;
const SLOGIN_CLEAR_STEP_FUNCS: u32 = 0x003f_7d98;
const SLOGIN_STORE_CREATE: u32 = 0x003f_c390;
const SLOGIN_STORE_OPEN: u32 = 0x003f_c4c8;
const SLOGIN_STORE_DELETE: u32 = 0x003f_c3c0;
const SLOGIN_STORE_ALLOC_BLOCK: u32 = 0x003f_ce10;
const SLOGIN_STORE_WRITE: u32 = 0x003f_c548;
const SLOGIN_STORE_READ: u32 = 0x003f_c708;
const SLOGIN_STORE_CLOSE: u32 = 0x003f_c4e8;
const SLOGIN_STORE_GET_INFO: u32 = 0x003f_c990;
const SLOGIN_FETCH_STORE_INFO: u32 = 0x003f_77f8;

/// Callback addresses stored into the shared-login state.
const SLOGIN_FREE_ACCT_RECORD: u32 = 0x003f_7920;
const SLOGIN_FREE_PASS_RECORD: u32 = 0x003f_7958;
const SLOGIN_ON_READ_ACCT_DONE: u32 = 0x003f_7840;
const SLOGIN_ON_READ_PASS_DONE: u32 = 0x003f_7890;
const SLOGIN_ON_WRITE_ACCT_DONE: u32 = 0x003f_78e0;
const SLOGIN_ON_WRITE_PASS_DONE: u32 = 0x003f_7900;
const SLOGIN_ON_OPEN_DONE: u32 = 0x003f_7820;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp` word: nonzero while the shared login is active.
const LOGIN_ACTIVE_GP: u32 = 0x1ad0;
/// `gp` word: the shared-login state block.
const LOGIN_STATE_GP: u32 = 0x1ad4;

/// Shared-login state fields (`0x14c` bytes).
const LOGIN_STORE_HEADER: u32 = 0x44;
const LOGIN_OPERATION: u32 = 0xd0;
const LOGIN_STEP: u32 = 0xd8;
const LOGIN_DONE_CALLBACK: u32 = 0xfc;
const LOGIN_RELEASE_CALLBACK: u32 = 0x100;
const LOGIN_OP_MIRROR: u32 = 0x104;
const LOGIN_HEADER_SLOT: u32 = 0x138;
const LOGIN_SENTINEL: u32 = 0x13c;
const LOGIN_STEP_UPDATE: u32 = 0xdc;
const LOGIN_ON_DONE: u32 = 0xe0;
const LOGIN_ON_ERROR: u32 = 0xe4;
const LOGIN_BEGIN_SEQUENCE: u32 = 0xe8;
const LOGIN_PHASE: u32 = 0xec;
const LOGIN_STEP_FUNC: u32 = 0xf0;
const LOGIN_STEP_POLL: u32 = 0xf4;
const LOGIN_STEP_NOP: u32 = 0xf8;
/// Where the step's words from the phase on are kept while the login goes on to the next phase.
const LOGIN_SAVED_STEP: u32 = 0x120;
const LOGIN_SAVED_STEP_WORDS: u32 = 6;
const LOGIN_STORE: u32 = 0x140;
const LOGIN_BLOCK: u32 = 0x144;
const LOGIN_FINAL_ERROR: u32 = 0x148;

/// Account and password record payloads in the shared-login state.
const LOGIN_ACCT_RECORD: u32 = 0xa8;
const LOGIN_PASS_RECORD: u32 = 0xb9;
const LOGIN_RECORD_BYTES: u32 = 17;
const ACCT_TAG: u64 = 0x4143_4354;
const PASS_TAG: u64 = 0x5041_5353;

/// `sizeof` the shared-login state block allocated by `SLogin_AllocState`.
const LOGIN_STATE_BYTES: u64 = 0x14c;
/// Allocator tag word passed to `TibExtMemAlloc`, and the heap handle passed to `TibExtMemFree`.
const LOGIN_ALLOC_TAG: u64 = 4;

/// Store configuration handed from `SLogin_InitStore` to `SLoginStore_Init` (at the old frame's
/// `sp+0x20`): seven words; `+0xc` points at the `0x1a`-byte copied header string.
const STORE_CONFIG_RECORDS: u32 = 0x0;
const STORE_CONFIG_HEADER: u32 = 0x4;
const STORE_CONFIG_LOGIN: u32 = 0x8;
const STORE_CONFIG_STRING: u32 = 0xc;
const STORE_CONFIG_STRING_LEN: u32 = 0x10;
const STORE_CONFIG_CIPHER: u32 = 0x14;
const STORE_CONFIG_MC: u32 = 0x18;
const STORE_CONFIG_RECORD_COUNT: u32 = 2;
const STORE_CONFIG_STRING_BYTES: u32 = 0x1a;

/// The read-only header template `SLogin_InitStore` copies (`"Copyright Electronic Arts\0"`).
const LOGIN_STORE_TEMPLATE: u32 = 0x0049_7060;
/// The login globals pointer passed to the store create/open/delete entry points.
const LOGIN_GLOBALS: u32 = 0x004a_4bc8;
/// The `SLogin_OnStepDone` table: the six step targets at `0x4970a0`.
const ON_STEP_DONE_TABLE: u32 = 0x0049_70a0;
const STEP_DONE_0: u32 = 0x003f_7258;
const STEP_DONE_1: u32 = 0x003f_7260;
const STEP_DONE_2: u32 = 0x003f_7288;
const STEP_DONE_4: u32 = 0x003f_7290;
const STEP_DONE_3_5: u32 = 0x003f_7298;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `f` by address with whole 64-bit values in `a0`..`a3`; `t0`..`t3` keep the incoming
/// values the old bodies left untouched, and the whole `v0` is returned.
fn call_regs(c: &mut Cpu, f: u32, regs: [u64; 4]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// As [`call_regs`], with the fifth register argument `t0` (the `0x11` record size).
fn call_regs_t0(c: &mut Cpu, f: u32, regs: [u64; 4], t0: u64) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    c.g[T0][0] = t0;
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn login_word(c: &mut Cpu) -> u32 {
    let at = gp(c, LOGIN_STATE_GP);
    rd32(c, at)
}

fn login_value(c: &mut Cpu) -> u64 {
    let at = gp(c, LOGIN_STATE_GP);
    c.lw(at)
}

// --- Shared-login active flag. ----------------------------------------------------------------

/// `int SLogin_SetActive(void)` (0x003f6c50): mark the shared login active; returns 0.
pub fn slogin_set_active(c: &mut Cpu) -> u64 {
    let at = gp(c, LOGIN_ACTIVE_GP);
    c.sb(at, 1);
    0
}

/// `int SLogin_ClearActive(void)` (0x003f6c60): clear the shared login's active flag; returns 0.
pub fn slogin_clear_active(c: &mut Cpu) -> u64 {
    let at = gp(c, LOGIN_ACTIVE_GP);
    c.sb(at, 0);
    0
}

// --- State allocation and the record store. ---------------------------------------------------

/// `void SLogin_AllocState(SLoginSettings* settings)` (0x003f6c70): allocate and clear the
/// `0x14c`-byte state, copy the `0x44`-byte header from the settings' source pointer into the
/// state's head (32-byte buffered chunks, then its trailing word), store the settings' store
/// pointer at `+0x140`, and initialize the operation/step/callback words.
pub fn slogin_alloc_state(c: &mut Cpu, a3: u64) -> R<u64> {
    let settings = arg(c, 0);
    let heap = c.lw(settings.wrapping_add(4));
    let state64 = call_regs(
        c,
        TIB_EXT_MEM_ALLOC,
        [heap, LOGIN_STATE_BYTES, LOGIN_ALLOC_TAG, a3],
    )?;
    let state_at = gp(c, LOGIN_STATE_GP);
    c.sw(state_at, state64);
    let _ = call_regs(c, MEMSET, [state64, 0, LOGIN_STATE_BYTES, 0])?;
    let store = c.lw(settings.wrapping_add(4));
    let state = login_word(c);
    c.sw(state.wrapping_add(LOGIN_STORE), store);
    let mut source = c.lw(settings) as u32;
    let mut dest = state;
    // The old aligned and unaligned branches both read a 32-byte chunk into registers before
    // writing it; two chunks cover the 0x40 bytes before the trailing word.
    for _ in 0..2 {
        let mut buf = [0u8; 32];
        for i in 0..32u32 {
            buf[i as usize] = c.bus.read8(source.wrapping_add(i));
        }
        for i in 0..32u32 {
            c.bus.write8(dest.wrapping_add(i), buf[i as usize]);
        }
        source = source.wrapping_add(0x20);
        dest = dest.wrapping_add(0x20);
    }
    let tail = c.lw(source);
    c.sw(dest, tail);
    let login = login_word(c);
    c.sw(login.wrapping_add(LOGIN_SENTINEL), u64::MAX);
    c.sw(login.wrapping_add(LOGIN_OP_MIRROR), 4);
    c.sw(login.wrapping_add(LOGIN_STEP), 10);
    c.sw(login.wrapping_add(LOGIN_PHASE), 5);
    c.sw(login.wrapping_add(LOGIN_OPERATION), 4);
    c.sw(login.wrapping_add(LOGIN_FINAL_ERROR), 0);
    c.sw(login.wrapping_add(LOGIN_HEADER_SLOT), 0);
    Ok(0)
}

/// `void SLogin_FreeState(void)` (0x003f6d98): free the store block and the state block, clear
/// the state global; returns 0.
pub fn slogin_free_state(c: &mut Cpu) -> R<u64> {
    let login_full = login_value(c);
    let login = login_full as u32;
    let store = c.lw(login.wrapping_add(LOGIN_STORE));
    let _ = call_regs(
        c,
        TIB_EXT_MEM_FREE,
        [store, login_full, LOGIN_STATE_BYTES, LOGIN_ALLOC_TAG],
    )?;
    let state_at = gp(c, LOGIN_STATE_GP);
    c.sw(state_at, 0);
    Ok(0)
}

/// `int SLogin_InitStore(void)` (0x003f6dc8): copy the header template into a `0x50`-byte
/// scratch frame, build the seven-word store configuration after it (cipher interface from
/// `SLoginStore_GetCipherIface`, memory-card functions from the login's `+0x140`), run
/// `SLoginStore_Init(config)` and return its result through `SLogin_MapStoreError`.
pub fn slogin_init_store(c: &mut Cpu) -> R<u64> {
    with_stack(c, 0x50, |c, base| {
        let initial_login_full = login_value(c);
        let initial_login = initial_login_full as u32;
        let mut template = [0u8; STORE_CONFIG_STRING_BYTES as usize];
        for i in 0..STORE_CONFIG_STRING_BYTES {
            template[i as usize] = c.bus.read8(LOGIN_STORE_TEMPLATE.wrapping_add(i));
        }
        for (i, b) in template.into_iter().enumerate() {
            c.bus.write8(base.wrapping_add(i as u32), b);
        }
        let template_byte = c.lb(LOGIN_STORE_TEMPLATE.wrapping_add(0x18));
        let config = base.wrapping_add(0x20);
        wr32(
            c,
            config.wrapping_add(STORE_CONFIG_RECORDS),
            STORE_CONFIG_RECORD_COUNT,
        );
        wr32(
            c,
            config.wrapping_add(STORE_CONFIG_HEADER),
            initial_login.wrapping_add(LOGIN_HEADER_SLOT),
        );
        wr32(c, config.wrapping_add(STORE_CONFIG_LOGIN), initial_login);
        wr32(
            c,
            config.wrapping_add(STORE_CONFIG_STRING_LEN),
            STORE_CONFIG_STRING_BYTES,
        );
        wr32(c, config.wrapping_add(STORE_CONFIG_STRING), base);
        let cipher = call_regs(
            c,
            SLOGIN_STORE_GET_CIPHER_IFACE,
            [
                2,
                initial_login_full,
                STORE_CONFIG_STRING_BYTES as u64,
                template_byte,
            ],
        )?;
        wr32(c, config.wrapping_add(STORE_CONFIG_CIPHER), cipher as u32);
        let login_now = login_word(c);
        let store = c.lw(login_now.wrapping_add(LOGIN_STORE));
        wr32(c, config.wrapping_add(STORE_CONFIG_MC), store as u32);
        let init = call_regs(
            c,
            SLOGIN_STORE_INIT,
            [
                sx(config),
                initial_login_full,
                STORE_CONFIG_STRING_BYTES as u64,
                template_byte,
            ],
        )?;
        let mapped = call_regs(c, SLOGIN_MAP_STORE_ERROR, [init, 0, 0, 0])?;
        Ok(mapped)
    })
}

/// `int SLogin_ShutdownStore(void)` (0x003f6e70): forward the incoming register lanes to
/// `SLoginStore_Shutdown`, then map its result through `SLogin_MapStoreError`.
pub fn slogin_shutdown_store(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let res = call_regs(c, SLOGIN_STORE_SHUTDOWN, [a0, a1, a2, a3])?;
    call_regs(c, SLOGIN_MAP_STORE_ERROR, [res, 0, 0, 0])
}

// --- Operation start and callbacks. ------------------------------------------------------------

/// `int SLogin_StartOp(int op)` (0x003f6e98): when the login's operation word is 4 (ready),
/// call `SLogin_ResetForOp(op)` and return 0; otherwise return 0x16.
pub fn slogin_start_op(c: &mut Cpu, op: u64, a2: u64, a3: u64) -> R<u64> {
    let login_full = login_value(c);
    let login = login_full as u32;
    let operation = c.lw(login.wrapping_add(LOGIN_OPERATION));
    if operation != 4 {
        return Ok(0x16);
    }
    let _ = call_regs(c, SLOGIN_RESET_FOR_OP, [op, login_full, a2, a3])?;
    Ok(0)
}

/// `void SLogin_OnStepError(int* result, int* error)` (0x003f71b8): mark the result in progress,
/// copy the error word into the login's `+0x148`, clear the error pointer and advance to step 7
/// through `SLogin_SetStep`; returns that call's whole `v0`.
pub fn slogin_on_step_error(c: &mut Cpu, result_ptr: u32, error_ptr: u64, a3: u64) -> R<u64> {
    c.sw(result_ptr, 1);
    let login = login_word(c);
    let error = c.lw(error_ptr as u32);
    c.sw(login.wrapping_add(LOGIN_FINAL_ERROR), error);
    c.sw(error_ptr as u32, 0);
    call_regs(c, SLOGIN_SET_STEP, [7, 0, error_ptr, a3])
}

/// `void SLogin_OnFinalError(void)` (0x003f71f8): forward the incoming argument lanes unchanged
/// to `SLogin_EndSequence` and return its whole `v0`.
pub fn slogin_on_final_error(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call_regs(c, SLOGIN_END_SEQUENCE, [a0, a1, a2, a3])
}

fn on_step_done_error(c: &mut Cpu, result: u32, error: u32, code: u64) -> R<u64> {
    c.sw(error, code);
    c.sw(result, 0);
    Ok(code)
}

/// `void SLogin_OnStepDone(int* result, int* error)` (0x003f7218): mark the result in progress,
/// choose the next step from the step table (step 1 branches on the operation: <2 -> 2, ==2 -> 4,
/// anything else -> error 0xc) and call `SLogin_SetStep(next, 1, result, a3)`; errors write 0xc
/// to `*error` and 0 to `*result`. Returns the whole `v0` of `SLogin_SetStep` (or 0xc).
pub fn slogin_on_step_done(c: &mut Cpu, result_full: u64, error: u32, a3: u64) -> R<u64> {
    let result = result_full as u32;
    c.sw(result, 1);
    let login = login_word(c);
    let step = c.lw(login.wrapping_add(LOGIN_STEP));
    if !(step < 6) {
        return on_step_done_error(c, result, error, 0xc);
    }
    let target = c.lw(ON_STEP_DONE_TABLE.wrapping_add((step as u32).wrapping_mul(4))) as u32;
    let next_step: u64 = match target {
        STEP_DONE_0 => 1,
        STEP_DONE_1 => {
            let login_now = login_word(c);
            let op = c.lw(login_now.wrapping_add(LOGIN_OPERATION));
            if op < 2 {
                2
            } else if op == 2 {
                4
            } else {
                return on_step_done_error(c, result, error, 0xc);
            }
        }
        STEP_DONE_2 => 3,
        STEP_DONE_4 => 5,
        STEP_DONE_3_5 => 6,
        _ => {
            c.jump_out(target, 0x003f_7218, 0x003f_72c4);
            return Ok(c.g[V0][0]);
        }
    };
    let res = call_regs(c, SLOGIN_SET_STEP, [next_step, 1, result_full, a3])?;
    Ok(res)
}

/// `void SLogin_OnFinalDone(int* result)` (0x003f72c8): forward the incoming lanes to
/// `SLogin_EndSequence`, store 2 at `*result`, and return the callee's whole `v0`.
pub fn slogin_on_final_done(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let res = call_regs(c, SLOGIN_END_SEQUENCE, [a0, a1, a2, a3])?;
    c.sw(a0 as u32, 2);
    Ok(res)
}

/// `void SLogin_OnErrorCloseDone(void* result, int* error)` (0x003f72f8): publish the login's
/// stored final error through `*error`, clear it (re-reading the login pointer first), forward
/// the incoming lanes to `SLogin_EndSequence` and return its whole `v0`.
pub fn slogin_on_error_close_done(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let login = login_word(c);
    let final_error = c.lw(login.wrapping_add(LOGIN_FINAL_ERROR));
    c.sw(a1 as u32, final_error);
    let login_now = login_word(c);
    c.sw(login_now.wrapping_add(LOGIN_FINAL_ERROR), 0);
    call_regs(c, SLOGIN_END_SEQUENCE, [a0, a1, a2, a3])
}

/// `void SLogin_BeginSequence(int* result, int* error)` (0x003f7328): if the login is at step 9
/// (ready), mark the result in progress, map the operation to the first step (operation <3:
/// 0 for operation 0, 1 otherwise; operation 3: 8; other: error 0xc) and call
/// `SLogin_SetStep(step, 1, login, a3)`; returns the callee's whole `v0` (or 0xc on error).
pub fn slogin_begin_sequence(c: &mut Cpu, result_ptr: u32, error_ptr: u32, a3: u64) -> R<u64> {
    let initial_login_full = login_value(c);
    let initial_login = initial_login_full as u32;
    let step = c.lw(initial_login.wrapping_add(LOGIN_STEP));
    if step != 9 {
        return begin_sequence_error(c, result_ptr, error_ptr);
    }
    c.sw(result_ptr, 1);
    let login = login_word(c);
    let op = c.lw(login.wrapping_add(LOGIN_OPERATION));
    let next_step: u64 = if op < 3 {
        if op == 0 {
            0
        } else {
            1
        }
    } else if op == 3 {
        8
    } else {
        return begin_sequence_error(c, result_ptr, error_ptr);
    };
    let res = call_regs(c, SLOGIN_SET_STEP, [next_step, 1, initial_login_full, a3])?;
    Ok(res)
}

fn begin_sequence_error(c: &mut Cpu, result_ptr: u32, error_ptr: u32) -> R<u64> {
    c.sw(error_ptr, 0xc);
    c.sw(result_ptr, 0);
    Ok(0xc)
}

// --- Sequence step callbacks. ------------------------------------------------------------------

fn file_step(c: &mut Cpu, done_callback: Option<u32>, store_call: u32, a3: u64) -> R<u64> {
    let login = login_word(c);
    if let Some(callback) = done_callback {
        c.sw(login.wrapping_add(LOGIN_DONE_CALLBACK), sx(callback));
    }
    c.sw(login.wrapping_add(LOGIN_RELEASE_CALLBACK), 0);
    if done_callback.is_none() {
        c.sw(login.wrapping_add(LOGIN_DONE_CALLBACK), 0);
    }
    let res = call_regs(c, store_call, [sx(LOGIN_GLOBALS), u64::MAX, 0, a3])?;
    call_regs(c, SLOGIN_MAP_STORE_ERROR, [res, 0, 0, 0])
}

/// `void SLogin_StepCreate(void)` (0x003f73a8): set the done callback to
/// `SLogin_FetchStoreInfo`, clear the release callback, call `SLoginStore_Create` with the
/// login-globals pointer and map its result.
pub fn slogin_step_create(c: &mut Cpu, a3: u64) -> R<u64> {
    file_step(c, Some(SLOGIN_FETCH_STORE_INFO), SLOGIN_STORE_CREATE, a3)
}

/// `void SLogin_StepOpen(void)` (0x003f73f0): set the done callback to `SLogin_OnOpenDone`,
/// clear the release callback, call `SLoginStore_Open` with the login-globals pointer and map
/// its result.
pub fn slogin_step_open(c: &mut Cpu, a3: u64) -> R<u64> {
    file_step(c, Some(SLOGIN_ON_OPEN_DONE), SLOGIN_STORE_OPEN, a3)
}

/// `void SLogin_StepDelete(void)` (0x003f7438): clear both callbacks, call
/// `SLoginStore_Delete` with the login-globals pointer and map its result.
pub fn slogin_step_delete(c: &mut Cpu, a3: u64) -> R<u64> {
    file_step(c, None, SLOGIN_STORE_DELETE, a3)
}

fn write_record_step(c: &mut Cpu, release: u32, done: u32, data_offset: u32, tag: u64) -> R<u64> {
    let login = login_word(c);
    c.sw(login.wrapping_add(LOGIN_RELEASE_CALLBACK), sx(release));
    let store = c.lw(login.wrapping_add(LOGIN_STORE));
    let block_slot = sx(login.wrapping_add(LOGIN_BLOCK));
    c.sw(login.wrapping_add(LOGIN_DONE_CALLBACK), sx(done));
    let alloc = call_regs(c, SLOGIN_STORE_ALLOC_BLOCK, [block_slot, store, 0x11, 0])?;
    let mapped = call_regs(c, SLOGIN_MAP_STORE_ERROR, [alloc, 0, 0, 0])?;
    if mapped != 0 {
        return Ok(mapped);
    }
    let login = login_word(c);
    let block = c.lw(login.wrapping_add(LOGIN_BLOCK)) as u32;
    let mut buf = [0u8; LOGIN_RECORD_BYTES as usize];
    for i in 0..LOGIN_RECORD_BYTES {
        buf[i as usize] = c.bus.read8(login.wrapping_add(data_offset).wrapping_add(i));
    }
    for (i, b) in buf.into_iter().enumerate() {
        c.bus.write8(block.wrapping_add(i as u32), b);
    }
    let login_now = login_word(c);
    let block_now = c.lw(login_now.wrapping_add(LOGIN_BLOCK));
    let header = sx(login_now.wrapping_add(LOGIN_STORE_HEADER));
    let written = call_regs_t0(c, SLOGIN_STORE_WRITE, [header, tag, 0, block_now], 0x11)?;
    let mapped = call_regs(c, SLOGIN_MAP_STORE_ERROR, [written, 0, 0, 0])?;
    Ok(mapped)
}

/// `void SLogin_StepWriteAcct(void)` (0x003f7478): allocate a card-store block, copy the
/// `ACCT` record from the login state, and call `SLoginStore_Write`; map each store result.
pub fn slogin_step_write_acct(c: &mut Cpu) -> R<u64> {
    write_record_step(
        c,
        SLOGIN_FREE_ACCT_RECORD,
        SLOGIN_ON_WRITE_ACCT_DONE,
        LOGIN_ACCT_RECORD,
        ACCT_TAG,
    )
}

/// `void SLogin_StepWritePass(void)` (0x003f7528): allocate a card-store block, copy the
/// `PASS` record from the login state, and call `SLoginStore_Write`; map each store result.
pub fn slogin_step_write_pass(c: &mut Cpu) -> R<u64> {
    write_record_step(
        c,
        SLOGIN_FREE_PASS_RECORD,
        SLOGIN_ON_WRITE_PASS_DONE,
        LOGIN_PASS_RECORD,
        PASS_TAG,
    )
}

fn read_record_step(c: &mut Cpu, release: u32, done: u32, tag: u64) -> R<u64> {
    let login = login_word(c);
    c.sw(login.wrapping_add(LOGIN_RELEASE_CALLBACK), sx(release));
    let store = c.lw(login.wrapping_add(LOGIN_STORE));
    let block_slot = sx(login.wrapping_add(LOGIN_BLOCK));
    c.sw(login.wrapping_add(LOGIN_DONE_CALLBACK), sx(done));
    let alloc = call_regs(c, SLOGIN_STORE_ALLOC_BLOCK, [block_slot, store, 0x11, 0])?;
    let mapped = call_regs(c, SLOGIN_MAP_STORE_ERROR, [alloc, 0, 0, 0])?;
    if mapped != 0 {
        return Ok(mapped);
    }
    let login = login_word(c);
    let block = c.lw(login.wrapping_add(LOGIN_BLOCK));
    let header = sx(login.wrapping_add(LOGIN_STORE_HEADER));
    let read = call_regs_t0(c, SLOGIN_STORE_READ, [header, tag, 0, block], 0x11)?;
    call_regs(c, SLOGIN_MAP_STORE_ERROR, [read, 0, 0, 0])
}

/// `void SLogin_StepReadAcct(void)` (0x003f75d8): allocate a card-store block and call
/// `SLoginStore_Read` for the `ACCT` record; map each store result.
pub fn slogin_step_read_acct(c: &mut Cpu) -> R<u64> {
    read_record_step(
        c,
        SLOGIN_FREE_ACCT_RECORD,
        SLOGIN_ON_READ_ACCT_DONE,
        ACCT_TAG,
    )
}

/// `void SLogin_StepReadPass(void)` (0x003f7658): allocate a card-store block and call
/// `SLoginStore_Read` for the `PASS` record; map each store result.
pub fn slogin_step_read_pass(c: &mut Cpu) -> R<u64> {
    read_record_step(
        c,
        SLOGIN_FREE_PASS_RECORD,
        SLOGIN_ON_READ_PASS_DONE,
        PASS_TAG,
    )
}

/// `void SLogin_StepClose(void)` (0x003f76d8): clear both callbacks, call `SLoginStore_Close`
/// on the login's store header (forwarding the incoming `a1`..`a3`) and map its result.
pub fn slogin_step_close(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let login = login_word(c);
    let header = sx(login.wrapping_add(LOGIN_STORE_HEADER));
    c.sw(login.wrapping_add(LOGIN_DONE_CALLBACK), 0);
    c.sw(login.wrapping_add(LOGIN_RELEASE_CALLBACK), 0);
    let res = call_regs(c, SLOGIN_STORE_CLOSE, [header, a1, a2, a3])?;
    call_regs(c, SLOGIN_MAP_STORE_ERROR, [res, 0, 0, 0])
}

/// `int SLogin_FetchStoreInfo(void)` (0x003f77f8): call `SLoginStore_GetInfo` on the login
/// store header (forwarding the incoming `a1`..`a3`) and return the result through
/// `SLogin_MapStoreError`.
pub fn slogin_fetch_store_info(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let login = login_word(c);
    let header = sx(login.wrapping_add(LOGIN_STORE_HEADER));
    let info = call_regs(c, SLOGIN_STORE_GET_INFO, [header, a1, a2, a3])?;
    call_regs(c, SLOGIN_MAP_STORE_ERROR, [info, 0, 0, 0])
}

/// `void SLogin_OnOpenDone(void)` (0x003f7820): forward the incoming argument lanes unchanged
/// to `SLogin_FetchStoreInfo` and return its whole `v0`.
pub fn slogin_on_open_done(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call_regs(c, SLOGIN_FETCH_STORE_INFO, [a0, a1, a2, a3])
}

// --- Updates. ----------------------------------------------------------------------------------

/// Answers of the update functions.
const ERR_NULL: u64 = 7;
const ERR_NO_OPERATION: u64 = 0xf;
/// What an update stores at its `done`: more to do, or finished.
const PENDING: u64 = 1;
const FINISHED: u64 = 2;
/// Steps below this one belong to a running sequence.
const STEP_COUNT: u64 = 9;

/// Phases of a step. 3 has none.
const START: u64 = 0;
const POLL: u64 = 1;
const FAILED: u64 = 2;
const REPEAT: u64 = 4;
const IDLE: u64 = 5;

/// Lend `word` to `target` at `at`, as the last of its arguments; the word it leaves there.
fn call_with_word(c: &mut Cpu, target: u64, first: u64, at: u32, word: u64) -> R<u64> {
    c.sw(at, word);
    call_through(c, target, [first, sx(at)])?;
    Ok(c.lw(at))
}

/// `int SLogin_OpUpdate(int* done)` (0x003f6ee0): run the current step, or begin the operation's
/// first one.
pub fn slogin_op_update(c: &mut Cpu, done: u64) -> R<u64> {
    const FRAME: u32 = 0x20;
    request_frame(c, FRAME, |c, sp| {
        c.sw(done as u32, 0);
        let login = login_word(c);
        if c.lw(login.wrapping_add(LOGIN_OPERATION)) >= 4 {
            return Ok(ERR_NO_OPERATION);
        }
        if done == 0 {
            return Ok(ERR_NULL);
        }
        if c.lw(login.wrapping_add(LOGIN_STEP)) < STEP_COUNT {
            let update = c.lw(login.wrapping_add(LOGIN_STEP_UPDATE));
            return Ok(sx(call_through(c, update, [done])? as u32));
        }
        let begin = c.lw(login.wrapping_add(LOGIN_BEGIN_SEQUENCE));
        call_with_word(c, begin, done, sp, 0)
    })
}

/// `int SLogin_StepUpdate(int* done)` (0x003f6f68): run one phase of the current step, then the
/// step's callback for an error or for its end. The callback can change the error.
pub fn slogin_step_update(c: &mut Cpu, done: u64) -> R<u64> {
    const FRAME: u32 = 0x30;
    const ERROR_AT: u32 = 0xc;
    const STEP_ENDED: u64 = 0xa;
    const ERR_ENDED: u64 = 0xc;
    const ERR_NO_STEP: u64 = 0xd;
    request_frame(c, FRAME, |c, sp| {
        c.sw(done as u32, 0);
        let login = login_word(c);
        let error = match c.lw(login.wrapping_add(LOGIN_STEP)) {
            step if step < STEP_COUNT && done == 0 => ERR_NULL,
            step if step < STEP_COUNT => run_step_phase(c, sp, done as u32)?,
            STEP_ENDED => ERR_ENDED,
            _ => ERR_NO_STEP,
        };
        let callback = if error != 0 {
            LOGIN_ON_ERROR
        } else if c.lw(done as u32) == FINISHED {
            LOGIN_ON_DONE
        } else {
            return Ok(0);
        };
        let login = login_word(c);
        let callback = c.lw(login.wrapping_add(callback));
        call_with_word(c, callback, done, sp + ERROR_AT, error)
    })
}

/// The phase of the step that [`slogin_step_update`] is in: its error.
fn run_step_phase(c: &mut Cpu, sp: u32, done: u32) -> R<u64> {
    const ERR_IDLE: u64 = 0x10;
    const ERR_NO_PHASE: u64 = 0x11;
    const DONE_AT: u32 = 4;
    let login = login_word(c);
    match c.lw(login.wrapping_add(LOGIN_PHASE)) {
        START => {
            let step = c.lw(login.wrapping_add(LOGIN_STEP_FUNC));
            let error = call_through(c, step, [])?;
            if error != 0 {
                return step_failed(c, sp, error);
            }
            enter_phase(c, POLL);
            c.sw(done, PENDING);
            Ok(0)
        }
        POLL => {
            let poll = c.lw(login.wrapping_add(LOGIN_STEP_POLL));
            let at = sp + DONE_AT;
            // `SLogin_StepPoll` leaves it alone when a release callback clears its error. The
            // original then reads what was on the stack; 0 is its own "not finished".
            c.sw(at, 0);
            let error = call_through(c, poll, [sx(at)])?;
            if error != 0 {
                return step_failed(c, sp + 8, error);
            }
            c.sw(done, PENDING);
            if c.lw(at) == FINISHED {
                c.sw(done, FINISHED);
                call_wide(c, SLOGIN_CLEAR_STEP_FUNCS, [])?;
            }
            Ok(0)
        }
        FAILED => {
            let nop = c.lw(login.wrapping_add(LOGIN_STEP_NOP));
            Ok(sx(call_through(c, nop, [])? as u32))
        }
        REPEAT => {
            enter_phase(c, START);
            c.sw(done, PENDING);
            Ok(0)
        }
        IDLE => Ok(ERR_IDLE),
        _ => Ok(ERR_NO_PHASE),
    }
}

/// Save the step's words and enter `phase`.
fn enter_phase(c: &mut Cpu, phase: u64) {
    let login = login_word(c);
    for at in (0..LOGIN_SAVED_STEP_WORDS).map(|n| 4 * n) {
        let word = c.lw(login.wrapping_add(LOGIN_PHASE + at));
        c.sw(login.wrapping_add(LOGIN_SAVED_STEP + at), word);
    }
    c.sw(login.wrapping_add(LOGIN_PHASE), phase);
}

/// Run the update once more in its failed phase, with a `done` of its own at `at`, and end the
/// step. The first error stays.
fn step_failed(c: &mut Cpu, at: u32, error: u64) -> R<u64> {
    enter_phase(c, FAILED);
    let login = login_word(c);
    let update = c.lw(login.wrapping_add(LOGIN_STEP_UPDATE));
    call_through(c, update, [sx(at)])?;
    call_wide(c, SLOGIN_CLEAR_STEP_FUNCS, [])?;
    Ok(sx(error as u32))
}

/// `int SLogin_StepPoll(int* done)` (0x003f7708): poll the card store. Its end runs the commit
/// callback, an error the release callback, whose answer then replaces the error.
pub fn slogin_step_poll(c: &mut Cpu, done: u64) -> R<u64> {
    const FRAME: u32 = 0x40;
    const ERR_STATUS: u64 = 0x12;
    const ERR_NOT_STARTED: u64 = 0x17;
    request_frame(c, FRAME, |c, sp| {
        if done == 0 {
            return release(c, ERR_NULL);
        }
        // The status, preset to 0, and a word that the card driver fills in.
        c.sw(sp, 0);
        let answer = call_wide(c, SLOGIN_STORE_POLL, [sx(sp), sx(sp + 4)])?;
        let error = call_wide(c, SLOGIN_MAP_STORE_ERROR, [answer])?;
        if error != 0 {
            return release(c, error);
        }
        let status = c.lw(sp);
        c.sw(done as u32, 0);
        match status {
            0 => return Ok(ERR_NOT_STARTED),
            PENDING => {}
            FINISHED => {
                let error = run_callback(c, LOGIN_DONE_CALLBACK)?.unwrap_or(0);
                if error != 0 {
                    return Ok(error);
                }
            }
            _ => return Ok(ERR_STATUS),
        }
        c.sw(done as u32, status);
        Ok(0)
    })
}

/// The answer of the release callback, or `error` without one.
fn release(c: &mut Cpu, error: u64) -> R<u64> {
    Ok(run_callback(c, LOGIN_RELEASE_CALLBACK)?.unwrap_or(error))
}

/// Run the callback in this field, if there is one, and clear the field.
fn run_callback(c: &mut Cpu, field: u32) -> R<Option<u64>> {
    let login = login_word(c);
    let callback = c.lw(login.wrapping_add(field));
    if callback == 0 {
        return Ok(None);
    }
    let answer = call_through(c, callback, [])?;
    let login = login_word(c);
    c.sw(login.wrapping_add(field), 0);
    Ok(Some(answer))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_slogin_set_active(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = slogin_set_active(c);
    c.g[V0][0] = v;
    c.pc = ra as u32;
}

fn a_slogin_clear_active(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = slogin_clear_active(c);
    c.g[V0][0] = v;
    c.pc = ra as u32;
}

fn a_slogin_alloc_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_alloc_state(c, arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_free_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_free_state(c);
    done_u64(c, ra, r);
}

fn a_slogin_init_store(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_init_store(c);
    done_u64(c, ra, r);
}

fn a_slogin_shutdown_store(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_shutdown_store(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_start_op(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_start_op(c, arg64(c, 0), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_on_step_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_step_error(c, arg(c, 0), arg64(c, 1), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_on_final_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_final_error(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_on_step_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_step_done(c, arg64(c, 0), arg(c, 1), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_on_final_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_final_done(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_on_error_close_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_error_close_done(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_begin_sequence(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_begin_sequence(c, arg(c, 0), arg(c, 1), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_step_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_create(c, arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_step_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_open(c, arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_step_delete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_delete(c, arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_step_write_acct(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_write_acct(c);
    done_u64(c, ra, r);
}

fn a_slogin_step_write_pass(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_write_pass(c);
    done_u64(c, ra, r);
}

fn a_slogin_step_read_acct(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_read_acct(c);
    done_u64(c, ra, r);
}

fn a_slogin_step_read_pass(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_read_pass(c);
    done_u64(c, ra, r);
}

fn a_slogin_step_close(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_close(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_fetch_store_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_fetch_store_info(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_on_open_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_on_open_done(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_op_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_op_update(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_slogin_step_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_update(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_slogin_step_poll(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_step_poll(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_6c50, a_slogin_set_active, "SLogin_SetActive"),
    (0x003f_6c60, a_slogin_clear_active, "SLogin_ClearActive"),
    (0x003f_6c70, a_slogin_alloc_state, "SLogin_AllocState"),
    (0x003f_6d98, a_slogin_free_state, "SLogin_FreeState"),
    (0x003f_6dc8, a_slogin_init_store, "SLogin_InitStore"),
    (0x003f_6e70, a_slogin_shutdown_store, "SLogin_ShutdownStore"),
    (0x003f_6e98, a_slogin_start_op, "SLogin_StartOp"),
    (0x003f_6ee0, a_slogin_op_update, "SLogin_OpUpdate"),
    (0x003f_6f68, a_slogin_step_update, "SLogin_StepUpdate"),
    (0x003f_71b8, a_slogin_on_step_error, "SLogin_OnStepError"),
    (0x003f_71f8, a_slogin_on_final_error, "SLogin_OnFinalError"),
    (0x003f_7218, a_slogin_on_step_done, "SLogin_OnStepDone"),
    (0x003f_72c8, a_slogin_on_final_done, "SLogin_OnFinalDone"),
    (
        0x003f_72f8,
        a_slogin_on_error_close_done,
        "SLogin_OnErrorCloseDone",
    ),
    (0x003f_7328, a_slogin_begin_sequence, "SLogin_BeginSequence"),
    (0x003f_73a8, a_slogin_step_create, "SLogin_StepCreate"),
    (0x003f_73f0, a_slogin_step_open, "SLogin_StepOpen"),
    (0x003f_7438, a_slogin_step_delete, "SLogin_StepDelete"),
    (
        0x003f_7478,
        a_slogin_step_write_acct,
        "SLogin_StepWriteAcct",
    ),
    (
        0x003f_7528,
        a_slogin_step_write_pass,
        "SLogin_StepWritePass",
    ),
    (0x003f_75d8, a_slogin_step_read_acct, "SLogin_StepReadAcct"),
    (0x003f_7658, a_slogin_step_read_pass, "SLogin_StepReadPass"),
    (0x003f_76d8, a_slogin_step_close, "SLogin_StepClose"),
    (0x003f_7708, a_slogin_step_poll, "SLogin_StepPoll"),
    (
        0x003f_77f8,
        a_slogin_fetch_store_info,
        "SLogin_FetchStoreInfo",
    ),
    (0x003f_7820, a_slogin_on_open_done, "SLogin_OnOpenDone"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    const GATE: u32 = DATA + 0x2880;
    const MAGIC: u32 = 0x5e21_0019;
    const RESULT: u32 = DATA + 0x10000;
    const CTRL: u32 = DATA + 0x10010;
    const MUTATE: u32 = DATA + 0x10030;
    const MUTATE_VAL: u32 = DATA + 0x10034;
    const SCRIPT: u32 = DATA + 0x11000;
    const J_INIT: u32 = DATA + 0x16000;
    const JOURNAL: u32 = DATA + 0x18000;
    const LOGIN: u32 = DATA + 0x20000;
    const LOGIN_ALT: u32 = DATA + 0x20200;
    const STATE: u32 = DATA + 0x21000;
    const SRC: u32 = DATA + 0x22000;
    const SETTINGS: u32 = DATA + 0x23000;
    const STORE: u32 = DATA + 0x23100;
    const BLOCK: u32 = DATA + 0x23200;
    const STORE_ALT: u32 = DATA + 0x23300;
    const BLOCK_ALT: u32 = DATA + 0x23400;
    const OUT_A: u32 = DATA + 0x24000;
    const OUT_B: u32 = DATA + 0x24100;
    const LOGIN_STATE_GP_ADDR: u32 = GAME_GP + LOGIN_STATE_GP;
    const LOGIN_ACTIVE_GP_ADDR: u32 = GAME_GP + LOGIN_ACTIVE_GP;

    const S_ALLOC: u32 = 0;
    const S_MEMSET: u32 = 1;
    const S_FREE: u32 = 2;
    const S_CIPHER: u32 = 3;
    const S_STORE_INIT: u32 = 4;
    const S_MAP_ERR: u32 = 5;
    const S_SHUTDOWN: u32 = 6;
    const S_RESET_OP: u32 = 7;
    const S_SET_STEP: u32 = 8;
    const S_END_SEQ: u32 = 9;
    const S_CREATE: u32 = 10;
    const S_OPEN: u32 = 11;
    const S_DELETE: u32 = 12;
    const S_ALLOC_BLOCK: u32 = 13;
    const S_WRITE: u32 = 14;
    const S_READ: u32 = 15;
    const S_CLOSE: u32 = 16;
    const S_GET_INFO: u32 = 17;
    const S_FETCH_INFO: u32 = 18;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn script_at(slot: u32, idx: u32) -> u32 {
        SCRIPT + slot * 0x400 + (idx % 128) * 8
    }

    fn set_script(c: &mut Cpu, slot: u32, idx: u32, v: u64) {
        c.bus.write64(script_at(slot, idx), v);
    }

    fn fill_script(c: &mut Cpu, r: &mut Rng, slot: u32, n: u32) {
        for i in 0..n {
            let v = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            set_script(c, slot, i, v);
        }
    }

    fn begin_call(c: &mut Cpu, slot: u32) -> u32 {
        let at = CTRL + 4 * slot;
        let idx = c.bus.read32(at);
        c.bus.write32(at, idx.wrapping_add(1));
        idx
    }

    fn next_val(c: &mut Cpu, slot: u32, idx: u32) -> u64 {
        c.bus.read64(script_at(slot, idx))
    }

    fn journal(c: &mut Cpu, slot: u32, idx: u32, lane: u32, v: u64) {
        if idx < 16 {
            c.bus
                .write64(JOURNAL + slot * 0x400 + idx * 0x40 + lane * 8, v);
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s07::f_00266728__generated,
            );
        }
        let idx = begin_call(c, S_ALLOC);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_ALLOC, idx, lane, v);
        }
        let v = next_val(c, S_ALLOC, idx);
        answer(c, v);
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s07::f_00266760__generated);
        }
        let idx = begin_call(c, S_FREE);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_FREE, idx, lane, v);
        }
        let v = next_val(c, S_FREE, idx);
        answer(c, v);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let idx = begin_call(c, S_MEMSET);
        let a0 = c.g[A0][0];
        let dst = a0 as u32;
        let val = c.g[A1][0] as u8;
        let len = (c.g[A2][0] as u32).min(0x1000);
        journal(c, S_MEMSET, idx, 0, a0);
        for i in 0..len {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        answer(c, a0);
    }

    fn fake_cipher(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_cipher),
                ssx3_ee::s15::f_003fb800__generated,
            );
        }
        let idx = begin_call(c, S_CIPHER);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_CIPHER, idx, lane, v);
        }
        if idx == 0 && c.bus.read32(MUTATE) != 0 {
            let v = c.bus.read32(MUTATE_VAL);
            c.bus.write32(LOGIN_STATE_GP_ADDR, v);
        }
        let v = next_val(c, S_CIPHER, idx);
        answer(c, v);
    }

    fn fake_store_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_store_init),
                ssx3_ee::s15::f_003fc0e8__generated,
            );
        }
        let idx = begin_call(c, S_STORE_INIT);
        let cfg = c.g[A0][0] as u32;
        let fields = [
            STORE_CONFIG_RECORDS,
            STORE_CONFIG_HEADER,
            STORE_CONFIG_LOGIN,
            STORE_CONFIG_STRING_LEN,
            STORE_CONFIG_CIPHER,
            STORE_CONFIG_MC,
        ];
        for (i, off) in fields.into_iter().enumerate() {
            let w = c.bus.read32(cfg.wrapping_add(off));
            put32(c, J_INIT + 4 * i as u32, w);
        }
        let string_ptr = c.bus.read32(cfg.wrapping_add(STORE_CONFIG_STRING));
        for i in 0..STORE_CONFIG_STRING_BYTES {
            let b = c.bus.read8(string_ptr.wrapping_add(i));
            c.bus.write8(J_INIT + 0x20 + i, b);
        }
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.bus.write64(J_INIT + 0x50, a1);
        c.bus.write64(J_INIT + 0x58, a2);
        c.bus.write64(J_INIT + 0x60, a3);
        let v = next_val(c, S_STORE_INIT, idx);
        answer(c, v);
    }

    fn fake_map_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_map_error),
                ssx3_ee::s14::f_003f8178__generated,
            );
        }
        let idx = begin_call(c, S_MAP_ERR);
        let a0 = c.g[A0][0];
        journal(c, S_MAP_ERR, idx, 0, a0);
        if idx == 0 && c.bus.read32(MUTATE) != 0 {
            let v = c.bus.read32(MUTATE_VAL);
            c.bus.write32(LOGIN_STATE_GP_ADDR, v);
        }
        let v = next_val(c, S_MAP_ERR, idx);
        answer(c, v);
    }

    fn fake_shutdown(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_shutdown),
                ssx3_ee::s15::f_003fc260__generated,
            );
        }
        let idx = begin_call(c, S_SHUTDOWN);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_SHUTDOWN, idx, lane, v);
        }
        let v = next_val(c, S_SHUTDOWN, idx);
        answer(c, v);
    }

    fn fake_reset_op(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_op),
                ssx3_ee::s14::f_003f7990__generated,
            );
        }
        let idx = begin_call(c, S_RESET_OP);
        for lane in 0..2u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_RESET_OP, idx, lane, v);
        }
        let v = next_val(c, S_RESET_OP, idx);
        answer(c, v);
    }

    fn fake_set_step(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_step),
                ssx3_ee::s14::f_003f7a60__generated,
            );
        }
        let idx = begin_call(c, S_SET_STEP);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_SET_STEP, idx, lane, v);
        }
        let v = next_val(c, S_SET_STEP, idx);
        answer(c, v);
    }

    fn fake_end_seq(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_end_seq),
                ssx3_ee::s14::f_003f7bd0__generated,
            );
        }
        let idx = begin_call(c, S_END_SEQ);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_END_SEQ, idx, lane, v);
        }
        let v = next_val(c, S_END_SEQ, idx);
        answer(c, v);
    }

    fn fake_store_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_store_create),
                ssx3_ee::s15::f_003fc390__generated,
            );
        }
        let idx = begin_call(c, S_CREATE);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_CREATE, idx, lane, v);
        }
        let v = next_val(c, S_CREATE, idx);
        answer(c, v);
    }

    fn fake_store_open(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_store_open),
                ssx3_ee::s15::f_003fc4c8__generated,
            );
        }
        let idx = begin_call(c, S_OPEN);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_OPEN, idx, lane, v);
        }
        let v = next_val(c, S_OPEN, idx);
        answer(c, v);
    }

    fn fake_store_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_store_delete),
                ssx3_ee::s15::f_003fc3c0__generated,
            );
        }
        let idx = begin_call(c, S_DELETE);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_DELETE, idx, lane, v);
        }
        let v = next_val(c, S_DELETE, idx);
        answer(c, v);
    }

    fn fake_alloc_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_block),
                ssx3_ee::s15::f_003fce10__generated,
            );
        }
        let idx = begin_call(c, S_ALLOC_BLOCK);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_ALLOC_BLOCK, idx, lane, v);
        }
        let v = next_val(c, S_ALLOC_BLOCK, idx);
        answer(c, v);
    }

    fn fake_store_write(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_store_write),
                ssx3_ee::s15::f_003fc548__generated,
            );
        }
        let idx = begin_call(c, S_WRITE);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_WRITE, idx, lane, v);
        }
        let t0 = c.g[T0][0];
        journal(c, S_WRITE, idx, 4, t0);
        let v = next_val(c, S_WRITE, idx);
        answer(c, v);
    }

    fn fake_store_read(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_store_read),
                ssx3_ee::s15::f_003fc708__generated,
            );
        }
        let idx = begin_call(c, S_READ);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_READ, idx, lane, v);
        }
        let t0 = c.g[T0][0];
        journal(c, S_READ, idx, 4, t0);
        let v = next_val(c, S_READ, idx);
        answer(c, v);
    }

    fn fake_store_close(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_store_close),
                ssx3_ee::s15::f_003fc4e8__generated,
            );
        }
        let idx = begin_call(c, S_CLOSE);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_CLOSE, idx, lane, v);
        }
        let v = next_val(c, S_CLOSE, idx);
        answer(c, v);
    }

    fn fake_get_info(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_info),
                ssx3_ee::s15::f_003fc990__generated,
            );
        }
        let idx = begin_call(c, S_GET_INFO);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_GET_INFO, idx, lane, v);
        }
        let v = next_val(c, S_GET_INFO, idx);
        answer(c, v);
    }

    fn fake_fetch_info(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fetch_info),
                ssx3_ee::s14::f_003f77f8__generated,
            );
        }
        let idx = begin_call(c, S_FETCH_INFO);
        for lane in 0..4u32 {
            let v = c.g[A0 + lane as usize][0];
            journal(c, S_FETCH_INFO, idx, lane, v);
        }
        let v = next_val(c, S_FETCH_INFO, idx);
        answer(c, v);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            macro_rules! hook_fake {
                ($shard:ident, $slot:ident, $fake:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$shard::$slot),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            hook_fake!(s07, OVERRIDE_00266728, fake_alloc);
            hook_fake!(s07, OVERRIDE_00266760, fake_free);
            hook_fake!(s15, OVERRIDE_00416210, fake_memset);
            hook_fake!(s15, OVERRIDE_003FB800, fake_cipher);
            hook_fake!(s15, OVERRIDE_003FC0E8, fake_store_init);
            hook_fake!(s14, OVERRIDE_003F8178, fake_map_error);
            hook_fake!(s15, OVERRIDE_003FC260, fake_shutdown);
            hook_fake!(s14, OVERRIDE_003F7990, fake_reset_op);
            hook_fake!(s14, OVERRIDE_003F7A60, fake_set_step);
            hook_fake!(s14, OVERRIDE_003F7BD0, fake_end_seq);
            hook_fake!(s15, OVERRIDE_003FC390, fake_store_create);
            hook_fake!(s15, OVERRIDE_003FC4C8, fake_store_open);
            hook_fake!(s15, OVERRIDE_003FC3C0, fake_store_delete);
            hook_fake!(s15, OVERRIDE_003FCE10, fake_alloc_block);
            hook_fake!(s15, OVERRIDE_003FC548, fake_store_write);
            hook_fake!(s15, OVERRIDE_003FC708, fake_store_read);
            hook_fake!(s15, OVERRIDE_003FC4E8, fake_store_close);
            hook_fake!(s15, OVERRIDE_003FC990, fake_get_info);
            hook_fake!(s14, OVERRIDE_003F77F8, fake_fetch_info);
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixture. ------------------------------------------------------------------------------

    fn base(c: &mut Cpu, r: &mut Rng, seed: u32, entry: u32) {
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for i in 0..24u32 {
            put32(c, CTRL + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        put32(c, LOGIN_STATE_GP_ADDR, LOGIN);
        put32(c, LOGIN_ACTIVE_GP_ADDR, seed & 0xff);
        fill(c, r, LOGIN, 0x160 / 4);
        put32(c, LOGIN + LOGIN_STORE, STORE);
        put32(c, LOGIN + LOGIN_BLOCK, BLOCK);
        fill(c, r, LOGIN_ALT, 0x160 / 4);
        put32(c, LOGIN_ALT + LOGIN_STORE, STORE_ALT);
        put32(c, LOGIN_ALT + LOGIN_BLOCK, BLOCK_ALT);
        fill(c, r, STATE, 0x200 / 4);
        fill(c, r, SRC, 0x100 / 4);
        fill(c, r, STORE, 0x80 / 4);
        fill(c, r, BLOCK, 0x80 / 4);
        fill(c, r, STORE_ALT, 0x80 / 4);
        fill(c, r, BLOCK_ALT, 0x80 / 4);
        fill(c, r, OUT_A, 0x80 / 4);
        fill(c, r, OUT_B, 0x80 / 4);
        fill(c, r, SETTINGS, 0x40 / 4);
        let table = [
            STEP_DONE_0,
            STEP_DONE_1,
            STEP_DONE_2,
            STEP_DONE_3_5,
            STEP_DONE_4,
            STEP_DONE_3_5,
        ];
        for (i, w) in table.iter().enumerate() {
            put32(c, ON_STEP_DONE_TABLE + 4 * i as u32, *w);
        }
        let template = b"Copyright Electronic Arts\0";
        for (i, b) in template.iter().enumerate() {
            c.bus.write8(LOGIN_STORE_TEMPLATE + i as u32, *b);
        }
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
            base(c, &mut r, seed, entry);
            fix(c, &mut r, seed);
            arm(c);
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
                base(c, &mut r, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn record_result(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                record_result(c);
            }
        };
    }

    // --- Leaf flag setters. --------------------------------------------------------------------
    // No data branches; the active byte is initialized to varied values.

    wrapped!(old_set_active, ssx3_ee::s14::f_003f6c50__generated);
    wrapped!(new_set_active, a_slogin_set_active);

    #[test]
    fn slogin_set_active_boundary() {
        run_leaf(
            old_set_active,
            new_set_active,
            0x003f_6c50,
            32,
            &|_, _, _| {},
        );
    }

    wrapped!(old_clear_active, ssx3_ee::s14::f_003f6c60__generated);
    wrapped!(new_clear_active, a_slogin_clear_active);

    #[test]
    fn slogin_clear_active_boundary() {
        run_leaf(
            old_clear_active,
            new_clear_active,
            0x003f_6c60,
            32,
            &|_, _, _| {},
        );
    }

    // --- AllocState. --------------------------------------------------------------------------
    // Branches: source aligned to 8 (aligned copy loop) and unaligned (byte pair loop, source
    // offset 1..7); noncanonical 64-bit allocator answer forwarded whole to memset; store word
    // varied including high bit; two copy chunks plus trailing word and the seven state words.

    wrapped!(old_alloc_state, ssx3_ee::s14::f_003f6c70__generated);
    wrapped!(new_alloc_state, a_slogin_alloc_state);

    #[test]
    fn slogin_alloc_state_boundary() {
        run(
            old_alloc_state,
            new_alloc_state,
            0x003f_6c70,
            64,
            &|c, r, seed| {
                fill_script(c, r, S_ALLOC, 4);
                let high = (r.next_u32() as u64) << 32;
                set_script(c, S_ALLOC, 0, high | STATE as u64);
                let source = SRC + (seed % 8);
                put32(c, SETTINGS, source);
                put32(c, SETTINGS + 4, r.next_u32());
                let a3 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A0][0] = SETTINGS as u64;
                c.g[A3][0] = a3;
            },
        );
    }

    // --- FreeState. ---------------------------------------------------------------------------
    // No data branches; all four forwarded register lanes (store pointer, login state, 0x14c,
    // 4) are journaled by the fake and the state global is cleared.

    wrapped!(old_free_state, ssx3_ee::s14::f_003f6d98__generated);
    wrapped!(new_free_state, a_slogin_free_state);

    #[test]
    fn slogin_free_state_boundary() {
        run(
            old_free_state,
            new_free_state,
            0x003f_6d98,
            32,
            &|c, r, seed| {
                fill_script(c, r, S_FREE, 2);
                let store = r.next_u32();
                put32(c, LOGIN + LOGIN_STORE, store);
                if seed % 3 == 0 {
                    put32(c, LOGIN_STATE_GP_ADDR, LOGIN);
                }
            },
        );
    }

    // --- InitStore. ---------------------------------------------------------------------------
    // No data branches; the template bytes (including a high-bit byte at +0x18 for sign
    // extension), the six configuration words and the string contents are journaled by the
    // fake, as are the three preserved argument lanes; in some seeds the cipher-interface fake
    // redirects the gp state pointer to an alternate login so the `+0x140` read is after the
    // call, not hoisted.

    wrapped!(old_init_store, ssx3_ee::s14::f_003f6dc8__generated);
    wrapped!(new_init_store, a_slogin_init_store);

    #[test]
    fn slogin_init_store_boundary() {
        run(
            old_init_store,
            new_init_store,
            0x003f_6dc8,
            48,
            &|c, r, seed| {
                fill_script(c, r, S_CIPHER, 4);
                fill_script(c, r, S_STORE_INIT, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                for i in 0..0x1a_u32 {
                    let b = if i == 0x18 && seed % 2 == 0 {
                        0x80 | (r.next_u32() as u8 & 0x7f)
                    } else {
                        r.next_u32() as u8
                    };
                    c.bus.write8(LOGIN_STORE_TEMPLATE + i, b);
                }
                let store = r.next_u32();
                put32(c, LOGIN + LOGIN_STORE, store);
                put32(c, LOGIN_ALT + LOGIN_STORE, r.next_u32());
                if seed % 4 == 0 {
                    put32(c, MUTATE, 1);
                    put32(c, MUTATE_VAL, LOGIN_ALT);
                }
            },
        );
    }

    // --- ShutdownStore. -----------------------------------------------------------------------
    // No data branches; all four incoming lanes are forwarded whole to the shutdown call
    // (journaled), and the whole 64-bit shutdown answer is forwarded to MapStoreError.

    wrapped!(old_shutdown_store, ssx3_ee::s14::f_003f6e70__generated);
    wrapped!(new_shutdown_store, a_slogin_shutdown_store);

    #[test]
    fn slogin_shutdown_store_boundary() {
        run(
            old_shutdown_store,
            new_shutdown_store,
            0x003f_6e70,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_SHUTDOWN, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                for lane in 0..4u32 {
                    let v = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A0 + lane as usize][0] = v;
                }
            },
        );
    }

    // --- StartOp. -----------------------------------------------------------------------------
    // Branches: operation word ==4 (calls ResetForOp with the whole 64-bit operation register and
    // forwarded a2/a3; returns 0) and !=4 (no call; returns 0x16).

    wrapped!(old_start_op, ssx3_ee::s14::f_003f6e98__generated);
    wrapped!(new_start_op, a_slogin_start_op);

    #[test]
    fn slogin_start_op_boundary() {
        run(
            old_start_op,
            new_start_op,
            0x003f_6e98,
            64,
            &|c, r, seed| {
                fill_script(c, r, S_RESET_OP, 4);
                let ready = seed % 2 == 0;
                let operation = if ready {
                    4u32
                } else {
                    match seed % 5 {
                        0 => 0,
                        1 => 3,
                        2 => 5,
                        3 => 0xffff_ffff,
                        _ => r.next_u32() | 1,
                    }
                };
                put32(c, LOGIN + LOGIN_OPERATION, operation);
                let op = if seed % 3 == 0 {
                    ((r.next_u32() as u64) << 32) | (seed % 4) as u64
                } else {
                    sx(seed % 4)
                };
                c.g[A0][0] = op;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
        );
    }

    // --- OnStepError. -------------------------------------------------------------------------
    // No data branches; the result word is set to 1, the error word is copied to the login's
    // +0x148 and cleared, and SetStep gets (7, 0, whole error-pointer register, whole a3).

    wrapped!(old_on_step_error, ssx3_ee::s14::f_003f71b8__generated);
    wrapped!(new_on_step_error, a_slogin_on_step_error);

    #[test]
    fn slogin_on_step_error_boundary() {
        run(
            old_on_step_error,
            new_on_step_error,
            0x003f_71b8,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_SET_STEP, 4);
                let error_hi = (r.next_u32() as u64) << 32;
                let result_hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = result_hi | OUT_A as u64;
                c.g[A1][0] = error_hi | OUT_B as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
        );
    }

    // --- OnFinalError. -----------------------------------------------------------------------
    // No data branches; all four incoming whole lanes are forwarded to EndSequence (journaled)
    // and its whole 64-bit answer is returned.

    wrapped!(old_on_final_error, ssx3_ee::s14::f_003f71f8__generated);
    wrapped!(new_on_final_error, a_slogin_on_final_error);

    #[test]
    fn slogin_on_final_error_boundary() {
        run(
            old_on_final_error,
            new_on_final_error,
            0x003f_71f8,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_END_SEQ, 4);
                for lane in 0..4u32 {
                    let v = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A0 + lane as usize][0] = v;
                }
            },
        );
    }

    // --- OnStepDone. --------------------------------------------------------------------------
    // Branches: read step table entries 0..5 (step 0 ->1; step 1 branches on operation <2 ->2,
    // ==2 ->4, otherwise error 0xc; step 2 ->3; step 3 ->6; step 4 ->5; step 5 ->6), step <6
    // guard rejecting negative/6/100 as error 0xc, result/error stores including aliasing order,
    // and the whole result register/a3 forwarded to SetStep.

    wrapped!(old_on_step_done, ssx3_ee::s14::f_003f7218__generated);
    wrapped!(new_on_step_done, a_slogin_on_step_done);

    #[test]
    fn slogin_on_step_done_boundary() {
        run(
            old_on_step_done,
            new_on_step_done,
            0x003f_7218,
            280,
            &|c, r, seed| {
                fill_script(c, r, S_SET_STEP, 4);
                let kind = seed % 14;
                let (step, op) = match kind {
                    0 => (0xffff_ffffu32, r.next_u32()),
                    1 => (6, r.next_u32()),
                    2 => (0x7fff_ffff, r.next_u32()),
                    3 => (0, r.next_u32()),
                    4 => (1, 0),
                    5 => (1, 1),
                    6 => (1, 2),
                    7 => (1, 3),
                    8 => (2, r.next_u32()),
                    9 => (3, r.next_u32()),
                    10 => (4, r.next_u32()),
                    11 => (5, r.next_u32()),
                    12 => (1, 0xffff_ffff),
                    _ => (1, 4),
                };
                put32(c, LOGIN + LOGIN_STEP, step);
                put32(c, LOGIN + LOGIN_OPERATION, op);
                let result_hi = (r.next_u32() as u64) << 32;
                let error_hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = result_hi | OUT_A as u64;
                c.g[A1][0] = error_hi | OUT_B as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
        );
    }

    // --- OnFinalDone. ------------------------------------------------------------------------
    // No data branches; all four whole incoming lanes are forwarded to EndSequence (journaled),
    // 2 is stored at the result pointer afterwards, and the callee's whole v0 is returned.

    wrapped!(old_on_final_done, ssx3_ee::s14::f_003f72c8__generated);
    wrapped!(new_on_final_done, a_slogin_on_final_done);

    #[test]
    fn slogin_on_final_done_boundary() {
        run(
            old_on_final_done,
            new_on_final_done,
            0x003f_72c8,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_END_SEQ, 4);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OUT_A as u64;
                for lane in 1..4u32 {
                    let v = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A0 + lane as usize][0] = v;
                }
            },
        );
    }

    // --- OnErrorCloseDone. --------------------------------------------------------------------
    // Branches/order: the stored final error is written through *error, the login pointer is
    // re-read (in every fourth seed *error aliases the gp state word and redirects it to the
    // alternate login, whose final-error word is then cleared), and all four whole lanes are
    // forwarded to EndSequence.

    wrapped!(old_on_error_close_done, ssx3_ee::s14::f_003f72f8__generated);
    wrapped!(new_on_error_close_done, a_slogin_on_error_close_done);

    #[test]
    fn slogin_on_error_close_done_boundary() {
        run(
            old_on_error_close_done,
            new_on_error_close_done,
            0x003f_72f8,
            48,
            &|c, r, seed| {
                fill_script(c, r, S_END_SEQ, 4);
                let hi = (r.next_u32() as u64) << 32;
                if seed % 4 == 0 {
                    c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A1][0] = hi | LOGIN_STATE_GP_ADDR as u64;
                    put32(c, LOGIN + LOGIN_FINAL_ERROR, LOGIN_ALT);
                    put32(c, LOGIN_ALT + LOGIN_FINAL_ERROR, r.next_u32());
                } else {
                    c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A1][0] = hi | OUT_B as u64;
                    put32(c, LOGIN + LOGIN_FINAL_ERROR, r.next_u32());
                    put32(c, LOGIN_ALT + LOGIN_FINAL_ERROR, r.next_u32());
                }
                for lane in 2..4u32 {
                    let v = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A0 + lane as usize][0] = v;
                }
            },
        );
    }

    // --- BeginSequence. ----------------------------------------------------------------------
    // Branches: step !=9 (error 0xc), step ==9 with operation 0 -> step 0, operation 1/2 -> step
    // 1, operation 3 -> step 8 (calls SetStep with initial login and whole a3), and operation
    // 4/0xffffffff/0x80000000 -> error 0xc; success leaves the result word 1, error clears it.

    wrapped!(old_begin_sequence, ssx3_ee::s14::f_003f7328__generated);
    wrapped!(new_begin_sequence, a_slogin_begin_sequence);

    #[test]
    fn slogin_begin_sequence_boundary() {
        run(
            old_begin_sequence,
            new_begin_sequence,
            0x003f_7328,
            200,
            &|c, r, seed| {
                fill_script(c, r, S_SET_STEP, 4);
                let (step, op) = match seed % 10 {
                    0 => (8, r.next_u32()),
                    1 => (10, r.next_u32()),
                    2 => (9, 0),
                    3 => (9, 1),
                    4 => (9, 2),
                    5 => (9, 3),
                    6 => (9, 4),
                    7 => (9, 0xffff_ffff),
                    8 => (9, 0x8000_0000),
                    _ => (9, 2),
                };
                put32(c, LOGIN + LOGIN_STEP, step);
                put32(c, LOGIN + LOGIN_OPERATION, op);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | OUT_A as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | OUT_B as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
        );
    }

    // --- StepCreate. ------------------------------------------------------------------------
    // No data branches; done callback FetchStoreInfo and release 0 stored, the store-create call
    // gets (login globals, -1, 0, whole incoming a3), and the whole store answer and MapStoreError
    // answer are forwarded/returned whole.

    wrapped!(old_step_create, ssx3_ee::s14::f_003f73a8__generated);
    wrapped!(new_step_create, a_slogin_step_create);

    #[test]
    fn slogin_step_create_boundary() {
        run(
            old_step_create,
            new_step_create,
            0x003f_73a8,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_CREATE, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
        );
    }

    // --- StepOpen. ---------------------------------------------------------------------------
    // No data branches; done callback OnOpenDone and release 0 stored, the store-open call gets
    // (login globals, -1, 0, whole incoming a3), and the whole answers are forwarded/returned.

    wrapped!(old_step_open, ssx3_ee::s14::f_003f73f0__generated);
    wrapped!(new_step_open, a_slogin_step_open);

    #[test]
    fn slogin_step_open_boundary() {
        run(
            old_step_open,
            new_step_open,
            0x003f_73f0,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_OPEN, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
        );
    }

    // --- StepDelete. ------------------------------------------------------------------------
    // No data branches; both callbacks cleared, the store-delete call gets (login globals, -1,
    // 0, whole incoming a3), and the whole answers are forwarded/returned.

    wrapped!(old_step_delete, ssx3_ee::s14::f_003f7438__generated);
    wrapped!(new_step_delete, a_slogin_step_delete);

    #[test]
    fn slogin_step_delete_boundary() {
        run(
            old_step_delete,
            new_step_delete,
            0x003f_7438,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_DELETE, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
        );
    }

    // --- StepWriteAcct. ----------------------------------------------------------------------
    // Branches: first MapStoreError answer zero (proceeds to copy + SLoginStore_Write(..., t0=0x11)
    // + second MapStoreError) and nonzero, including a high-word-only nonzero (full 64-bit test);
    // in-place/overlapping block pointer (login+0x140) so the block word is re-read after the
    // copy; alternate-login redirect by the first MapStoreError so the copy reads the re-read
    // login; all argument lanes and t0 journaled.

    wrapped!(old_step_write_acct, ssx3_ee::s14::f_003f7478__generated);
    wrapped!(new_step_write_acct, a_slogin_step_write_acct);

    #[test]
    fn slogin_step_write_acct_boundary() {
        run(
            old_step_write_acct,
            new_step_write_acct,
            0x003f_7478,
            120,
            &|c, r, seed| {
                fill_script(c, r, S_ALLOC_BLOCK, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                fill_script(c, r, S_WRITE, 4);
                match seed % 4 {
                    0 => set_script(c, S_MAP_ERR, 0, 0),
                    1 => set_script(c, S_MAP_ERR, 0, 1u64 << 32),
                    _ => {}
                }
                let store = r.next_u32();
                put32(c, LOGIN + LOGIN_STORE, store);
                let block = if seed % 5 == 0 {
                    LOGIN + LOGIN_STORE
                } else {
                    BLOCK
                };
                put32(c, LOGIN + LOGIN_BLOCK, block);
                if seed % 3 == 0 {
                    put32(c, MUTATE, 1);
                    put32(c, MUTATE_VAL, LOGIN_ALT);
                }
            },
        );
    }

    // --- StepWritePass. ----------------------------------------------------------------------
    // Same branches as StepWriteAcct with the password record offset/tag/callbacks; the
    // record copy starts at the unaligned +0xb9 source.

    wrapped!(old_step_write_pass, ssx3_ee::s14::f_003f7528__generated);
    wrapped!(new_step_write_pass, a_slogin_step_write_pass);

    #[test]
    fn slogin_step_write_pass_boundary() {
        run(
            old_step_write_pass,
            new_step_write_pass,
            0x003f_7528,
            120,
            &|c, r, seed| {
                fill_script(c, r, S_ALLOC_BLOCK, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                fill_script(c, r, S_WRITE, 4);
                match seed % 4 {
                    0 => set_script(c, S_MAP_ERR, 0, 0),
                    1 => set_script(c, S_MAP_ERR, 0, 1u64 << 32),
                    _ => {}
                }
                let store = r.next_u32();
                put32(c, LOGIN + LOGIN_STORE, store);
                let block = if seed % 5 == 0 {
                    LOGIN + LOGIN_STORE
                } else {
                    BLOCK
                };
                put32(c, LOGIN + LOGIN_BLOCK, block);
                if seed % 3 == 0 {
                    put32(c, MUTATE, 1);
                    put32(c, MUTATE_VAL, LOGIN_ALT);
                }
            },
        );
    }

    // --- StepReadAcct. ----------------------------------------------------------------------
    // Branches: first MapStoreError zero (calls SLoginStore_Read with tag, re-read login block and
    // t0=0x11, then maps its answer) and nonzero including high-word-only; alternate login
    // redirect by the first MapStoreError.

    wrapped!(old_step_read_acct, ssx3_ee::s14::f_003f75d8__generated);
    wrapped!(new_step_read_acct, a_slogin_step_read_acct);

    #[test]
    fn slogin_step_read_acct_boundary() {
        run(
            old_step_read_acct,
            new_step_read_acct,
            0x003f_75d8,
            120,
            &|c, r, seed| {
                fill_script(c, r, S_ALLOC_BLOCK, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                fill_script(c, r, S_READ, 4);
                match seed % 4 {
                    0 => set_script(c, S_MAP_ERR, 0, 0),
                    1 => set_script(c, S_MAP_ERR, 0, 1u64 << 32),
                    _ => {}
                }
                put32(c, LOGIN + LOGIN_STORE, r.next_u32());
                put32(c, LOGIN + LOGIN_BLOCK, BLOCK);
                if seed % 3 == 0 {
                    put32(c, MUTATE, 1);
                    put32(c, MUTATE_VAL, LOGIN_ALT);
                }
            },
        );
    }

    // --- StepReadPass. ----------------------------------------------------------------------
    // Same branches as StepReadAcct with the password tag/callbacks.

    wrapped!(old_step_read_pass, ssx3_ee::s14::f_003f7658__generated);
    wrapped!(new_step_read_pass, a_slogin_step_read_pass);

    #[test]
    fn slogin_step_read_pass_boundary() {
        run(
            old_step_read_pass,
            new_step_read_pass,
            0x003f_7658,
            120,
            &|c, r, seed| {
                fill_script(c, r, S_ALLOC_BLOCK, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                fill_script(c, r, S_READ, 4);
                match seed % 4 {
                    0 => set_script(c, S_MAP_ERR, 0, 0),
                    1 => set_script(c, S_MAP_ERR, 0, 1u64 << 32),
                    _ => {}
                }
                put32(c, LOGIN + LOGIN_STORE, r.next_u32());
                put32(c, LOGIN + LOGIN_BLOCK, BLOCK);
                if seed % 3 == 0 {
                    put32(c, MUTATE, 1);
                    put32(c, MUTATE_VAL, LOGIN_ALT);
                }
            },
        );
    }

    // --- StepClose. -------------------------------------------------------------------------
    // No data branches; both callbacks cleared, SLoginStore_Close gets the header pointer and
    // the three whole forwarded incoming lanes, and both answers are forwarded whole.

    wrapped!(old_step_close, ssx3_ee::s14::f_003f76d8__generated);
    wrapped!(new_step_close, a_slogin_step_close);

    #[test]
    fn slogin_step_close_boundary() {
        run(
            old_step_close,
            new_step_close,
            0x003f_76d8,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_CLOSE, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                put32(c, LOGIN + LOGIN_STORE, r.next_u32());
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                for lane in 1..4u32 {
                    let v = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A0 + lane as usize][0] = v;
                }
            },
        );
    }

    // --- FetchStoreInfo. --------------------------------------------------------------------
    // No data branches; SLoginStore_GetInfo gets the login store header and the three whole
    // forwarded incoming lanes, and both answers are forwarded whole.

    wrapped!(old_fetch_store_info, ssx3_ee::s14::f_003f77f8__generated);
    wrapped!(new_fetch_store_info, a_slogin_fetch_store_info);

    #[test]
    fn slogin_fetch_store_info_boundary() {
        run(
            old_fetch_store_info,
            new_fetch_store_info,
            0x003f_77f8,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_GET_INFO, 4);
                fill_script(c, r, S_MAP_ERR, 4);
                put32(c, LOGIN + LOGIN_STORE, r.next_u32());
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                for lane in 1..4u32 {
                    let v = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A0 + lane as usize][0] = v;
                }
            },
        );
    }

    // --- OnOpenDone. ------------------------------------------------------------------------
    // No data branches; all four whole incoming lanes are forwarded to FetchStoreInfo
    // (journaled) and its whole 64-bit answer is returned.

    wrapped!(old_on_open_done, ssx3_ee::s14::f_003f7820__generated);
    wrapped!(new_on_open_done, a_slogin_on_open_done);

    #[test]
    fn slogin_on_open_done_boundary() {
        run(
            old_on_open_done,
            new_on_open_done,
            0x003f_7820,
            32,
            &|c, r, _seed| {
                fill_script(c, r, S_FETCH_INFO, 4);
                for lane in 0..4u32 {
                    let v = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                    c.g[A0 + lane as usize][0] = v;
                }
            },
        );
    }
}

#[cfg(all(test, feature = "ee-reference"))]
mod update_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::login_fakes::*;
    use crate::ssx3_ee::s14;

    const DONE: u32 = SPARE;
    const STEP_UPDATE: u32 = LOGIN_CALL + LOGIN_STEP_UPDATE;
    const ON_DONE: u32 = LOGIN_CALL + LOGIN_ON_DONE;
    const ON_ERROR: u32 = LOGIN_CALL + LOGIN_ON_ERROR;
    const BEGIN: u32 = LOGIN_CALL + LOGIN_BEGIN_SEQUENCE;
    const STEP: u32 = LOGIN_CALL + LOGIN_STEP_FUNC;
    const STEP_POLL: u32 = LOGIN_CALL + super::LOGIN_STEP_POLL;
    const NOP: u32 = LOGIN_CALL + LOGIN_STEP_NOP;
    const COMMIT: u32 = LOGIN_CALL + LOGIN_DONE_CALLBACK;
    const RELEASE: u32 = LOGIN_CALL + LOGIN_RELEASE_CALLBACK;
    const CLEAR: u32 = SLOGIN_CLEAR_STEP_FUNCS;

    /// `target` stores `word` at its last argument.
    fn stores(s: &mut Script, target: u32, argument: usize, word: Option<u32>) {
        s.effect(target, move |c, _| {
            let at = c.g[A0 + argument][0] as u32;
            if let Some(word) = word {
                c.bus.write32(at, word);
            }
        });
    }

    fn op_update(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let step = [0, 8, 9, 0xffff_ffff][seed as usize % 4];
        let operation = [0, 3, 4, 0xffff_ffff][seed as usize / 4 % 4];
        c.bus.write32(LOGIN + LOGIN_OPERATION, operation);
        c.bus.write32(LOGIN + LOGIN_STEP, step);
        let shape = seed / 16;
        stores(s, BEGIN, 1, [None, Some(6), None][shape as usize]);
        s.always(STEP_UPDATE, [3, 0x1_0000_0000, 0x8000_0000][shape as usize]);
        dirty_stack(c);
        args(c, &[if shape == 2 { 0 } else { pointer(r, DONE) }]);
    }

    #[test]
    fn slogin_op_update_boundary() {
        check(Row {
            entry: 0x003f_6ee0,
            old: s14::f_003f6ee0__generated,
            table: TYPED,
            seeds: 48,
            fixture: op_update,
            exits: &[
                (&[], Some(7)),
                (&[], Some(0xf)),
                (&[STEP_UPDATE], Some(3)),
                (&[STEP_UPDATE], Some(0)),
                (&[BEGIN], Some(0)),
                (&[BEGIN], Some(6)),
            ],
        });
    }

    fn step_update(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let phase = [0, 1, 2, 3, 4, 5, 6, 0xffff_ffff][seed as usize % 8];
        c.bus.write32(LOGIN + LOGIN_PHASE, phase);
        let shape = seed as usize / 8 % 9;
        let step = [3, 0, 8, 3, 3, 3, 9, 0xa, 0xb][shape];
        c.bus.write32(LOGIN + LOGIN_STEP, step);
        // Errors that a word cannot hold and that only the whole register shows.
        let error = [0, 0, 5, 0x1_0000_0000, 0x8000_0007, 0, 0, 0, 0][shape];
        for target in [STEP, STEP_POLL, NOP] {
            s.always(target, error);
        }
        // What the poll and the callbacks store. A callback may clear or set the error.
        let status = [Some(2), Some(1), Some(2), Some(2), None, Some(0x8000_0002)];
        stores(s, STEP_POLL, 0, status[shape % 6]);
        for callback in [ON_DONE, ON_ERROR] {
            stores(
                s,
                callback,
                1,
                [None, Some(0), Some(9)][(shape + seed as usize % 8) % 3],
            );
        }
        // The nested update has a word of its own.
        stores(s, STEP_UPDATE, 0, Some(2));
        dirty_stack(c);
        if seed % 5 == 0 {
            clear_stack(c);
        }
        args(c, &[if seed >= 72 { 0 } else { pointer(r, DONE) }]);
        if seed >= 72 {
            c.bus
                .write32(LOGIN + LOGIN_STEP, [0, 8, 9, 0xa][seed as usize % 4]);
        }
    }

    #[test]
    fn slogin_step_update_boundary() {
        check(Row {
            entry: 0x003f_6f68,
            old: s14::f_003f6f68__generated,
            table: TYPED,
            seeds: 72,
            fixture: step_update,
            exits: &[
                (&[STEP], Some(0)),
                (&[STEP, STEP_UPDATE, CLEAR, ON_ERROR], None),
                (&[STEP_POLL], Some(0)),
                (&[STEP_POLL, CLEAR, ON_DONE], None),
                (&[STEP_POLL, STEP_UPDATE, CLEAR, ON_ERROR], None),
                (&[NOP], Some(0)),
                (&[NOP, ON_ERROR], None),
                (&[], Some(0)),
                (&[ON_ERROR], Some(0xc)),
                (&[ON_ERROR], Some(0xd)),
                (&[ON_ERROR], Some(0x10)),
                (&[ON_ERROR], Some(0x11)),
                (&[ON_ERROR], Some(9)),
            ],
        });
    }

    /// Address 0 has no memory of a fixture, so the store there is the only trace.
    #[test]
    fn slogin_step_update_without_done() {
        for seed in 72..76 {
            let row = Row {
                entry: 0x003f_6f68,
                old: s14::f_003f6f68__generated,
                table: TYPED,
                seeds: 76,
                fixture: step_update,
                exits: &[],
            };
            let (outcome, _) = alone(row, seed);
            let error = [7, 7, 0xd, 0xc][seed as usize % 4];
            assert_eq!(outcome.calls[0].target, ON_ERROR);
            assert_eq!(outcome.calls[0].lent, [u32::to_le_bytes(error)]);
        }
    }

    fn step_poll(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let status = [None, Some(0), Some(1), Some(2), Some(3), Some(0x8000_0002)];
        stores(s, SLOGIN_STORE_POLL, 0, status[seed as usize % 6]);
        let shape = seed as usize / 6;
        let error = [0, 0, 0, 6, 0x1_0000_0000, 6, 0, 0][shape];
        s.always(SLOGIN_MAP_STORE_ERROR, error);
        s.always(COMMIT, [0, 4, 0x1_0000_0000, 0, 0, 0, 0, 0][shape]);
        s.always(RELEASE, [0, 4, 0, 0, 0x1_0000_0000, 9, 8, 0][shape]);
        if matches!(shape, 3 | 6) {
            c.bus.write32(LOGIN + LOGIN_DONE_CALLBACK, 0);
            c.bus.write32(LOGIN + LOGIN_RELEASE_CALLBACK, 0);
        }
        dirty_stack(c);
        let done = pointer(r, DONE);
        args(c, &[if shape == 7 || seed == 36 { 0 } else { done }]);
    }

    #[test]
    fn slogin_step_poll_boundary() {
        const POLL: u32 = SLOGIN_STORE_POLL;
        const MAP: u32 = SLOGIN_MAP_STORE_ERROR;
        check(Row {
            entry: 0x003f_7708,
            old: s14::f_003f7708__generated,
            table: TYPED,
            seeds: 48,
            fixture: step_poll,
            exits: &[
                (&[], Some(7)),
                (&[RELEASE], Some(0)),
                (&[POLL, MAP], Some(0)),
                (&[POLL, MAP], Some(6)),
                (&[POLL, MAP], Some(0x12)),
                (&[POLL, MAP], Some(0x17)),
                (&[POLL, MAP, COMMIT], Some(0)),
                (&[POLL, MAP, COMMIT], Some(4)),
                (&[POLL, MAP, RELEASE], Some(9)),
                (&[POLL, MAP, RELEASE], Some(0x1_0000_0000)),
            ],
        });
    }
}
