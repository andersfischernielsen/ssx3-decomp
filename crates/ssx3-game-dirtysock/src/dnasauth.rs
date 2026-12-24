//! `dnasauth` (dirtysock), native (cluster n21, list `list-n21-dirtysock-dnasauth-1`): the DNAS
//! authentication state and its blocking driver.
//!
//! The `DNASAuth` object (at least `0xa50` bytes) stays in guest RAM at its address and layout
//! because the DNAS/file/release code still reads it; its fields are reached through the named
//! offsets below. Calls to every other function stay `call_full`/`gcall` by address so the call
//! logs match the generated twins' (same-unit calls included).
//!
//! `DNASAuth_RunBlocking` keeps the old `0x20` resumable frame (`ra` at `+0`, `s0` at `+0x10`)
//! and its two back-edge heads (`0x2560f8`, `0x256138`): the adapter accepts those resumes with
//! `this` spilled in `s0` and the frame still open, as the old twin does; the loop state itself
//! is Rust locals.
//!
//! `DNASAuth_UpdateLoadConfig` reads the 4-byte XOR key from `0x4a2ee8` once into a Rust array
//! (the old body copied it to `sp+0` through `lwl`/`lwr` + `swl`/`swr`), and reloads the count
//! word after each buffer byte store because the buffer can alias it.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and register saves
//! (apart from the resumable loop frame and the callee-saved `s0` compatibility value), event
//! back-edge delivery timing (native code charges no cycles, so the event checks remain but are
//! not triggered by the 60 Hz boundary fixtures), and stale argument lanes for callees that do
//! not read them. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DNAS_EMPTY_HOOK: u32 = 0x0025_6250;
const DNAS_START: u32 = 0x0025_6258;
const DNAS_BEGIN_AUTH: u32 = 0x0025_62d0;
const DNAS_FREE_BUFFERS: u32 = 0x0025_63a8;
const DNAS_UPDATE: u32 = 0x0025_63f8;
const DNAS_UPDATE_OVERLAY: u32 = 0x0025_6460;
const DNAS_UPDATE_CONFIG: u32 = 0x0025_6510;
const DNAS_UPDATE_AUTH: u32 = 0x0025_65e0;
const DNAS_DTOR: u32 = 0x0025_61e0;
const FE_STATE_AUTH_DNAS_CTOR: u32 = 0x0025_61b8;

const OPERATOR_NEW_317D70: u32 = 0x0031_7d70;
const OPERATOR_NEW_317E30: u32 = 0x0031_7e30;
const DELETE_317E50: u32 = 0x0031_7e50;
const FREE_317E98: u32 = 0x0031_7e98;

const CALL_3E5928: u32 = 0x003e_5928;
const CALL_3E52B0: u32 = 0x003e_52b0;
const MEMSET_3E6448: u32 = 0x003e_6448;
const USTR_NCPY_3DBE20: u32 = 0x003d_be20;
const FILE_LOAD_3DF748: u32 = 0x003d_f748;
const FILE_DONE_3DF980: u32 = 0x003d_f980;
const FILE_RESULT_3DF9D8: u32 = 0x003d_f9d8;
const GET_MAC_3F3F78: u32 = 0x003f_3f78;
const STRCPY_4166F4: u32 = 0x0041_66f4;
const DNAS_LOAD_3FCFD8: u32 = 0x003f_cfd8;
const DNAS_CALL_3FD0D8: u32 = 0x003f_d0d8;
const DNAS_UPDATE_3FD100: u32 = 0x003f_d100;
const DNAS_EXIT_3FD128: u32 = 0x003f_d128;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `DNASAuth`: state (`+0`: 1 overlay, 2 config, 4 auth, 5 done), buffer block (`+4`), load
/// size (`+8`), config buffer (`+0xc`), entry count (`+0x10`), release handle (`+0x14`),
/// current file (`+0x18`), done flag (`+0x1c`), `Start` argument (`+0x20`) and the release
/// request block at `+0x24`.
const DNAS_STATE: u32 = 0x0;
const DNAS_BLOCK: u32 = 0x4;
const DNAS_SIZE: u32 = 0x8;
const DNAS_CONFIG_BUF: u32 = 0xc;
const DNAS_ENTRY_COUNT: u32 = 0x10;
const DNAS_RELEASE: u32 = 0x14;
const DNAS_FILE: u32 = 0x18;
const DNAS_DONE_FLAG: u32 = 0x1c;
const DNAS_START_ARG: u32 = 0x20;
const DNAS_REQUEST: u32 = 0x24;

/// The fields of the request block filled by `DNASAuth_BeginAuth`.
const REQ_HEADER_0: u32 = 0x6c;
const REQ_HEADER_1: u32 = 0x70;
const REQ_ID_DATA: u32 = 0x74;
const REQ_ID_LEN: u32 = 0x84;
const REQ_ZERO_8C: u32 = 0x8c;
const REQ_ZERO_90: u32 = 0x90;
const REQ_MAC_STRING: u32 = 0x98;
const REQ_CONSOLE_ID: u32 = 0xa8;
const REQ_CONSOLE_HALF: u32 = 0xb0;
const REQ_CONSOLE_BYTE: u32 = 0xb2;
const REQ_ZERO_B8: u32 = 0xb8;
const REQ_ARG_BC: u32 = 0xbc;
const REQ_FLAG_C0: u32 = 0xc0;

/// The three release strings and their source strings (`DNASAuth_UpdateAuth`).
const AUTH_RESULT: u32 = 0xc4;
const AUTH_RESULT_SIZE: u32 = 0x38c;
const AUTH_STRING_0: u32 = 0x450;
const AUTH_STRING_1: u32 = 0x650;
const AUTH_STRING_2: u32 = 0x850;
const AUTH_SOURCE_0: u32 = 0xcc;
const AUTH_SOURCE_1: u32 = 0x10c;
const AUTH_SOURCE_2: u32 = 0x20c;

