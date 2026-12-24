//! `quadtree_8` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-8`): the memory-card current-port error/free-space wrappers,
//! the free-space text formatter, the save-name copy and the ASCII save-title conversion.
//!
//! The `cPS2MemCard` layout, the gp-relative game object/string table pointers and the vtables
//! stay in guest RAM at their real addresses and layouts, reached through named offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies' (same-unit calls
//! included). The returning wrappers keep the whole 64-bit `v0` of their callee (the `v73`
//! zero test is an unsigned 64-bit compare).
//!
//! `cPS2MemCard_SetState` (0x002c48c0) is native: the state machine's path strings are formatted
//! with the owned `ssx3_game_sys::printf::sprintf_guest_format` core and written to the guest
//! fields (`+0x79`, `+0xf9`) that later states and the update read; only the icon-load path
//! (states 0x28/0x2c/0x30) is a one-call buffer lent to the register-level `AsyncFile_Load`
//! (0x003df690). Event delivery in state 7's slot scan happens at its back edge only (the old
//! register-level re-entry at 0x002c4e60 is gone).
//!
//! `cPS2MemCard_GetStatusString` is native: its text is a Rust value written to `dst` once.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument lanes for callees that ignore them, and incidental scratch register leftovers.
//! Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::{sprintf_guest_format, Arg};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_PORT_ERROR: u32 = 0x002c_51d0;
const GET_FREE_SPACE_FOR_PORT: u32 = 0x002c_5320;
const USTR_FROM_ASCII_2: u32 = 0x002c_2540;
const USTR_SPRINTF: u32 = 0x002c_26d0;
const USTR_TO_ASCII: u32 = 0x002c_2580;
const STRCPY: u32 = 0x0041_66f4;
const STR_HASH: u32 = 0x0031_7670;

// --- Guest layouts and constants. ---------------------------------------------------------------

/// `cPS2MemCard`: current port index (`+0x0c`), per-port stride `0x14`.
const MC_PORT: u32 = 0x0c;
const MC_PORT_STRIDE: u32 = 0x14;
const MC_PORTS: u32 = 0x17c;
const MC_PORT_INFO_STATUS: u32 = 0x08;
const MC_PORT_INFO_FORMATTED: u32 = 0x0c;

/// Port status word of an unformatted card, sign-extended as `lw` leaves it.
const MC_STATUS_NO_FORMAT: u64 = 0xffff_ffff_ffff_fffe;

/// The game object pointer at `gp - 0x848`, its string table at `+0x8c`, and the table's
/// vtable slot 0x20 (`{ i16 delta; i16; u32 fn }`) that localizes a key hash.
const MC_GAME_GP_OFF: u32 = 0x848;
const MC_GAME_STRINGS: u32 = 0x8c;
const MC_STRINGS_FIND: u32 = 0x20;
const MC_KEY_FREE: u32 = 0x0048_61f8;
const MC_BLANK_TEXT: u32 = 0x004a_3968;

/// Save-slot entry stride and directory-name offset from the entry base `+0x1a4`.
const MC_SLOT_STRIDE: u32 = 0x78;
const MC_ENTRIES: u32 = 0x1a4;
const MC_ENTRY_NAME: u32 = 0x0c;

/// ASCII title buffer in `cPS2MemCard`.
const MC_NAME: u32 = 0x58;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Localized string for the free-space key, or its blank-text fallback is handled by the caller.
fn localize_free_space(c: &mut Cpu) -> R<u64> {
    localize_key(c, MC_KEY_FREE)
}

/// Localized string for the key text at `key` (the string table's find slot over the key hash).
fn localize_key(c: &mut Cpu, key: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let game = c.lw(gp.wrapping_sub(MC_GAME_GP_OFF));
    let strings = c.lw((game as u32).wrapping_add(MC_GAME_STRINGS));
    let vtable = c.lw((strings as u32).wrapping_add(4));
    let delta = c.lh((vtable as u32).wrapping_add(MC_STRINGS_FIND));
    let adjusted = sx((strings as u32).wrapping_add(delta as u32));
    let hash = call_full(c, STR_HASH, [sx(key), 0, 0, 0, 0, 0, 0, 0])?;
    let find = c.lw((vtable as u32).wrapping_add(MC_STRINGS_FIND + 4)) as u32;
    call_full(c, find, [adjusted, hash, 0, 0, 0, 0, 0, 0])
}