/// GP-relative constant copied into the request block (`gp - 0x218`), the console id string
/// at `0x4803f8` ("SLUS_20772") and the XOR key word at `0x4a2ee8`.
const GP_ID_DATA: u32 = 0x218;
const CONSOLE_ID_STRING: u32 = 0x0048_03f8;
const XOR_KEY: u32 = 0x004a_2ee8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call a guest function with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and
/// return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The old `DNASAuth_RunBlocking` frame: `sp -= 0x20`.
const RUN_FRAME: u32 = 0x20;
const RUN_ENTRY: u32 = 0x0025_60b0;
const RUN_END: u32 = 0x0025_6188;
const RUN_UPDATE_A_HEAD: u32 = 0x0025_60f8;
const RUN_UPDATE_B_HEAD: u32 = 0x0025_6138;

fn open_frame(c: &mut Cpu, size: u32) -> u32 {
    let frame = (c.g[SP][0] as u32).wrapping_sub(size);
    c.g[SP][0] = sx(frame);
    frame
}

// --- Units. ------------------------------------------------------------------------------------

/// `void DNASAuth_Init(DNASAuth* self)` (0x256228): clear the state word and the +4..+0x14
/// words, and set the +0x18 handle word to -1. Leaves -1 in `v0`.
pub fn dnasauth_init(c: &mut Cpu, this: u32) {
    c.sw(this, 0);
    c.sw(this.wrapping_add(0x18), 0xffff_ffff);
    for off in [0x4u32, 0x8, 0xc, 0x10, 0x14] {
        c.sw(this.wrapping_add(off), 0);
    }
}

/// `void DNASAuth_EmptyHook()` (0x256250): straight-line empty hook.
pub fn dnas_auth_empty_hook(_c: &mut Cpu) {}

/// `void DNASAuth_dtor(DNASAuth* self, int flags)` (0x2561e0): run the empty hook, then free
/// `self` through operator delete when bit 0 of the full 64-bit `flags` is set.
pub fn dnas_auth_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    let _ = call_full(
        c,
        DNAS_EMPTY_HOOK,
        [sx(this) as u64, flags, 0, 0, 0, 0, 0, 0],
    )?;
    if (flags & 1) != 0 {
        let _ = call_full(c, DELETE_317E50, [sx(this) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void DNASAuth_Start(DNASAuth* self, int arg)` (0x256258): record `arg`, clear the buffer
/// pointers, allocate the 0x195000-byte block and load the DNAS data file into `+0x18`.
pub fn dnas_auth_start(c: &mut Cpu, this: u32, arg: u32) -> R<()> {
    c.sw(this.wrapping_add(DNAS_START_ARG), arg as u64);
    c.sw(this.wrapping_add(DNAS_RELEASE), 0);
    c.sw(this.wrapping_add(DNAS_DONE_FLAG), 0);
    c.sw(this.wrapping_add(DNAS_STATE), 1);
    let block = call_full(
        c,
        OPERATOR_NEW_317E30,
        [0x19_5000, 0x4a_2ee0, 0x0400_0100, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(DNAS_BLOCK), block);
    let file = call_full(
        c,
        FILE_LOAD_3DF748,
        [0x0048_03e8, block, 0x19_5000, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(DNAS_FILE), file);
    Ok(())
}

/// `void DNASAuth_BeginAuth(DNASAuth* self)` (0x2562d0): clear the 0xa0-byte request block,
/// copy the two header words, the GP-relative id data and the console id string, set state 4
/// and start the release call.
pub fn dnas_auth_begin_auth(c: &mut Cpu, this: u32) -> R<()> {
    c.sw(this.wrapping_add(DNAS_DONE_FLAG), 0);
    let request = this.wrapping_add(DNAS_REQUEST);
    let _ = call_full(
        c,
        MEMSET_3E6448,
        [sx(request) as u64, 0, 0xa0, 0, 0, 0, 0, 0],
    )?;
    let header0 = c.lw(this.wrapping_add(DNAS_CONFIG_BUF));
    let header1 = c.lw(this.wrapping_add(DNAS_ENTRY_COUNT));
    c.sw(this.wrapping_add(REQ_HEADER_0), header0);
    c.sw(this.wrapping_add(REQ_HEADER_1), header1);
    c.sw(this.wrapping_add(REQ_ZERO_90), 0);
    c.sw(this.wrapping_add(REQ_ZERO_8C), 0);
    let gp = c.g[GP][0] as u32;
    let id = Addr(gp.wrapping_sub(GP_ID_DATA)).read_u64_unaligned(c);
    Addr(this.wrapping_add(REQ_ID_DATA)).write_u64_unaligned(c, id);
    c.sw(this.wrapping_add(REQ_ID_LEN), 8);
    let mac = call_full(c, GET_MAC_3F3F78, [8, 0, 0, 0, 0, 0, 0, 0])?;
    let mac_dst = this.wrapping_add(REQ_MAC_STRING);
    let _ = call_full(
        c,
        STRCPY_4166F4,
        [sx(mac_dst) as u64, mac, 0, 0, 0, 0, 0, 0],
    )?;
    let console_id = Addr(CONSOLE_ID_STRING).read_u64_unaligned(c);
    let console_half = c.lh(CONSOLE_ID_STRING.wrapping_add(8));
    let console_byte = c.lb(CONSOLE_ID_STRING.wrapping_add(0xa));
    Addr(this.wrapping_add(REQ_CONSOLE_ID)).write_u64_unaligned(c, console_id);
    c.sh(this.wrapping_add(REQ_CONSOLE_HALF), console_half);
    c.sb(this.wrapping_add(REQ_CONSOLE_BYTE), console_byte);
    c.sw(this.wrapping_add(REQ_ZERO_B8), 0);
    let sent = c.lw(this.wrapping_add(DNAS_START_ARG));
    c.sw(this.wrapping_add(DNAS_STATE), 4);
    c.sw(this.wrapping_add(REQ_ARG_BC), sent);
    c.sw(this.wrapping_add(REQ_FLAG_C0), 1);
    let _ = call_full(
        c,
        DNAS_CALL_3FD0D8,
        [sx(request) as u64, 4, 1, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void DNASAuth_FreeBuffers(DNASAuth* self)` (0x2563a8): free the buffer at `+0xc` (if any),
/// clear it, then free the block at `+4` (if any) and clear that too.
pub fn dnas_auth_free_buffers(c: &mut Cpu, this: u32) -> R<()> {
    let first = c.lw(this.wrapping_add(DNAS_CONFIG_BUF));
    if first != 0 {
        let _ = call_full(c, FREE_317E98, [first, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(DNAS_CONFIG_BUF), 0);
    }
    let second = c.lw(this.wrapping_add(DNAS_BLOCK));
    if second != 0 {
        let _ = call_full(c, FREE_317E98, [second, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(DNAS_BLOCK), 0);
    }
    Ok(())
}

/// `void DNASAuth_Update(DNASAuth* self)` (0x2563f8): dispatch on the unsigned state word
/// (`< 6` through the jump table at `0x480410`: 1 overlay, 2 config, 4 auth; 0/3/5 and larger
/// values do nothing).
pub fn dnas_auth_update(c: &mut Cpu, this: u32) -> R<()> {
    let state = c.lw(this);
    if state < 6 {
        let call = match state as u32 {
            1 => Some(DNAS_UPDATE_OVERLAY),
            2 => Some(DNAS_UPDATE_CONFIG),
            4 => Some(DNAS_UPDATE_AUTH),
            _ => None,
        };
        if let Some(target) = call {
            let _ = call_full(c, target, [sx(this) as u64, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

/// `void DNASAuth_UpdateLoadOverlay(DNASAuth* self)` (0x256460): once the overlay load is
/// done (answer exactly 1 in full 64 bits), read its size into `+8`; with a non-null block
/// and positive size call the DNAS load and, when it does not report a negative result,
/// allocate `+0xc`, start the config load into `+0x18` and set state 2.
pub fn dnas_auth_update_load_overlay(c: &mut Cpu, this: u32) -> R<()> {
    let file = c.lw(this.wrapping_add(DNAS_FILE));
    let done = call_full(c, FILE_DONE_3DF980, [file, 0, 0, 0, 0, 0, 0, 0])?;
    if done != 1 {
        return Ok(());
    }
    let file = c.lw(this.wrapping_add(DNAS_FILE));
    let size_at = this.wrapping_add(DNAS_SIZE);
    c.sw(size_at, 0);
    let _ = call_full(
        c,
        FILE_RESULT_3DF9D8,
        [file, 0, sx(size_at) as u64, 0, 0, 0, 0, 0],
    )?;
    let block = c.lw(this.wrapping_add(DNAS_BLOCK));
    if block == 0 {
        return Ok(());
    }
    let size = c.lw(size_at);
    if (size as i64) <= 0 {
        return Ok(());
    }
    let loaded = call_full(c, DNAS_LOAD_3FCFD8, [block, size, 0, 0, 0, 0, 0, 0])?;
    if (loaded as i64) < 0 {
        return Ok(());
    }
    let config = call_full(
        c,
        OPERATOR_NEW_317E30,
        [0x1_0000, 0x0048_0428, 0x0400_0100, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(DNAS_CONFIG_BUF), config);
    let file = call_full(
        c,
        FILE_LOAD_3DF748,
        [0x0048_0438, config, 0x1_0000, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(DNAS_FILE), file);
    c.sw(this.wrapping_add(DNAS_STATE), 2);
    Ok(())
}

/// `void DNASAuth_UpdateLoadConfig(DNASAuth* self)` (0x256510): once the config load is done,
/// read the entry count into `+0x10`; with a non-null buffer and a positive count set state
/// 3 and XOR the count bytes of the buffer with the 4-byte key at `0x4a2ee8` (reloading the
/// count word after every byte store, as the buffer can alias it).
pub fn dnas_auth_update_load_config(c: &mut Cpu, this: u32) -> R<()> {
    let file = c.lw(this.wrapping_add(DNAS_FILE));
    let done = call_full(c, FILE_DONE_3DF980, [file, 0, 0, 0, 0, 0, 0, 0])?;
    if done != 1 {
        return Ok(());
    }
    let file = c.lw(this.wrapping_add(DNAS_FILE));
    let count_at = this.wrapping_add(DNAS_ENTRY_COUNT);
    c.sw(count_at, 0);
    let _ = call_full(
        c,
        FILE_RESULT_3DF9D8,
        [file, 0, sx(count_at) as u64, 0, 0, 0, 0, 0],
    )?;
    let buffer = c.lw(this.wrapping_add(DNAS_CONFIG_BUF));
    if buffer == 0 {
        return Ok(());
    }
    if (c.lw(count_at) as i64) <= 0 {
        return Ok(());
    }
    c.sw(this.wrapping_add(DNAS_STATE), 3);
    let key = (c.lw(XOR_KEY) as u32).to_le_bytes();
    let mut p = buffer as u32;
    let mut i: u32 = 0;
    loop {
        let b = c.lbu(p) as u8;
        c.sb(p, (b ^ key[(i & 3) as usize]) as u64);
        let limit = c.lw(count_at) as i64;
        let next = (i.wrapping_add(1) as i32) as i64;
        p = p.wrapping_add(1);
        i = i.wrapping_add(1);
        if !(next < limit) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0025_6590);
        }
    }
    Ok(())
}

/// `void DNASAuth_UpdateAuth(DNASAuth* self)` (0x2565e0): run the release update step
/// (`0x3fd100`); when it answers zero in full 64 bits, clear the 0x38c-byte result block, run
/// the release exit (`0x3fd128`), clear the three string lengths, copy the three source
/// strings, store release ok/busy at `+0x1c` from the full 64-bit exit answer and set state 5.
pub fn dnas_auth_update_auth(c: &mut Cpu, this: u32) -> R<()> {
    let release = c.lw(this.wrapping_add(DNAS_RELEASE));
    let busy = call_full(c, DNAS_UPDATE_3FD100, [release, 0, 0, 0, 0, 0, 0, 0])?;
    if busy != 0 {
        return Ok(());
    }
    let result = this.wrapping_add(AUTH_RESULT);
    let _ = call_full(
        c,
        MEMSET_3E6448,
        [sx(result) as u64, 0, AUTH_RESULT_SIZE as u64, 0, 0, 0, 0, 0],
    )?;
    let string0 = this.wrapping_add(AUTH_STRING_0);
    let string1 = this.wrapping_add(AUTH_STRING_1);
    let string2 = this.wrapping_add(AUTH_STRING_2);
    let exit = call_full(
        c,
        DNAS_EXIT_3FD128,
        [sx(result) as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.sh(string0, 0);
    c.sh(string1, 0);
    c.sh(string2, 0);
    let _ = call_full(
        c,
        USTR_NCPY_3DBE20,
        [
            sx(string0) as u64,
            sx(this.wrapping_add(AUTH_SOURCE_0)) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let _ = call_full(
        c,
        USTR_NCPY_3DBE20,
        [
            sx(string1) as u64,
            sx(this.wrapping_add(AUTH_SOURCE_1)) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let _ = call_full(
        c,
        USTR_NCPY_3DBE20,
        [
            sx(string2) as u64,
            sx(this.wrapping_add(AUTH_SOURCE_2)) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    if exit != 0 {
        c.sw(this.wrapping_add(DNAS_DONE_FLAG), 0);
    } else {
        c.sw(this.wrapping_add(DNAS_DONE_FLAG), 1);
    }
    c.sw(this.wrapping_add(DNAS_STATE), 5);
    Ok(())
}

// --- DNASAuth_RunBlocking. ---------------------------------------------------------------------

fn dnas_run_finish(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(0x10));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(RUN_FRAME));
    c.pc = ra as u32;
}

/// The first loop body (`0x2560f8`): update, two service calls, then check `state < 3` at
/// `0x256114` with the back-edge event check at the loop head. `at_body` resumes directly at
/// the body after an event unwind.
fn dnas_run_update_a(c: &mut Cpu, this: u64, at_body: bool) -> R<()> {
    let mut at_body = at_body;
    loop {
        if !at_body {
            if !((c.lw(this as u32) as i64) < 3) {
                break;
            }
            c.g[S0][0] = this;
            if back_edge_unwinds(c, RUN_UPDATE_A_HEAD) {
                return Err(Unwound);
            }
        }
        at_body = false;
        let _ = call_full(c, DNAS_UPDATE, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, CALL_3E5928, [0; 8])?;
        let _ = call_full(c, CALL_3E52B0, [1, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// The second loop body (`0x256138`): update, two service calls, then check `state != 5` at
/// `0x256154` with the back-edge event check at the loop head.
fn dnas_run_update_b(c: &mut Cpu, this: u64, at_body: bool) -> R<()> {
    let mut at_body = at_body;
    loop {
        if !at_body {
            let state = c.lw(this as u32);
            if (state ^ 5) == 0 {
                break;
            }
            c.g[S0][0] = this;
            if back_edge_unwinds(c, RUN_UPDATE_B_HEAD) {
                return Err(Unwound);
            }
        }
        at_body = false;
        let _ = call_full(c, DNAS_UPDATE, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, CALL_3E5928, [0; 8])?;
        let _ = call_full(c, CALL_3E52B0, [1, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

fn dnas_run_tail(c: &mut Cpu, this: u64, frame: u32) -> R<()> {
    let _ = call_full(c, DNAS_FREE_BUFFERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
    if this != 0 {
        let _ = call_full(c, DNAS_DTOR, [this, 3, 0, 0, 0, 0, 0, 0])?;
    }
    dnas_run_finish(c, frame);
    Ok(())
}

/// `void DNASAuth_RunBlocking()` (0x2560b0): create and start the auth object, loop it until
/// state 3 (`UpdateLoadOverlay` -> `UpdateLoadConfig`), `BeginAuth`, loop until state 5
/// (`UpdateAuth`), free the buffers, destroy the object if set, restore frame and return.
pub fn dnas_auth_run_blocking(c: &mut Cpu) -> R<()> {
    let frame = open_frame(c, RUN_FRAME);
    let ra = c.g[RA][0];
    c.sq(S0, frame.wrapping_add(0x10));
    c.sd(frame, ra);
    let obj = call_full(
        c,
        OPERATOR_NEW_317D70,
        [0xa50, 0x004a_2ec8, 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let this = call_full(c, FE_STATE_AUTH_DNAS_CTOR, [obj, 0, 0, 0, 0, 0, 0, 0])?;
    c.g[S0][0] = this;
    let _ = call_full(c, DNAS_START, [this, 0, 0, 0, 0, 0, 0, 0])?;
    dnas_run_update_a(c, this, false)?;
    let _ = call_full(c, DNAS_BEGIN_AUTH, [this, 0, 0, 0, 0, 0, 0, 0])?;
    dnas_run_update_b(c, this, false)?;
    dnas_run_tail(c, this, frame)
}

fn dnas_auth_run_resume(c: &mut Cpu) -> R<()> {
    let frame = c.g[SP][0] as u32;
    let this = c.g[S0][0];
    match c.pc {
        RUN_UPDATE_A_HEAD => {
            dnas_run_update_a(c, this, true)?;
            let _ = call_full(c, DNAS_BEGIN_AUTH, [this, 0, 0, 0, 0, 0, 0, 0])?;
            dnas_run_update_b(c, this, false)?;
        }
        RUN_UPDATE_B_HEAD => {
            dnas_run_update_b(c, this, true)?;
        }
        _ => {}
    }
    dnas_run_tail(c, this, frame)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_dnasauth_init(c: &mut Cpu) {
    dnasauth_init(c, arg(c, 0));
    c.g[V0][0] = u64::MAX;
    ret(c);
}

fn a_dnas_auth_run_blocking(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        RUN_ENTRY => {
            let _ = dnas_auth_run_blocking(c);
        }
        RUN_UPDATE_A_HEAD | RUN_UPDATE_B_HEAD => {
            let _ = dnas_auth_run_resume(c);
        }
        _ => c.jump_out(pc, RUN_ENTRY, RUN_END),
    }
}

fn a_dnas_auth_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_auth_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_dnas_auth_empty_hook(c: &mut Cpu) {
    dnas_auth_empty_hook(c);
    ret(c);
}

fn a_dnas_auth_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_auth_start(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dnas_auth_begin_auth(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_auth_begin_auth(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dnas_auth_free_buffers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_auth_free_buffers(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dnas_auth_update(c: &mut Cpu) {
    if c.pc != 0x0025_63f8 {
        let pc = c.pc;
        c.jump_out(pc, 0x0025_63f8, 0x0025_6460);
        return;
    }
    let ra = c.g[RA][0];
    let r = dnas_auth_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dnas_auth_update_load_overlay(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_auth_update_load_overlay(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dnas_auth_update_load_config(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_auth_update_load_config(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dnas_auth_update_auth(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_auth_update_auth(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_6228, a_dnasauth_init, "DNASAuth_Init"),
    (
        0x0025_60b0,
        a_dnas_auth_run_blocking,
        "DNASAuth_RunBlocking",
    ),
    (0x0025_61e0, a_dnas_auth_dtor, "DNASAuth_dtor"),
    (0x0025_6250, a_dnas_auth_empty_hook, "DNASAuth_EmptyHook"),
    (0x0025_6258, a_dnas_auth_start, "DNASAuth_Start"),
    (0x0025_62d0, a_dnas_auth_begin_auth, "DNASAuth_BeginAuth"),
    (
        0x0025_63a8,
        a_dnas_auth_free_buffers,
        "DNASAuth_FreeBuffers",
    ),
    (0x0025_63f8, a_dnas_auth_update, "DNASAuth_Update"),
    (
        0x0025_6460,
        a_dnas_auth_update_load_overlay,
        "DNASAuth_UpdateLoadOverlay",
    ),
    (
        0x0025_6510,
        a_dnas_auth_update_load_config,
        "DNASAuth_UpdateLoadConfig",
    ),
    (0x0025_65e0, a_dnas_auth_update_auth, "DNASAuth_UpdateAuth"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `dnasauth`).
    const GATE: u32 = DATA + 0x2770;
    const MAGIC: u32 = 0x5e21_0008;

    // Callee-control mailboxes: DATA + 0x10000 .. 0x10100.
    const CTRL: u32 = DATA + 0x10000;
    const MB_DONE: u32 = CTRL;
    const MB_SIZE: u32 = CTRL + 0x8;
    const MB_LOAD: u32 = CTRL + 0x10;
    const MB_NEW: u32 = CTRL + 0x18;
    const MB_FILE: u32 = CTRL + 0x20;
    const MB_MAC: u32 = CTRL + 0x28;
    const MB_PTR2: u32 = CTRL + 0x30;
    const MB_FLAG: u32 = CTRL + 0x38;

    // Fixture objects and buffers: DATA + 0x20000 .. 0x34000.
    const OBJ: u32 = DATA + 0x20000;
    const BUF: u32 = DATA + 0x30000;
    const BUF2: u32 = DATA + 0x32000;

    // --- Gated fake callees. -------------------------------------------------------------------

    /// Store the fake answer, clear the caller-saved argument lanes the old bodies do not
    /// set up for the next callee, and return to `ra`.
    fn finish(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn ans_new(c: &mut Cpu) {
        let v = c.bus.read64(MB_NEW);
        finish(c, v);
    }

    fn ans_file(c: &mut Cpu) {
        let v = c.bus.read64(MB_FILE);
        finish(c, v);
    }

    fn ans_zero(c: &mut Cpu) {
        finish(c, 0);
    }

    fn ans_done(c: &mut Cpu) {
        let v = c.bus.read64(MB_DONE);
        finish(c, v);
    }

    fn ans_size(c: &mut Cpu) {
        let out = c.g[A2][0] as u32;
        let v = c.bus.read64(MB_SIZE);
        c.sw(out, v);
        finish(c, 1);
    }

    fn ans_load(c: &mut Cpu) {
        let v = c.bus.read64(MB_LOAD);
        finish(c, v);
    }

    fn ans_mac(c: &mut Cpu) {
        let v = c.bus.read64(MB_MAC);
        finish(c, v);
    }

    fn ans_flag(c: &mut Cpu) {
        let v = c.bus.read64(MB_FLAG);
        finish(c, v);
    }

    fn ans_ptr2(c: &mut Cpu) {
        let v = c.bus.read64(MB_PTR2);
        finish(c, v);
    }

    fn ans_new_run(c: &mut Cpu) {
        let v = c.bus.read64(MB_NEW);
        finish(c, v);
    }

    fn ans_ctor(c: &mut Cpu) {
        let v = c.g[A0][0];
        finish(c, v);
    }

    fn ans_update_run(c: &mut Cpu) {
        let p = c.g[A0][0] as u32;
        let next = c.lw(p).wrapping_add(1) as u32;
        c.sw(p, next as u64);
        finish(c, 0);
    }

    fn ans_memset(c: &mut Cpu) {
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0];
        let count = c.g[A2][0] as i32;
        if count > 0 {
            for i in 0..count as u32 {
                c.sb(dst.wrapping_add(i), val);
            }
        }
        finish(c, 0);
    }

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, $ans:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                $ans(c);
            }
        };
    }

    gated_fake!(fake_317d70, s10, f_00317d70__generated, ans_new_run);
    gated_fake!(fake_317e30, s10, f_00317e30__generated, ans_new);
    gated_fake!(fake_317e50, s10, f_00317e50__generated, ans_zero);
    gated_fake!(fake_317e98, s10, f_00317e98__generated, ans_zero);
    gated_fake!(fake_2561b8, s06, f_002561b8__generated, ans_ctor);
    gated_fake!(fake_2561e0, s06, f_002561e0__generated, ans_zero);
    gated_fake!(fake_256250, s06, f_00256250__generated, ans_zero);
    gated_fake!(fake_256258, s06, f_00256258__generated, ans_zero);
    gated_fake!(fake_2562d0, s06, f_002562d0__generated, ans_zero);
    gated_fake!(fake_2563a8, s06, f_002563a8__generated, ans_zero);
    gated_fake!(fake_2563f8, s06, f_002563f8__generated, ans_update_run);
    gated_fake!(fake_256460, s06, f_00256460__generated, ans_zero);
    gated_fake!(fake_256510, s06, f_00256510__generated, ans_zero);
    gated_fake!(fake_2565e0, s06, f_002565e0__generated, ans_zero);
    gated_fake!(fake_3e5928, s14, f_003e5928__generated, ans_zero);
    gated_fake!(fake_3e52b0, s14, f_003e52b0__generated, ans_zero);
    gated_fake!(fake_3e6448, s14, f_003e6448__generated, ans_memset);
    gated_fake!(fake_3dbe20, s14, f_003dbe20__generated, ans_zero);
    gated_fake!(fake_3df748, s14, f_003df748__generated, ans_file);
    gated_fake!(fake_3df980, s14, f_003df980__generated, ans_done);
    gated_fake!(fake_3df9d8, s14, f_003df9d8__generated, ans_size);
    gated_fake!(fake_3f3f78, s14, f_003f3f78__generated, ans_mac);
    gated_fake!(fake_3fcfd8, s15, f_003fcfd8__generated, ans_load);
    gated_fake!(fake_3fd0d8, s15, f_003fd0d8__generated, ans_ptr2);
    gated_fake!(fake_3fd100, s15, f_003fd100__generated, ans_flag);
    gated_fake!(fake_3fd128, s15, f_003fd128__generated, ans_ptr2);
    gated_fake!(fake_4166f4, s15, f_004166f4__generated, ans_zero);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_317d70,
                prev_cell(fake_317d70),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_317e30,
                prev_cell(fake_317e30),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_317e50,
                prev_cell(fake_317e50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_317e98,
                prev_cell(fake_317e98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002561B8),
                fake_2561b8,
                prev_cell(fake_2561b8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002561E0),
                fake_2561e0,
                prev_cell(fake_2561e0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256250),
                fake_256250,
                prev_cell(fake_256250),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256258),
                fake_256258,
                prev_cell(fake_256258),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002562D0),
                fake_2562d0,
                prev_cell(fake_2562d0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002563A8),
                fake_2563a8,
                prev_cell(fake_2563a8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002563F8),
                fake_2563f8,
                prev_cell(fake_2563f8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256460),
                fake_256460,
                prev_cell(fake_256460),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256510),
                fake_256510,
                prev_cell(fake_256510),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002565E0),
                fake_2565e0,
                prev_cell(fake_2565e0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5928),
                fake_3e5928,
                prev_cell(fake_3e5928),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E52B0),
                fake_3e52b0,
                prev_cell(fake_3e52b0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_3e6448,
                prev_cell(fake_3e6448),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DBE20),
                fake_3dbe20,
                prev_cell(fake_3dbe20),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF748),
                fake_3df748,
                prev_cell(fake_3df748),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF980),
                fake_3df980,
                prev_cell(fake_3df980),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF9D8),
                fake_3df9d8,
                prev_cell(fake_3df9d8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F3F78),
                fake_3f3f78,
                prev_cell(fake_3f3f78),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FCFD8),
                fake_3fcfd8,
                prev_cell(fake_3fcfd8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD0D8),
                fake_3fd0d8,
                prev_cell(fake_3fd0d8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD100),
                fake_3fd100,
                prev_cell(fake_3fd100),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD128),
                fake_3fd128,
                prev_cell(fake_3fd128),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_4166f4,
                prev_cell(fake_4166f4),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    fn setup_init(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x256228, 0);
        c.pc = 0x0025_6228;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        let obj = OBJ + 0x40 * (seed % 4);
        fill(c, &mut r, obj, 0x20 / 4);
        c.g[A0][0] = sx(obj);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_empty_hook(c: &mut Cpu, seed: u32) {
        let _r = fakes::machine(c, seed, MAGIC as u64 ^ 0x256250, 0);
        c.pc = 0x0025_6250;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.g[A0][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_run_blocking(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2560b0, 0);
        c.pc = 0x0025_60b0;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.g[A0][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        arm(c);
        let new_v: u64 = match seed % 12 {
            11 => 0,
            10 => 0x0000_0001_0000_0000,
            _ => sx(OBJ) as u64,
        };
        c.bus.write64(MB_NEW, new_v);
        if seed % 12 < 10 {
            fill(c, &mut r, OBJ, 0x20 / 4);
            let init = (seed / 12) % 6;
            c.bus.write32(OBJ, init);
        }
    }

    fn setup_dtor(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2561e0, 0);
        c.pc = 0x0025_61e0;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        fill(c, &mut r, OBJ, 0x20 / 4);
        let flags: u64 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xffff_ffff_ffff_ffff,
            5 => 0x0000_0001_0000_0001,
            6 => 0x0000_0001_0000_0000,
            _ => (r.next_u32() as u64) | ((r.next_u32() as u64) << 32),
        };
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = flags;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_start(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x256258, 0);
        c.pc = 0x0025_6258;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        fill(c, &mut r, OBJ, 0x40 / 4);
        let new_v: u64 = match seed % 5 {
            0 => 0,
            1 => sx(BUF) as u64,
            _ => sx(BUF + 4 * (seed % 8)) as u64,
        };
        c.bus.write64(MB_NEW, new_v);
        let file_v: u64 = match seed % 4 {
            0 => 0,
            1 => 0xffff_ffff_ffff_ffff,
            2 => 0x0000_0001_0000_0001,
            _ => r.next_u32() as u64,
        };
        c.bus.write64(MB_FILE, file_v);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_begin_auth(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2562d0, 0);
        c.pc = 0x0025_62d0;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        elf_image(c);
        arm(c);
        fill(c, &mut r, OBJ, 0x120 / 4);
        let mac: u64 = match seed % 4 {
            0 => 0,
            1 => 0xffff_ffff_ffff_ffff,
            2 => 0x0000_0001_0000_0000,
            _ => r.next_u32() as u64,
        };
        c.bus.write64(MB_MAC, mac);
        c.bus.write64(MB_PTR2, 0);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_free_buffers(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2563a8, 0);
        c.pc = 0x0025_63a8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        fill(c, &mut r, OBJ, 0x20 / 4);
        let p_c = BUF + 4 * (seed % 4);
        let p_4 = BUF2 + 4 * (seed % 4);
        let (first, second) = match seed % 4 {
            0 => (0, 0),
            1 => (0, p_4),
            2 => (p_c, 0),
            _ => (p_c, p_4),
        };
        c.bus.write32(OBJ.wrapping_add(DNAS_CONFIG_BUF), first);
        c.bus.write32(OBJ.wrapping_add(DNAS_BLOCK), second);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_update(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2563f8, 0);
        c.pc = 0x0025_63f8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        elf_image(c);
        arm(c);
        fill(c, &mut r, OBJ, 0x20 / 4);
        let state: u32 = match seed % 8 {
            0 => 1,
            1 => 2,
            2 => 4,
            3 => 0,
            4 => 3,
            5 => 5,
            6 => (seed / 8).wrapping_add(6),
            _ => [0xffff_ffffu32, 0x8000_0000, 0xffff_fffa][((seed / 8) % 3) as usize],
        };
        c.bus.write32(OBJ, state);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_update_load_overlay(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x256460, 0);
        c.pc = 0x0025_6460;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        fill(c, &mut r, OBJ, 0x40 / 4);
        let kind = seed % 8;
        let block = if kind == 2 { 0 } else { BUF + 4 * (seed % 4) };
        c.bus.write32(OBJ.wrapping_add(DNAS_BLOCK), block);
        c.bus
            .write32(OBJ.wrapping_add(DNAS_FILE), BUF2 + 4 * (seed % 4));
        c.bus.write32(OBJ.wrapping_add(DNAS_SIZE), r.next_u32());
        let done: u64 = match kind {
            0 => 0,
            1 => 0x0000_0001_0000_0001,
            _ => 1,
        };
        c.bus.write64(MB_DONE, done);
        let size: u32 = match kind {
            2 | 3 => 0,
            4 => 0xffff_ffff,
            5 | 6 => 1 + (seed % 4) as u32,
            _ => (r.next_u32() & 0x7fff) | 1,
        };
        c.bus.write64(MB_SIZE, size as u64);
        let load: u64 = match kind {
            5 => {
                if seed % 16 == 5 {
                    0xffff_ffff_ffff_ffff
                } else {
                    0xffff_ffff_0000_0000
                }
            }
            6 => 0,
            _ => (r.next_u32() as u64) | 1,
        };
        c.bus.write64(MB_LOAD, load);
        let newp: u64 = if seed % 2 == 0 {
            0
        } else {
            sx(BUF + 0x80 + 4 * (seed % 4)) as u64
        };
        c.bus.write64(MB_NEW, newp);
        let file: u64 = match seed % 3 {
            0 => 0,
            1 => 0x0000_0001_0000_0001,
            _ => sx(BUF2 + 4 * (seed % 4)) as u64,
        };
        c.bus.write64(MB_FILE, file);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_update_load_config(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x256510, 0);
        c.pc = 0x0025_6510;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        elf_image(c);
        arm(c);
        fill(c, &mut r, OBJ, 0x40 / 4);
        fill(c, &mut r, BUF, 0x40 / 4);
        let kind = seed % 8;
        let buffer = if kind == 2 { 0 } else { BUF + 4 * (seed % 4) };
        c.bus.write32(OBJ.wrapping_add(DNAS_CONFIG_BUF), buffer);
        c.bus
            .write32(OBJ.wrapping_add(DNAS_FILE), BUF2 + 4 * (seed % 4));
        c.bus
            .write32(OBJ.wrapping_add(DNAS_ENTRY_COUNT), r.next_u32());
        let done: u64 = match kind {
            0 => 0,
            1 => 0x0000_0001_0000_0001,
            _ => 1,
        };
        c.bus.write64(MB_DONE, done);
        let count: u32 = match kind {
            2 | 3 => 0,
            4 => 0xffff_ffff,
            5 => 1,
            6 => 2 + (seed % 3) as u32,
            _ => 4 + (seed % 5) as u32,
        };
        c.bus.write64(MB_SIZE, count as u64);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn setup_update_auth(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2565e0, 0);
        c.pc = 0x0025_65e0;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        fill(c, &mut r, OBJ, 0x900 / 4);
        let busy: u64 = match seed % 6 {
            0 => 0,
            1 => 0x0000_0001_0000_0000,
            2 => 0xffff_ffff_ffff_ffff,
            3 => 0x0000_0001_0000_0001,
            _ => 0,
        };
        c.bus.write64(MB_FLAG, busy);
        let result: u64 = match (seed / 6) % 6 {
            0 => 0,
            1 => 0x0000_0001_0000_0000,
            2 => 0xffff_ffff_ffff_ffff,
            3 => 0x0000_0001_0000_0001,
            4 => (r.next_u32() as u64) | 1,
            _ => 0,
        };
        c.bus.write64(MB_PTR2, result);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    // --- Boundary tests. -----------------------------------------------------------------------

    // Branches: leaf; every store at +0, +0x18 and +4..+0x14 on a prefilled (random) object.
    #[test]
    fn dnasauth_init_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s06::f_00256228__generated,
            a_dnasauth_init,
            32,
            &setup_init,
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: leaf; returns to ra with no memory writes and no calls.
    #[test]
    fn dnas_auth_empty_hook_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s06::f_00256250__generated,
            a_dnas_auth_empty_hook,
            32,
            &setup_empty_hook,
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: operator new returning a normal object, null, and a high-word-only pointer;
    // initial state 0..5: loop A (state < 3) and skip, BeginAuth, loop B (state != 5) with 0/1/2+
    // updates, FreeBuffers, object non-null (dtor) and null (skip dtor). The state word is
    // incremented by the gated Update fake. Event back-edge delivery is not triggered (native
    // code charges no cycles).
    #[test]
    fn dnas_auth_run_blocking_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_002560b0__generated,
            a_dnas_auth_run_blocking,
            96,
            &setup_run_blocking,
        );
    }

    // Branches: EmptyHook always; delete called when bit 0 of the full 64-bit flags is set,
    // skipped otherwise (including high-word-only nonzero flags with bit 0 clear).
    #[test]
    fn dnas_auth_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_002561e0__generated,
            a_dnas_auth_dtor,
            64,
            &setup_dtor,
        );
    }

    // Branches: straight line; both calls (allocator and config load) with zero, full-width and
    // random answers, and every object field store.
    #[test]
    fn dnas_auth_start_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_00256258__generated,
            a_dnas_auth_start,
            48,
            &setup_start,
        );
    }

    // Branches: straight line; clears the request block (memset fake), copies the two header
    // words and the GP-relative id data from the game image, formats/copies the MAC string
    // (full-width answer) and the console id string from .rodata, and starts the release.
    #[test]
    fn dnas_auth_begin_auth_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_002562d0__generated,
            a_dnas_auth_begin_auth,
            48,
            &setup_begin_auth,
        );
    }

    // Branches: +0xc null/non-null and +4 null/non-null (all four combinations), each freed in
    // order and cleared.
    #[test]
    fn dnas_auth_free_buffers_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_002563a8__generated,
            a_dnas_auth_free_buffers,
            48,
            &setup_free_buffers,
        );
    }

    // Branches: state 0..5 through the jump table (0/3/5 no call, 1 overlay, 2 config, 4 auth),
    // and states >= 6 / negative / 0x80000000 skipping the dispatch.
    #[test]
    fn dnas_auth_update_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_002563f8__generated,
            a_dnas_auth_update,
            96,
            &setup_update,
        );
    }

    // Branches: load-not-done (0 and high-word-only value whose low word is 1), done with null
    // block, size <= 0 (0 and -1), load answer negative (low -1 and high-word-negative), zero
    // and positive; allocation/config-load path with zero/full-width/random handles and stores.
    #[test]
    fn dnas_auth_update_load_overlay_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_00256460__generated,
            a_dnas_auth_update_load_overlay,
            80,
            &setup_update_load_overlay,
        );
    }

    // Branches: load-not-done (0 and high-word-only low word 1), done with null buffer,
    // entry count 0 / -1 (no state store) and counts 1..8 (state 3, key bytes cycling through
    // all four positions, byte stores and reloaded count). Event back-edge delivery is not
    // triggered (native code charges no cycles).
    #[test]
    fn dnas_auth_update_load_config_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_00256510__generated,
            a_dnas_auth_update_load_config,
            64,
            &setup_update_load_config,
        );
    }

    // Branches: update step nonzero (including high-word-only) returns with no stores; zero runs
    // the memset, exit, three string copies and ok/busy store from the full 64-bit exit answer
    // (zero, -1, high-word-only nonzero, random), then state 5.
    #[test]
    fn dnas_auth_update_auth_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_002565e0__generated,
            a_dnas_auth_update_auth,
            64,
            &setup_update_auth,
        );
    }
}