fn blank_text(c: &mut Cpu, dst_full: u64) -> R<()> {
    let _ = call_full(
        c,
        USTR_FROM_ASCII_2,
        [dst_full, MC_BLANK_TEXT as u64, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cPS2MemCard_v73 (0x2c5230). ---------------------------------------------------------------

/// `bool cPS2MemCard_v73(cPS2MemCard* self)` (0x2c5230): `GetPortError(self, self->port)` is
/// non-zero (the whole 64-bit `v0` compared unsigned against 0).
pub fn c_ps2_mem_card_v73(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let port = c.lw(this.wrapping_add(MC_PORT));
    let answer = call_full(c, GET_PORT_ERROR, [this_full, port, 0, 0, 0, 0, 0, 0])?;
    Ok((0u64 < answer) as u64)
}

// --- cPS2MemCard_GetFreeSpace (0x2c5338). ------------------------------------------------------

/// `int cPS2MemCard_GetFreeSpace(cPS2MemCard* self)` (0x2c5338):
/// `GetFreeSpaceForPort(self, self->port)`, whole 64-bit answer returned.
pub fn c_ps2_mem_card_get_free_space(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let port = c.lw(this.wrapping_add(MC_PORT));
    call_full(
        c,
        GET_FREE_SPACE_FOR_PORT,
        [this_full, port, 0, 0, 0, 0, 0, 0],
    )
}

// --- cPS2MemCard_GetFreeSpaceString (0x2c53e0). ------------------------------------------------

/// `void cPS2MemCard_GetFreeSpaceString(cPS2MemCard* self, int port, u16* dst)` (0x2c53e0): a
/// blank text unless the port's card is formatted with status 0; then the localized
/// "kT_MEMFreePS2" text formatted with the port's free space (a free space not greater than -1
/// as a signed 64-bit word shows as 0).
pub fn c_ps2_mem_card_get_free_space_string(
    c: &mut Cpu,
    this_full: u64,
    port_full: u64,
    dst_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let offset = (port_full as u32).wrapping_mul(MC_PORT_STRIDE);
    let level = this.wrapping_add(offset);
    let formatted = c.lw(level.wrapping_add(MC_PORTS + MC_PORT_INFO_FORMATTED)) != 0;
    if !formatted {
        return blank_text(c, dst_full);
    }
    let status = c.lw(level.wrapping_add(MC_PORTS + MC_PORT_INFO_STATUS));
    if status == MC_STATUS_NO_FORMAT {
        return blank_text(c, dst_full);
    }
    if status != 0 {
        return blank_text(c, dst_full);
    }
    let free_answer = call_full(
        c,
        GET_FREE_SPACE_FOR_PORT,
        [this_full, port_full, 0, 0, 0, 0, 0, 0],
    )?;
    let free = if (-1i64) < (free_answer as i64) {
        free_answer
    } else {
        0
    };
    let localized = localize_free_space(c)?;
    let _ = call_full(c, USTR_SPRINTF, [dst_full, localized, free, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_GetStatusString (0x2c6128). ---------------------------------------------------

const MC_STATUS_KEY_A: u32 = 0x0048_6490;
const MC_STATUS_KEY_B: u32 = 0x0048_64a0;
const MC_STATUS_KEY_C: u32 = 0x0048_64b8;
const MC_STATUS_KEY_D: u32 = 0x0048_64d0;
const MC_STATUS_TEXT_UNITS: usize = 32;
const MC_ENTRY_STATE: u32 = 0x1a4;
const MC_ENTRY_ASCII_NAME: u32 = 0x1f6;

/// Call the virtual slot at `vtable + off` (`{ i16 delta; i16; u32 fn }`) of `this` with
/// `a1` as the second argument.
fn vcall_slot(c: &mut Cpu, this_full: u64, off: u32, a1: u64) -> R<u64> {
    let this = this_full as u32;
    let vtable = c.lw(this) as u32;
    let delta = c.lh(vtable.wrapping_add(off));
    let target = c.lw(vtable.wrapping_add(off + 4)) as u32;
    let a0 = sx(this.wrapping_add(delta as u32));
    call_full(c, target, [a0, a1, 0, 0, 0, 0, 0, 0])
}

/// Up to 32 UTF-16 units of the zero-terminated text at `src`.
fn read_units(c: &mut Cpu, src: u32) -> Vec<u16> {
    let mut out = Vec::new();
    while out.len() < MC_STATUS_TEXT_UNITS {
        let u = c.lhu(src.wrapping_add(2 * out.len() as u32)) as u16;
        if u == 0 {
            break;
        }
        out.push(u);
    }
    out
}

/// `void cPS2MemCard_GetStatusString(cPS2MemCard* self, int i, u16* dst)` (0x2c6128): the
/// localized text for the card's state, or slot `i`'s ASCII name, cut to 32 units, into `dst`.
/// The text is a Rust value and is written to `dst` once (the old body staged it in a stack
/// buffer through two legacy copies).
pub fn c_ps2_mem_card_get_status_string(
    c: &mut Cpu,
    this_full: u64,
    index_full: u64,
    dst_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let entry = this.wrapping_add((index_full as u32).wrapping_mul(MC_SLOT_STRIDE));
    let key = if vcall_slot(c, this_full, 0x1a8, 0)? == 0 {
        Some(MC_STATUS_KEY_A)
    } else if vcall_slot(c, this_full, 0x1b8, 0)? == 0 {
        Some(MC_STATUS_KEY_B)
    } else if c.lw(entry.wrapping_add(MC_ENTRY_STATE)) != 0
        || c.lw(entry.wrapping_add(MC_ENTRY_STATE + 4)) != 0
    {
        Some(MC_STATUS_KEY_C)
    } else if c.lw(entry.wrapping_add(MC_ENTRY_STATE + 8)) != 0 {
        Some(MC_STATUS_KEY_D)
    } else if vcall_slot(c, this_full, 0x218, index_full)? == 0 {
        Some(MC_STATUS_KEY_A)
    } else {
        None
    };
    let text = match key {
        Some(key) => {
            let localized = localize_key(c, key)?;
            read_units(c, localized as u32)
        }
        None => {
            let name = entry.wrapping_add(MC_ENTRY_ASCII_NAME);
            let mut units = Vec::new();
            while units.len() < MC_STATUS_TEXT_UNITS {
                let b = c.lb(name.wrapping_add(units.len() as u32));
                if b == 0 {
                    break;
                }
                units.push(b as u8 as i8 as i16 as u16);
            }
            units
        }
    };
    let dst = dst_full as u32;
    for (n, u) in text.iter().enumerate() {
        c.sh(dst.wrapping_add(2 * n as u32), *u as u64);
    }
    c.sh(dst.wrapping_add(2 * text.len() as u32), 0);
    Ok(())
}

// --- cPS2MemCard_GetSaveName (0x2c54d0). -------------------------------------------------------

/// `char* cPS2MemCard_GetSaveName(cPS2MemCard* self, int slot, char* dst)` (0x2c54d0): copy the
/// slot's ASCII directory name (`self + slot * 0x78 + 0x1b0`) to `dst`; returns `strcpy`'s whole
/// 64-bit answer.
pub fn c_ps2_mem_card_get_save_name(
    c: &mut Cpu,
    this_full: u64,
    slot_full: u64,
    dst_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let slot = slot_full as u32;
    let offset = slot.wrapping_mul(MC_SLOT_STRIDE);
    let name = sx(offset
        .wrapping_add(this)
        .wrapping_add(MC_ENTRIES + MC_ENTRY_NAME));
    call_full(c, STRCPY, [dst_full, name, 0, 0, 0, 0, 0, 0])
}

/// The text `cPS2MemCard_GetSaveName` copies for `slot`, as an owned value (no destination
/// buffer, no `strcpy` call): the bytes of the slot's directory name up to its terminating zero.
/// Typed callers that pass the name on in a lent buffer use this instead of the guest copy.
pub fn save_name_bytes(c: &mut Cpu, this_full: u64, slot_full: u64) -> Vec<u8> {
    let this = this_full as u32;
    let slot = slot_full as u32;
    let at = slot
        .wrapping_mul(MC_SLOT_STRIDE)
        .wrapping_add(this)
        .wrapping_add(MC_ENTRIES + MC_ENTRY_NAME);
    let mut text = Vec::new();
    loop {
        let b = c.lbu(at.wrapping_add(text.len() as u32)) as u8;
        if b == 0 {
            break;
        }
        text.push(b);
    }
    text
}

// --- cPS2MemCard_v45 (0x2c5500). ---------------------------------------------------------------

/// `char* cPS2MemCard::v45(const wchar_t* title)` (0x2c5500): convert the wide `title` to the
/// ASCII save title at `self + 0x58`; returns `UStr_ToAscii`'s whole 64-bit answer.
pub fn c_ps2_mem_card_v45(c: &mut Cpu, this_full: u64, title_full: u64) -> R<u64> {
    let dst = sx((this_full as u32).wrapping_add(MC_NAME));
    call_full(c, USTR_TO_ASCII, [dst, title_full, 0, 0, 0, 0, 0, 0])
}

// --- cPS2MemCard_SetState (0x2c48c0). ----------------------------------------------------------

const SET_STATE: u32 = 0x002c_48c0;
const DO_GET_INFO: u32 = 0x002c_50e0;
const MARK_SAVE_INVALID: u32 = 0x002c_5570;
const ASCII_TO_SJIS_STRING: u32 = 0x002c_2210;
const SCE_MC_OPEN: u32 = 0x0040_9d10;
const SCE_MC_CLOSE: u32 = 0x0040_9e70;
const SCE_MC_READ: u32 = 0x0040_a090;
const SCE_MC_WRITE: u32 = 0x0040_a1a8;
const SCE_MC_MKDIR: u32 = 0x0040_9e38;
const SCE_MC_DELETE: u32 = 0x0040_aa68;
const SCE_MC_GET_DIR: u32 = 0x0040_a688;
const MEM_FREE: u32 = 0x0025_23a8;
const MEM_FILL: u32 = 0x003e_6448;
const MEM_COPY: u32 = 0x003e_6574;
const STRLEN: u32 = 0x0041_6810;
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;
const SCAN_HEAD: u32 = 0x002c_4e60;

const MC_STATE: u32 = 0x04;
const MC_TITLE_BREAK: u32 = 0x08;
const MC_COUNT: u32 = 0x14;
const MC_RESULT: u32 = 0x18;
const MC_SLOT: u32 = 0x1c;
const MC_SIZE: u32 = 0x20;
const MC_INDEX: u32 = 0x28;
const MC_BUFFER: u32 = 0x2c;
const MC_ASYNC_A: u32 = 0x30;
const MC_ASYNC_B: u32 = 0x34;
const MC_HANDLE: u32 = 0x38;
const MC_ACTIVE: u32 = 0x3c;
const MC_BUSY: u32 = 0x40;
const MC_REQ_1E: u32 = 0x44;
const MC_REQ_18: u32 = 0x48;
const MC_PATH: u32 = 0x79;
const MC_DIR: u32 = 0xb9;
const MC_FILE: u32 = 0xf9;
const MC_DIR_ENTRY: u32 = 0x480;
const MC_ICON_DIR: u32 = 0x14c0;
const MC_VT_HAS_SLOT_NAME: u32 = 0x218;
const MC_GP_RESULT: u32 = 0x850;
const MC_STATE_TABLE_SIZE: u32 = 0x4e;
const MC_PATH_BYTES: u32 = 0x40;

const MC_PATH_FMT: u32 = 0x004a_3948;
const MC_PATH_EXT: u32 = 0x0048_7460;
const MC_DIR_FMT: u32 = 0x004a_3958;
const MC_ICON_MAGIC: u32 = 0x004a_3960;
const MC_ICON_FILES: u32 = 0x0044_59f0;
const MC_ICON_BG: u32 = 0x0044_5a00;
const MC_ICON_LIGHT_DIR: u32 = 0x0044_5a40;
const MC_ICON_LIGHT_COLOR: u32 = 0x0044_5a70;
const MC_ICON_AMBIENT: u32 = 0x0044_5aa0;
const MC_ICON_SYS: u32 = 0x0053_76f8;
const MC_ICON_SYS_SIZE: u64 = 0x3c4;

/// Where a state's step continues (the shared exit blocks of the old body).
enum Exit {
    /// Nothing more to do.
    Done,
    /// The request's result: negative goes to state 1.
    Check(u64),
    /// Go to state 1 (the operation failed).
    Fail,
    /// Go to state 0x10 (the slot's save is invalid).
    Invalid,
    /// The handle is closed: forget it.
    Closed,
    /// Refresh the card info unless a request is running.
    Refresh,
}

/// `sprintf(dst, fmt, a, b)` with two `%s` arguments through the owned formatter; the bytes and
/// their terminator go to guest memory at `dst`.
fn format_into(c: &mut Cpu, dst: u32, fmt: u32, a: u32, b: u32) {
    let text = sprintf_guest_format(c, fmt, &[Arg::GuestStr(a), Arg::GuestStr(b)]);
    for (i, byte) in text.iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), *byte as u64);
    }
    c.sb(dst.wrapping_add(text.len() as u32), 0);
}

/// Keep a `sceMc*` result in the gp-relative result word.
fn keep_result(c: &mut Cpu, v0: u64) {
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(MC_GP_RESULT), v0);
}

fn is_negative(v: u64) -> bool {
    (v as i64) < 0
}

/// Which of three consecutive-by-four states (`first`, `second`, `third`) `state` is: 0, 1 or 2.
fn icon_index(state: u32, second: u32, third: u32) -> u32 {
    if state == second {
        1
    } else if state ^ third != 0 {
        0
    } else {
        2
    }
}

/// The icon file name pointer `k` (the word at `MC_ICON_FILES + 4k`).
fn icon_name(c: &mut Cpu, k: u32) -> u32 {
    c.lw(MC_ICON_FILES.wrapping_add(4 * k)) as u32
}

/// `this + 0x14 * port + 0x184`: the status word of the current port's record.
fn port_status_at(c: &mut Cpu, this: u32) -> u32 {
    let port = c.lw(this.wrapping_add(MC_PORT)) as u32;
    port.wrapping_mul(MC_PORT_STRIDE)
        .wrapping_add(this)
        .wrapping_add(MC_PORTS + MC_PORT_INFO_STATUS)
}

/// `sceMcClose`-style end of a request on the open handle: the result is kept; success forgets
/// the handle, failure invalidates it and goes to state 1.
fn handle_done(c: &mut Cpu, this: u32, v0: u64) -> Exit {
    keep_result(c, v0);
    if !is_negative(v0) {
        return Exit::Closed;
    }
    c.sw(this.wrapping_add(MC_RESULT), u64::MAX);
    Exit::Fail
}

/// The entry buffer cleared, then `sceMcGetDir(port, 0, file, 0, 1, entries)`; on failure the
/// save is invalid.
fn get_dir(c: &mut Cpu, this: u32, file: u32, entries: u32) -> R<Exit> {
    call_full(c, MEM_FILL, [sx(entries), 0, 0x40, 0, 0, 0, 0, 0])?;
    let port = c.lw(this.wrapping_add(MC_PORT));
    let v0 = call_full(
        c,
        SCE_MC_GET_DIR,
        [port, 0, sx(file), 0, 1, sx(entries), 0, 0],
    )?;
    keep_result(c, v0);
    Ok(if is_negative(v0) {
        Exit::Invalid
    } else {
        Exit::Done
    })
}

/// Slot `index`'s directory name pointer (`this + 0x1a4 + 0xc + index * 0x78`).
fn slot_name(this: u32, index: u32) -> u32 {
    index
        .wrapping_mul(MC_SLOT_STRIDE)
        .wrapping_add(this)
        .wrapping_add(MC_ENTRIES + MC_ENTRY_NAME)
}

/// `sceMcOpen(port, 0, name, flags)` on the current port.
fn mc_open(c: &mut Cpu, this: u32, name: u32, flags: u64) -> R<u64> {
    let port = c.lw(this.wrapping_add(MC_PORT));
    call_full(c, SCE_MC_OPEN, [port, 0, sx(name), flags, 0, 0, 0, 0])
}

/// The close step of states 0x18 and 0x1e: with no file open go straight to `next`.
fn close_then(c: &mut Cpu, this: u32, next: u64) -> R<Option<Exit>> {
    let handle = c.lw(this.wrapping_add(MC_RESULT));
    if is_negative(handle) {
        call_full(c, SET_STATE, [sx(this), next, 0, 0, 0, 0, 0, 0])?;
        return Ok(None);
    }
    let v0 = call_full(c, SCE_MC_CLOSE, [handle, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(Some(handle_done(c, this, v0)))
}

/// Free the loaded async buffer (`+0x30`) when there is one.
fn free_async(c: &mut Cpu, this: u32) -> R<()> {
    let buffer = c.lw(this.wrapping_add(MC_ASYNC_A));
    if buffer != 0 {
        call_full(c, MEM_FREE, [buffer, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(MC_ASYNC_A), 0);
    }
    Ok(())
}

/// State 1: record the result in the port's status, drop the async buffer, close the open file
/// (state 2 while the close runs) and forget the request.
fn state_failed(c: &mut Cpu, this: u32) -> R<Exit> {
    let gp = c.g[GP][0] as u32;
    let result = c.lw(gp.wrapping_add(MC_GP_RESULT));
    let status = port_status_at(c, this);
    c.sw(status, result);
    free_async(c, this)?;
    let handle = c.lw(this.wrapping_add(MC_RESULT));
    if !is_negative(handle) {
        let v0 = call_full(c, SCE_MC_CLOSE, [handle, 0, 0, 0, 0, 0, 0, 0])?;
        keep_result(c, v0);
        if !is_negative(v0) {
            call_full(c, SET_STATE, [sx(this), 2, 0, 0, 0, 0, 0, 0])?;
        }
        c.sw(this.wrapping_add(MC_RESULT), u64::MAX);
    }
    c.sw(this.wrapping_add(MC_SIZE), 0);
    c.sw(this.wrapping_add(MC_SLOT), u64::MAX);
    c.sw(this.wrapping_add(MC_BUFFER), 0);
    Ok(Exit::Done)
}

/// State 7: find the first slot that holds a save and open its `icon.sys` (state 8).
fn state_find_save(c: &mut Cpu, this: u32) -> R<Option<Exit>> {
    let count = c.lw(this.wrapping_add(MC_COUNT));
    c.sw(this.wrapping_add(MC_INDEX), 0);
    if (count as i64) <= 0 {
        return Ok(Some(Exit::Done));
    }
    loop {
        let vtable = c.lw(this) as u32;
        let delta = c.lh(vtable.wrapping_add(MC_VT_HAS_SLOT_NAME));
        let method = c.lw(vtable.wrapping_add(MC_VT_HAS_SLOT_NAME + 4)) as u32;
        let index = c.lw(this.wrapping_add(MC_INDEX));
        let adjusted = sx(this.wrapping_add(delta as u32));
        let has = call_full(c, method, [adjusted, index, 0, 0, 0, 0, 0, 0])?;
        if has != 0 {
            let index = c.lw(this.wrapping_add(MC_INDEX)) as u32;
            format_into(
                c,
                this.wrapping_add(MC_PATH),
                MC_PATH_FMT,
                slot_name(this, index),
                MC_PATH_EXT,
            );
            call_full(c, SET_STATE, [sx(this), 8, 0, 0, 0, 0, 0, 0])?;
            return Ok(None);
        }
        let index = c.lw(this.wrapping_add(MC_INDEX));
        let count = c.lw(this.wrapping_add(MC_COUNT));
        let next = sx((index as u32).wrapping_add(1));
        c.sw(this.wrapping_add(MC_INDEX), next);
        if !((next as i64) < (count as i64)) {
            return Ok(None);
        }
        if event_due(c) {
            deliver_event_here(c, SCAN_HEAD);
        }
    }
}

/// State 0x26: build the `icon.sys` header (magic, the title in Shift-JIS with its line break,
/// transparency, colours and lights, the three icon file names) in the shared buffer and write it.
fn state_write_icon_sys(c: &mut Cpu, this: u32) -> R<Exit> {
    call_full(
        c,
        MEM_FILL,
        [sx(MC_ICON_SYS), 0, MC_ICON_SYS_SIZE, 0, 0, 0, 0, 0],
    )?;
    let magic = c.lw(MC_ICON_MAGIC);
    let nul = c.lb(MC_ICON_MAGIC.wrapping_add(4));
    c.sw(MC_ICON_SYS, magic);
    c.sb(MC_ICON_SYS.wrapping_add(4), nul);
    let name = this.wrapping_add(MC_NAME);
    call_full(
        c,
        ASCII_TO_SJIS_STRING,
        [
            sx(this),
            sx(MC_ICON_SYS.wrapping_add(0xc0)),
            sx(name),
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let title_break = c.lw(this.wrapping_add(MC_TITLE_BREAK));
    let line_break = if (title_break as i64) > 0 {
        c.lhu(this.wrapping_add(MC_TITLE_BREAK))
    } else {
        let len = call_full(c, STRLEN, [sx(name), 0, 0, 0, 0, 0, 0, 0])?;
        sx((len as u32) << 1)
    };
    c.sh(MC_ICON_SYS.wrapping_add(6), line_break);
    c.sw(MC_ICON_SYS.wrapping_add(0xc), 0x60);
    for (dst, src, len) in [
        (0x10u32, MC_ICON_BG, 0x40u64),
        (0x50, MC_ICON_LIGHT_DIR, 0x30),
        (0x80, MC_ICON_LIGHT_COLOR, 0x30),
        (0xb0, MC_ICON_AMBIENT, 0x10),
    ] {
        call_full(
            c,
            MEM_COPY,
            [
                sx(MC_ICON_SYS.wrapping_add(dst)),
                sx(src),
                len,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    for k in 0..3u32 {
        let src = c.lw(MC_ICON_FILES.wrapping_add(4 * k));
        call_full(
            c,
            STRCPY,
            [
                sx(MC_ICON_SYS.wrapping_add(0x104 + 0x40 * k)),
                src,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    let handle = c.lw(this.wrapping_add(MC_RESULT));
    let v0 = call_full(
        c,
        SCE_MC_WRITE,
        [handle, sx(MC_ICON_SYS), MC_ICON_SYS_SIZE, 0, 0, 0, 0, 0],
    )?;
    keep_result(c, v0);
    Ok(Exit::Check(v0))
}

/// States 0x28, 0x2c, 0x30: drop the previous icon, then start loading `<+0x14c0>/<icon file>`
/// (the path is a buffer lent to the one `AsyncFile_Load` call; the handle goes to `+0x38`).
fn state_load_icon(c: &mut Cpu, this: u32, state: u32) -> R<Exit> {
    free_async(c, this)?;
    let k = icon_index(state, 0x2c, 0x30);
    let name = icon_name(c, k);
    let text = sprintf_guest_format(
        c,
        MC_DIR_FMT,
        &[
            Arg::GuestStr(this.wrapping_add(MC_ICON_DIR)),
            Arg::GuestStr(name),
        ],
    );
    let old_sp = c.g[SP][0];
    let buf = (old_sp as u32).wrapping_sub(MC_PATH_BYTES.max((text.len() as u32 + 8) & !7));
    c.g[SP][0] = sx(buf);
    for (i, byte) in text.iter().enumerate() {
        c.sb(buf.wrapping_add(i as u32), *byte as u64);
    }
    c.sb(buf.wrapping_add(text.len() as u32), 0);
    let handle = call_full(c, ASYNC_FILE_LOAD, [sx(buf), 0x100, 0, 0, 0, 0, 0, 0]);
    if handle.is_ok() {
        c.g[SP][0] = old_sp;
    }
    c.sw(this.wrapping_add(MC_HANDLE), handle?);
    Ok(Exit::Done)
}

/// `void cPS2MemCard_SetState(cPS2MemCard* self, int state)` (0x2c48c0): enter `state` and start
/// its first step: open, read, write, close or delete the files of a save (`sceMc*`, results kept
/// in the gp result word; a failed request goes to state 1, a bad save to state 0x10), build the
/// `icon.sys` header, start loading the icon files, scan the slots for a save (state 7), or
/// refresh the card info. States 2, 4, 6, 0x10, ... only record the state.
pub fn c_ps2_mem_card_set_state(c: &mut Cpu, this_full: u64, state_full: u64) -> R<()> {
    let this = this_full as u32;
    let state = state_full as u32;
    c.sw(this.wrapping_add(MC_STATE), state_full);
    let in_table = sx(state.wrapping_sub(1)) < MC_STATE_TABLE_SIZE as u64;
    let exit = if !in_table {
        Exit::Refresh
    } else {
        match state {
            0x01 => state_failed(c, this)?,
            0x03 => {
                call_full(c, DO_GET_INFO, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
                return Ok(());
            }
            0x07 => match state_find_save(c, this)? {
                Some(exit) => exit,
                None => return Ok(()),
            },
            0x08 => {
                let v0 = mc_open(c, this, this.wrapping_add(MC_PATH), 1)?;
                keep_result(c, v0);
                if !is_negative(v0) {
                    Exit::Closed
                } else {
                    let index = c.lw(this.wrapping_add(MC_INDEX));
                    c.sw(this.wrapping_add(MC_RESULT), u64::MAX);
                    call_full(c, MARK_SAVE_INVALID, [this_full, index, 0, 0, 0, 0, 0, 0])?;
                    Exit::Invalid
                }
            }
            0x09 | 0x0f => {
                let handle = c.lw(this.wrapping_add(MC_RESULT));
                let v0 = call_full(c, SCE_MC_CLOSE, [handle, 0, 0, 0, 0, 0, 0, 0])?;
                keep_result(c, v0);
                if !is_negative(v0) {
                    Exit::Closed
                } else {
                    if state == 0x0f {
                        c.sw(this.wrapping_add(MC_RESULT), u64::MAX);
                    }
                    Exit::Invalid
                }
            }
            0x0a => {
                let handle = c.lw(this.wrapping_add(MC_RESULT));
                let v0 = call_full(
                    c,
                    SCE_MC_READ,
                    [handle, sx(MC_ICON_SYS), MC_ICON_SYS_SIZE, 0, 0, 0, 0, 0],
                )?;
                keep_result(c, v0);
                if !is_negative(v0) {
                    Exit::Done
                } else {
                    let index = c.lw(this.wrapping_add(MC_INDEX));
                    call_full(c, MARK_SAVE_INVALID, [this_full, index, 0, 0, 0, 0, 0, 0])?;
                    call_full(c, SET_STATE, [this_full, 0x0f, 0, 0, 0, 0, 0, 0])?;
                    return Ok(());
                }
            }
            0x0b => {
                c.sw(this.wrapping_add(MC_ACTIVE), 0);
                let index = c.lw(this.wrapping_add(MC_INDEX)) as u32;
                let name = slot_name(this, index);
                let file = this.wrapping_add(MC_FILE);
                format_into(c, file, MC_PATH_FMT, name, name);
                get_dir(c, this, file, this.wrapping_add(MC_DIR_ENTRY))?
            }
            0x0c..=0x0e => {
                let k = icon_index(state, 0x0d, 0x0e);
                let index = c.lw(this.wrapping_add(MC_INDEX)) as u32;
                let file = this.wrapping_add(MC_PATH);
                let name = icon_name(c, k);
                format_into(c, file, MC_PATH_FMT, slot_name(this, index), name);
                get_dir(c, this, file, this.wrapping_add(MC_DIR_ENTRY))?
            }
            0x16 => {
                let v0 = mc_open(c, this, this.wrapping_add(MC_FILE), 0x203)?;
                handle_done(c, this, v0)
            }
            0x17 => {
                let handle = c.lw(this.wrapping_add(MC_RESULT));
                let buffer = c.lw(this.wrapping_add(MC_BUFFER));
                let size = c.lw(this.wrapping_add(MC_SIZE));
                let v0 = call_full(c, SCE_MC_WRITE, [handle, buffer, size, 0, 0, 0, 0, 0])?;
                keep_result(c, v0);
                c.sw(this.wrapping_add(MC_BUFFER), 0);
                c.sw(this.wrapping_add(MC_SIZE), 0);
                Exit::Check(v0)
            }
            0x18 | 0x1e => match close_then(c, this, if state == 0x18 { 0x19 } else { 0x1f })? {
                Some(exit) => exit,
                None => return Ok(()),
            },
            0x1c => {
                c.sw(this.wrapping_add(MC_REQ_1E), 0);
                let v0 = mc_open(c, this, this.wrapping_add(MC_FILE), 1)?;
                keep_result(c, v0);
                c.sw(this.wrapping_add(MC_RESULT), u64::MAX);
                if v0 == 0 {
                    Exit::Done
                } else {
                    Exit::Fail
                }
            }
            0x1d => {
                let handle = c.lw(this.wrapping_add(MC_RESULT));
                let buffer = c.lw(this.wrapping_add(MC_BUFFER));
                let size = c.lw(this.wrapping_add(MC_SIZE));
                let v0 = call_full(c, SCE_MC_READ, [handle, buffer, size, 0, 0, 0, 0, 0])?;
                keep_result(c, v0);
                if v0 == 0 {
                    Exit::Done
                } else {
                    Exit::Fail
                }
            }
            0x24 => {
                c.sw(this.wrapping_add(MC_REQ_18), 0);
                let port = c.lw(this.wrapping_add(MC_PORT));
                let v0 = call_full(
                    c,
                    SCE_MC_MKDIR,
                    [port, 0, sx(this.wrapping_add(MC_FILE)), 0, 0, 0, 0, 0],
                )?;
                keep_result(c, v0);
                Exit::Check(v0)
            }
            0x25 => {
                let path = this.wrapping_add(MC_PATH);
                format_into(c, path, MC_DIR_FMT, this.wrapping_add(MC_FILE), MC_PATH_EXT);
                let v0 = mc_open(c, this, path, 0x203)?;
                keep_result(c, v0);
                c.sw(this.wrapping_add(MC_RESULT), u64::MAX);
                Exit::Check(v0)
            }
            0x26 => state_write_icon_sys(c, this)?,
            0x27 | 0x2b | 0x2f | 0x33 => {
                if state != 0x27 {
                    free_async(c, this)?;
                }
                let handle = c.lw(this.wrapping_add(MC_RESULT));
                let v0 = call_full(c, SCE_MC_CLOSE, [handle, 0, 0, 0, 0, 0, 0, 0])?;
                handle_done(c, this, v0)
            }
            0x28 | 0x2c | 0x30 => state_load_icon(c, this, state)?,
            0x29 | 0x2d | 0x31 => {
                let k = icon_index(state, 0x2d, 0x31);
                let path = this.wrapping_add(MC_PATH);
                let name = icon_name(c, k);
                format_into(c, path, MC_PATH_FMT, this.wrapping_add(MC_DIR), name);
                let v0 = mc_open(c, this, path, 0x203)?;
                handle_done(c, this, v0)
            }
            0x2a | 0x2e | 0x32 => {
                let handle = c.lw(this.wrapping_add(MC_RESULT));
                let a = c.lw(this.wrapping_add(MC_ASYNC_A));
                let b = c.lw(this.wrapping_add(MC_ASYNC_B));
                let v0 = call_full(c, SCE_MC_WRITE, [handle, a, b, 0, 0, 0, 0, 0])?;
                keep_result(c, v0);
                Exit::Check(v0)
            }
            0x36 | 0x37..=0x3b => {
                let port = c.lw(this.wrapping_add(MC_PORT));
                let target = match state {
                    0x36 => {
                        let status = port_status_at(c, this);
                        c.sw(status, 0);
                        this.wrapping_add(MC_FILE)
                    }
                    0x37..=0x39 => {
                        let k = icon_index(state, 0x38, 0x39);
                        let path = this.wrapping_add(MC_PATH);
                        let name = icon_name(c, k);
                        format_into(c, path, MC_PATH_FMT, this.wrapping_add(MC_DIR), name);
                        path
                    }
                    0x3a => {
                        let path = this.wrapping_add(MC_PATH);
                        format_into(c, path, MC_PATH_FMT, this.wrapping_add(MC_DIR), MC_PATH_EXT);
                        path
                    }
                    _ => this.wrapping_add(MC_DIR),
                };
                let v0 = call_full(c, SCE_MC_DELETE, [port, 0, sx(target), 0, 0, 0, 0, 0])?;
                keep_result(c, v0);
                Exit::Check(v0)
            }
            0x02 | 0x04 | 0x06 | 0x10 | 0x12 | 0x15 | 0x19 | 0x1b | 0x1f | 0x23 | 0x34 | 0x35
            | 0x3d | 0x40 | 0x42 | 0x44 | 0x46 | 0x48 | 0x4a | 0x4c | 0x4e => Exit::Done,
            _ => Exit::Refresh,
        }
    };
    finish(c, this_full, exit)
}

/// The shared exit blocks of the old body.
fn finish(c: &mut Cpu, this_full: u64, exit: Exit) -> R<()> {
    let this = this_full as u32;
    let mut exit = exit;
    if let Exit::Check(v0) = exit {
        if !is_negative(v0) {
            return Ok(());
        }
        exit = Exit::Fail;
    }
    if let Exit::Fail = exit {
        call_full(c, SET_STATE, [this_full, 1, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    if let Exit::Invalid = exit {
        call_full(c, SET_STATE, [this_full, 0x10, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    if let Exit::Closed = exit {
        c.sw(this.wrapping_add(MC_RESULT), u64::MAX);
        return Ok(());
    }
    if let Exit::Refresh = exit {
        if c.lw(this.wrapping_add(MC_BUSY)) == 0 {
            call_full(c, DO_GET_INFO, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn a_c_ps2_mem_card_set_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_set_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v73(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v73(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_get_free_space(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_free_space(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_get_free_space_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_free_space_string(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_get_save_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_save_name(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_get_status_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_status_string(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v45(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v45(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_48c0,
        a_c_ps2_mem_card_set_state,
        "cPS2MemCard_SetState",
    ),
    (0x002c_5230, a_c_ps2_mem_card_v73, "cPS2MemCard_v73"),
    (
        0x002c_5338,
        a_c_ps2_mem_card_get_free_space,
        "cPS2MemCard_GetFreeSpace",
    ),
    (
        0x002c_53e0,
        a_c_ps2_mem_card_get_free_space_string,
        "cPS2MemCard_GetFreeSpaceString",
    ),
    (
        0x002c_54d0,
        a_c_ps2_mem_card_get_save_name,
        "cPS2MemCard_GetSaveName",
    ),
    (0x002c_5500, a_c_ps2_mem_card_v45, "cPS2MemCard_v45"),
    (
        0x002c_6128,
        a_c_ps2_mem_card_get_status_string,
        "cPS2MemCard_GetStatusString",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_8`).
    const GATE: u32 = DATA + 0x3ba0;
    const MAGIC: u32 = 0x5e26_0008;

    /// Private fixture range: DATA+0x174_0000 .. DATA+0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const MAIL_PORT_ERROR: u32 = CFG;
    const MAIL_FREE_SPACE: u32 = CFG + 0x08;
    const MAIL_FROM_ASCII: u32 = CFG + 0x10;
    const MAIL_SPRINTF: u32 = CFG + 0x18;
    const MAIL_TO_ASCII: u32 = CFG + 0x20;
    const MAIL_STRCPY: u32 = CFG + 0x28;
    const MAIL_STR_HASH: u32 = CFG + 0x30;
    const CARD: u32 = F + 0x1000;
    const DST: u32 = F + 0x4000;
    const GAME: u32 = F + 0x5000;
    const STRINGS: u32 = F + 0x6000;
    const VTABLE: u32 = F + 0x7000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $mail:expr, $fallback:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $fallback);
                }
                c.g[V0][0] = c.bus.read64($mail);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(
        fake_get_port_error,
        MAIL_PORT_ERROR,
        ssx3_ee::s08::f_002c51d0__generated
    );
    gated_fake!(
        fake_get_free_space_for_port,
        MAIL_FREE_SPACE,
        ssx3_ee::s08::f_002c5320__generated
    );
    /// Set by the status-string test: the old side's `UStr_FromAscii_2` runs real, unrecorded.
    const REAL_ASCII: u32 = CFG + 0x38;

    fn fake_ustr_from_ascii(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ustr_from_ascii),
                ssx3_ee::s08::f_002c2540__generated,
            );
        }
        if c.bus.read32(REAL_ASCII) != 0 {
            return fakes::fold(c, ssx3_ee::s08::f_002c2540__generated);
        }
        c.g[V0][0] = c.bus.read64(MAIL_FROM_ASCII);
        c.pc = c.g[RA][0] as u32;
    }
    gated_fake!(
        fake_ustr_sprintf,
        MAIL_SPRINTF,
        ssx3_ee::s08::f_002c26d0__generated
    );
    gated_fake!(
        fake_ustr_to_ascii,
        MAIL_TO_ASCII,
        ssx3_ee::s08::f_002c2580__generated
    );
    gated_fake!(
        fake_strcpy,
        MAIL_STRCPY,
        ssx3_ee::s15::f_004166f4__generated
    );
    gated_fake!(
        fake_str_hash,
        MAIL_STR_HASH,
        ssx3_ee::s10::f_00317670__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C51D0),
                fake_get_port_error,
                prev_cell(fake_get_port_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5320),
                fake_get_free_space_for_port,
                prev_cell(fake_get_free_space_for_port),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2540),
                fake_ustr_from_ascii,
                prev_cell(fake_ustr_from_ascii),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C26D0),
                fake_ustr_sprintf,
                prev_cell(fake_ustr_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2580),
                fake_ustr_to_ascii,
                prev_cell(fake_ustr_to_ascii),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fake_str_hash,
                prev_cell(fake_str_hash),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $gen:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $gen;
                f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $adapter;
                f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $gen:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $gen;
                f(c);
            }
            fn $new(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $adapter;
                f(c);
            }
        };
    }

    // --- cPS2MemCard_v73. ----------------------------------------------------------------------
    // Branches: single call path; port word at +0xc zero, 1, 2, 0x7fffffff, 0x80000000 and random
    // (sign-extended a1); GetPortError answer 0 / 1 / sign-bit / -1 / noncanonical high / random
    // (unsigned 64-bit > 0 test); a0 forwarded with high bits.

    pair!(
        old_v73,
        new_v73,
        ssx3_ee::s08::f_002c5230__generated,
        a_c_ps2_mem_card_v73
    );

    #[test]
    fn c_ps2_mem_card_v73_boundary() {
        fakes::boundary(old_v73, new_v73, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_5230);
            fill(c, &mut r, CARD, 0x80 / 4);
            let port = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x7fff_ffff,
                4 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, CARD + MC_PORT, port);
            let answer = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                5 => 0x0000_0001_0000_0000,
                6 => 0x0000_0000_8000_0000,
                _ => full64(&mut r),
            };
            put64(c, MAIL_PORT_ERROR, answer);
            c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_GetFreeSpace. -------------------------------------------------------------
    // Branches: single call path; port word at +0xc zero, 1, 2, 0x7fffffff, 0x80000000 and random;
    // GetFreeSpaceForPort answer 0 / 1 / sign-bit / noncanonical / random whole 64-bit returned;
    // a0 forwarded with high bits.

    pair!(
        old_get_free_space,
        new_get_free_space,
        ssx3_ee::s08::f_002c5338__generated,
        a_c_ps2_mem_card_get_free_space
    );

    #[test]
    fn c_ps2_mem_card_get_free_space_boundary() {
        fakes::boundary(old_get_free_space, new_get_free_space, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_5338);
            fill(c, &mut r, CARD, 0x80 / 4);
            let port = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x7fff_ffff,
                4 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, CARD + MC_PORT, port);
            let answer = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, MAIL_FREE_SPACE, answer);
            c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_GetFreeSpaceString. -------------------------------------------------------
    // Branches: unformatted port (blank at 0x2c5444), formatted with status -2 (blank at
    // 0x2c5444), formatted with status 0 (free-space text: GetFreeSpaceForPort with whole this/
    // port lanes, signed 64-bit > -1 clamp of 0/1/-1/-2/i64-min/i64-max/high-positive/random,
    // StrHash key and whole hash, vtable delta adjustment with fn pointer read after StrHash,
    // UStr_Sprintf with whole dst, localized pointer and clamped free space), formatted with
    // another status (blank at 0x2c54b4); ports 0 and 1; high bits on this/port/dst; unwind not
    // reached by this boundary fixture.

    pair_void!(
        old_get_free_space_string,
        new_get_free_space_string,
        ssx3_ee::s08::f_002c53e0__generated,
        a_c_ps2_mem_card_get_free_space_string
    );

    #[test]
    fn c_ps2_mem_card_get_free_space_string_boundary() {
        fakes::boundary(
            old_get_free_space_string,
            new_get_free_space_string,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_53e0);
                fill(c, &mut r, CARD, 0x300 / 4);
                fill(c, &mut r, DST, 0x100 / 4);
                fill(c, &mut r, GAME, 0x100 / 4);
                fill(c, &mut r, STRINGS, 0x100 / 4);
                fill(c, &mut r, VTABLE, 0x100 / 4);
                let arm = seed % 4;
                let port = seed / 4 % 2;
                let level = CARD + MC_PORTS + port * MC_PORT_STRIDE;
                let formatted = if arm == 0 { 0 } else { 1 + (r.next_u32() % 9) };
                put32(c, level + MC_PORT_INFO_FORMATTED, formatted);
                let status = match arm {
                    0 => r.next_u32(),
                    1 => 0xffff_fffe,
                    2 => 0,
                    _ => match (seed / 8) % 4 {
                        0 => 1,
                        1 => 0xffff_fff6,
                        2 => 0x8000_0000,
                        _ => r.next_u32() | 1,
                    },
                };
                put32(c, level + MC_PORT_INFO_STATUS, status);
                let free = match (seed / 16) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => u64::MAX - 1,
                    4 => 0x8000_0000_0000_0000,
                    5 => 0x7fff_ffff_ffff_ffff,
                    6 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                put64(c, MAIL_FREE_SPACE, free);
                put64(c, MAIL_FROM_ASCII, full64(&mut r));
                put64(c, MAIL_SPRINTF, full64(&mut r));
                let hash = match (seed / 32) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff_0000_0001,
                    _ => full64(&mut r),
                };
                put64(c, MAIL_STR_HASH, hash);
                put32(c, GAME_GP.wrapping_sub(MC_GAME_GP_OFF), GAME);
                put32(c, GAME + MC_GAME_STRINGS, STRINGS);
                put32(c, STRINGS + 4, VTABLE);
                let delta: i16 = match (seed / 7) % 5 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    3 => i16::MIN,
                    _ => (r.next_u32() as i16) & !3,
                };
                put16(c, VTABLE + MC_STRINGS_FIND, delta as u16);
                put32(c, VTABLE + MC_STRINGS_FIND + 4, fakes::FAKE + 0x20);
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(port, high_bits(&mut r, seed / 3));
                c.g[A2][0] = ptr_hi(DST, high_bits(&mut r, seed / 2));
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_GetStatusString. ----------------------------------------------------------
    // Branches: slot 0x1a8 answers 0; slot 0x1b8 answers 0; entry word +0x1a4 non-zero; only
    // +0x1a8 non-zero; only +0x1ac non-zero; slot 0x218 answers 0; slot 0x218 non-zero (the
    // slot's ASCII name, bytes with the high bit set sign-extended). Localized texts of 0, 5, 31,
    // 32 and 40 units (cut at 32); name lengths 0, 3, 40; entry indices 0..3 with high lanes;
    // virtual deltas 0/4/-4. The old body's staging copies run real (`UStr_Copy` entries dropped,
    // `UStr_FromAscii_2` folded); the virtual slot answers and the find answer are forced.

    const FAKE_SLOT_A: u32 = fakes::FAKE + 0x40;
    const FAKE_SLOT_B: u32 = fakes::FAKE + 0x48;
    const FAKE_SLOT_V: u32 = fakes::FAKE + 0x50;
    const STATUS_VT: u32 = F + 0x9000;
    const STATUS_TEXT: u32 = F + 0xa000;
    const ANS_A: u32 = CFG + 0x40;
    const ANS_B: u32 = CFG + 0x48;
    const ANS_V: u32 = CFG + 0x50;

    fn status_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x002c_2508 => fakes::Map::Drop(0),
            t if t == FAKE_SLOT_A => fakes::Map::AsWith(*call, c.bus.read64(ANS_A)),
            t if t == FAKE_SLOT_B => fakes::Map::AsWith(*call, c.bus.read64(ANS_B)),
            t if t == FAKE_SLOT_V => fakes::Map::AsWith(*call, c.bus.read64(ANS_V)),
            t if t == fakes::FAKE + 0x20 => fakes::Map::AsWith(*call, STATUS_TEXT as u64),
            _ => fakes::kernel_map(c, call),
        }
    }

    pair_void!(
        old_get_status_string,
        new_get_status_string,
        ssx3_ee::s08::f_002c6128__generated,
        a_c_ps2_mem_card_get_status_string
    );

    #[test]
    fn c_ps2_mem_card_get_status_string_boundary() {
        fakes::boundary_mapped(
            old_get_status_string,
            new_get_status_string,
            112,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_6128);
                fill(c, &mut r, CARD, 0x400 / 4);
                fill(c, &mut r, DST, 0x100 / 4);
                fill(c, &mut r, GAME, 0x100 / 4);
                fill(c, &mut r, STRINGS, 0x100 / 4);
                fill(c, &mut r, VTABLE, 0x100 / 4);
                fill(c, &mut r, STATUS_VT, 0x300 / 4);
                put32(c, REAL_ASCII, 1);
                let path = seed % 7;
                let index = (seed / 7) % 4;
                let entry = CARD + index * MC_SLOT_STRIDE;
                for off in [0x1a4u32, 0x1a8, 0x1ac] {
                    put32(c, entry + off, 0);
                }
                put64(c, ANS_A, if path == 0 { 0 } else { 0x8000_0000_0000_0001 });
                put64(c, ANS_B, if path == 1 { 0 } else { 0x1_0000_0000 });
                put64(c, ANS_V, if path == 5 { 0 } else { 0x77 });
                match path {
                    2 => put32(c, entry + 0x1a4, r.next_u32() | 1),
                    3 => put32(c, entry + 0x1a8, r.next_u32() | 1),
                    4 => put32(c, entry + 0x1ac, r.next_u32() | 1),
                    _ => {}
                }
                put32(c, CARD, STATUS_VT);
                let delta =
                    |r: &mut Rng| -> u16 { [0i16, 4, -4][(r.next_u32() % 3) as usize] as u16 };
                for (off, target) in [
                    (0x1a8u32, FAKE_SLOT_A),
                    (0x1b8, FAKE_SLOT_B),
                    (0x218, FAKE_SLOT_V),
                ] {
                    let d = delta(&mut r);
                    put16(c, STATUS_VT + off, d);
                    put32(c, STATUS_VT + off + 4, target);
                }
                // Localized text.
                let len = [0u32, 5, 31, 32, 40][((seed / 28) % 5) as usize];
                for n in 0..len {
                    put16(c, STATUS_TEXT + 2 * n, 0x40 + (n as u16 * 7 + 1));
                }
                put16(c, STATUS_TEXT + 2 * len, 0);
                // ASCII name of the entry.
                let name_len = [0u32, 3, 40][((seed / 28) % 3) as usize];
                for n in 0..name_len {
                    let b = if n % 4 == 3 { 0xe9u8 } else { 0x41 + n as u8 };
                    c.bus.write8(entry + MC_ENTRY_ASCII_NAME + n, b);
                }
                c.bus.write8(entry + MC_ENTRY_ASCII_NAME + name_len, 0);
                put64(c, MAIL_STR_HASH, full64(&mut r));
                put32(c, GAME_GP.wrapping_sub(MC_GAME_GP_OFF), GAME);
                put32(c, GAME + MC_GAME_STRINGS, STRINGS);
                put32(c, STRINGS + 4, VTABLE);
                put16(c, VTABLE + MC_STRINGS_FIND, delta(&mut r));
                put32(c, VTABLE + MC_STRINGS_FIND + 4, fakes::FAKE + 0x20);
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(index, high_bits(&mut r, seed / 3));
                c.g[A2][0] = ptr_hi(DST, high_bits(&mut r, seed / 2));
                c.g[A3][0] = full64(&mut r);
            },
            status_map,
            &[],
        );
    }

    // --- cPS2MemCard_GetSaveName. --------------------------------------------------------------
    // Branches: single call path; slots 0, 1, 2, 5, 0x7fffffff, 0x80000000 and random with high
    // bits (slot*0x78 + self + 0x1b0 sign-extended); strcpy receives whole dst in a0 and whole
    // 64-bit answer returned (0 / 1 / sign-bit / -1 / noncanonical / random).

    pair!(
        old_get_save_name,
        new_get_save_name,
        ssx3_ee::s08::f_002c54d0__generated,
        a_c_ps2_mem_card_get_save_name
    );

    #[test]
    fn c_ps2_mem_card_get_save_name_boundary() {
        fakes::boundary(old_get_save_name, new_get_save_name, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_54d0);
            fill(c, &mut r, CARD, 0x1000 / 4);
            fill(c, &mut r, DST, 0x100 / 4);
            let slot = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 5,
                4 => 0x7fff_ffff,
                5 => 0x8000_0000,
                _ => r.next_u32(),
            };
            let answer = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, MAIL_STRCPY, answer);
            c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(slot, high_bits(&mut r, seed / 2));
            c.g[A2][0] = ptr_hi(DST, high_bits(&mut r, seed / 3));
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_v45. ----------------------------------------------------------------------
    // Branches: single call path; UStr_ToAscii receives self + 0x58 sign-extended in a0 and the
    // whole title pointer lane in a1; whole 64-bit answer returned (0 / 1 / sign-bit / -1 /
    // noncanonical / random).

    pair!(
        old_v45,
        new_v45,
        ssx3_ee::s08::f_002c5500__generated,
        a_c_ps2_mem_card_v45
    );

    #[test]
    fn c_ps2_mem_card_v45_boundary() {
        fakes::boundary(old_v45, new_v45, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_5500);
            fill(c, &mut r, CARD, 0x100 / 4);
            fill(c, &mut r, DST, 0x100 / 4);
            let answer = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, MAIL_TO_ASCII, answer);
            let title = DST + 4 * (seed % 8);
            c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(title, high_bits(&mut r, seed / 2));
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_SetState (0x2c48c0). ------------------------------------------------------
    // Branches: every state 0..0x50 (the table range 1..0x4e, 0 and 0x4f/0x50 falling to the card
    // refresh) with sceMc*/helper answers 0, 1, -1, 0x7fffffff and random; the slot scan with a
    // virtual `HasSlotName` that answers per slot (found, none, count 0); negative and positive
    // open handles; async buffers null and set; busy flag set and clear. The recursion into
    // `SetState` runs through the table on both sides. `sprintf` runs real on the old side
    // (child process) and as the owned formatter on the typed side; its entry is dropped from both
    // logs. The icon path lent to `AsyncFile_Load` is compared through the callee's recorded
    // text (the fake copies the string it was given).

    const MC_MAIL: u32 = F + 0x2000;
    const MC_TEXT: u32 = F + 0x2100;
    const MC_ASYNC_BUF: u32 = F + 0x3000;
    const MC_VT: u32 = F + 0x3400;
    const MC_ICON_NAMES: [&[u8]; 3] = [b"icon.sys", b"list.ico", b"copy.ico"];

    macro_rules! mc_fake {
        ($name:ident, $idx:expr, $fallback:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $fallback);
                }
                if $idx == 15 {
                    // AsyncFile_Load: keep the text of the path it was lent.
                    let mut at = c.g[A0][0] as u32;
                    let mut out = MC_TEXT;
                    for _ in 0..0x40 {
                        let b = c.bus.read8(at);
                        c.bus.write8(out, b);
                        if b == 0 {
                            break;
                        }
                        at = at.wrapping_add(1);
                        out = out.wrapping_add(1);
                    }
                }
                c.g[V0][0] = c.bus.read64(MC_MAIL + 8 * $idx);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    mc_fake!(fake_mc_get_info, 0, ssx3_ee::s08::f_002c50e0__generated);
    mc_fake!(fake_mc_mark_invalid, 1, ssx3_ee::s08::f_002c5570__generated);
    mc_fake!(fake_mc_sjis, 2, ssx3_ee::s08::f_002c2210__generated);
    mc_fake!(fake_mc_open, 3, ssx3_ee::s15::f_00409d10__generated);
    mc_fake!(fake_mc_close, 4, ssx3_ee::s15::f_00409e70__generated);
    mc_fake!(fake_mc_read, 5, ssx3_ee::s15::f_0040a090__generated);
    mc_fake!(fake_mc_write, 6, ssx3_ee::s15::f_0040a1a8__generated);
    mc_fake!(fake_mc_mkdir, 7, ssx3_ee::s15::f_00409e38__generated);
    mc_fake!(fake_mc_delete, 8, ssx3_ee::s15::f_0040aa68__generated);
    mc_fake!(fake_mc_get_dir, 9, ssx3_ee::s15::f_0040a688__generated);
    mc_fake!(fake_mc_free, 10, ssx3_ee::s06::f_002523a8__generated);
    mc_fake!(fake_mc_fill, 11, ssx3_ee::s14::f_003e6448__generated);
    mc_fake!(fake_mc_copy, 12, ssx3_ee::s14::f_003e6574__generated);
    mc_fake!(fake_mc_strlen, 13, ssx3_ee::s15::f_00416810__generated);
    mc_fake!(fake_mc_strcpy, 14, ssx3_ee::s15::f_004166f4__generated);
    mc_fake!(fake_mc_async, 15, ssx3_ee::s14::f_003df690__generated);
    mc_fake!(fake_mc_has_slot, 16, ssx3_ee::s08::f_002c5320__generated);

    /// `sprintf(dst, fmt, a, b)` (0x417828) for the old side: both `%s` arguments through the owned
    /// formatter, so the old body does not run the real printf chain (which calls the faked
    /// `strlen` and a dozen internal helpers the typed side's owned core has no counterpart for).
    fn fake_mc_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mc_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let fmt = c.g[A1][0] as u32;
        let (a, b) = (c.g[A2][0] as u32, c.g[A3][0] as u32);
        let text = sprintf_guest_format(c, fmt, &[Arg::GuestStr(a), Arg::GuestStr(b)]);
        for (i, byte) in text.iter().enumerate() {
            c.bus.write8(dst.wrapping_add(i as u32), *byte);
        }
        c.bus.write8(dst.wrapping_add(text.len() as u32), 0);
        c.g[V0][0] = text.len() as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm_set_state(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            macro_rules! h {
                ($slot:expr, $f:ident) => {
                    hook(addr_of_mut!($slot), $f, prev_cell($f));
                };
            }
            h!(ssx3_ee::s15::OVERRIDE_00417828, fake_mc_sprintf);
            h!(ssx3_ee::s08::OVERRIDE_002C50E0, fake_mc_get_info);
            h!(ssx3_ee::s08::OVERRIDE_002C5570, fake_mc_mark_invalid);
            h!(ssx3_ee::s08::OVERRIDE_002C2210, fake_mc_sjis);
            h!(ssx3_ee::s15::OVERRIDE_00409D10, fake_mc_open);
            h!(ssx3_ee::s15::OVERRIDE_00409E70, fake_mc_close);
            h!(ssx3_ee::s15::OVERRIDE_0040A090, fake_mc_read);
            h!(ssx3_ee::s15::OVERRIDE_0040A1A8, fake_mc_write);
            h!(ssx3_ee::s15::OVERRIDE_00409E38, fake_mc_mkdir);
            h!(ssx3_ee::s15::OVERRIDE_0040AA68, fake_mc_delete);
            h!(ssx3_ee::s15::OVERRIDE_0040A688, fake_mc_get_dir);
            h!(ssx3_ee::s06::OVERRIDE_002523A8, fake_mc_free);
            h!(ssx3_ee::s14::OVERRIDE_003E6448, fake_mc_fill);
            h!(ssx3_ee::s14::OVERRIDE_003E6574, fake_mc_copy);
            h!(ssx3_ee::s15::OVERRIDE_00416810, fake_mc_strlen);
            h!(ssx3_ee::s15::OVERRIDE_004166F4, fake_mc_strcpy);
            h!(ssx3_ee::s14::OVERRIDE_003DF690, fake_mc_async);
            h!(ssx3_ee::s08::OVERRIDE_002C5320, fake_mc_has_slot);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn set_state_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE
            .get_or_init(|| ssx3_ee::FUNCTIONS.iter().copied().collect())
            .as_slice()
    }

    fn set_state_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0041_7828 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    pair_void!(
        old_set_state,
        new_set_state,
        ssx3_ee::s08::f_002c48c0__generated,
        a_c_ps2_mem_card_set_state
    );

    fn setup_set_state(c: &mut Cpu, seed: u32) {
        ssx3_ee_rt::funcs::register_functions(set_state_table());
        let mut r = prepare(c, seed, 0x002c_48c0);
        // The old body's state switch reads a `.rodata` jump table.
        elf_image(c);
        arm_set_state(c);
        fill(c, &mut r, CARD, 0x1800 / 4);
        // The icon directory name (`+0x14c0`) is a short path: random bytes would form a
        // path longer than the old 0x40-byte frame buffer and overflow it into the caller's
        // frame, which the typed (sized) buffer never does.
        for (i, b) in [&b"mc0:/BESLES\0"[..], &b"/SSX3\0"[..], &b"\0"[..]][(seed % 3) as usize]
            .iter()
            .enumerate()
        {
            c.bus.write8(CARD + MC_ICON_DIR + i as u32, *b);
        }
        put32(c, CARD + MC_PORT, seed % 2);
        put32(
            c,
            CARD + MC_COUNT,
            [0, 1, 3, 0xffff_ffff][(seed / 7 % 4) as usize],
        );
        put32(c, CARD + MC_INDEX, seed % 3);
        put32(c, CARD + MC_BUSY, (seed / 5) % 2);
        let handles = [0, 5, 0xffff_ffff, 0x8000_0000];
        put32(c, CARD + MC_RESULT, handles[(seed / 3 % 4) as usize]);
        put32(
            c,
            CARD + MC_ASYNC_A,
            if seed % 4 == 0 { 0 } else { MC_ASYNC_BUF },
        );
        put32(
            c,
            CARD + MC_TITLE_BREAK,
            [0, 7, 0xffff_fff0][(seed / 11 % 3) as usize],
        );
        put32(c, CARD, MC_VT);
        put16(c, MC_VT + MC_VT_HAS_SLOT_NAME, 0);
        put32(c, MC_VT + MC_VT_HAS_SLOT_NAME + 4, 0x002c_5320);
        for (k, name) in MC_ICON_NAMES.iter().enumerate() {
            let at = F + 0x3800 + 0x20 * k as u32;
            for (i, b) in name.iter().chain(&[0u8]).enumerate() {
                c.bus.write8(at + i as u32, *b);
            }
            put32(c, MC_ICON_FILES + 4 * k as u32, at);
        }
        for (i, b) in b"%s/%s\0".iter().enumerate() {
            c.bus.write8(MC_PATH_FMT + i as u32, *b);
        }
        for (i, b) in b"%s%s\0".iter().enumerate() {
            c.bus.write8(MC_DIR_FMT + i as u32, *b);
        }
        for (i, b) in b".ext\0".iter().enumerate() {
            c.bus.write8(MC_PATH_EXT + i as u32, *b);
        }
        for k in 0..17u32 {
            let v = match (seed / (k + 1)) % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x7fff_ffff,
                _ => full64(&mut r),
            };
            put64(c, MC_MAIL + 8 * k, v);
        }
        let gp = c.g[GP][0] as u32;
        put32(c, gp.wrapping_add(MC_GP_RESULT), r.next_u32());
        let state = seed % 0x51;
        c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
        c.g[A1][0] = ptr_hi(state, high_bits(&mut r, seed / 2));
    }

    #[test]
    fn c_ps2_mem_card_set_state_boundary() {
        const CHILD_ENV: &str = "SSX3_WP_SET_STATE_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary_mapped(
                old_set_state,
                new_set_state,
                0x51 * 6,
                &|c, seed| setup_set_state(c, seed),
                set_state_map,
                &[],
            );
            return;
        }
        let name = format!(
            "{}::c_ps2_mem_card_set_state_boundary",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }
}
