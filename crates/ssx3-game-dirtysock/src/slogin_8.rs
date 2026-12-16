//! `slogin_8` (dirtysock): the record store's close, read, count, record-size, info, set-icon,
//! free-block and block-size entry points, plus the held write/poll/alloc-block bodies
//! (`docs/plans/single-loop.md`, cluster n21, list `list-n21-dirtysock-slogin-8`).
//!
//! The store state block (`*(gp+0x2a30)`) and the directory/record buffers stay in guest RAM at
//! their addresses and layouts; fields are reached through the named offsets below. Calls to
//! every other function stay `call_lanes` by address so the call logs match the generated twins'
//! (same-unit and same-file functions included).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back by typed code; the old bodies stay installed in `ssx3-game`):
//!
//! - `SLoginStore_Write` (0x003fc548): its `0x70`-byte frame's word at `frame+0` is handed as `a2`
//!   to the legacy `SLoginStore_Hash` (0x003fbb50), which writes a pointer to the hash result
//!   object there (through the hash interface's final method); typed code reads `lw(frame+0)`
//!   and dereferences `+4` for the CRC word. Frontier: type `SLoginStore_Hash` (0x003fbb50) and
//!   its hash interface `Final` method, or return the CRC word through a typed API.
//! - `SLoginStore_Poll` (0x003fca40): its `0x50`-byte frame's word at `frame+0` is passed as `a0`
//!   to the legacy `SLoginStore_HashDirectory` (0x003fbbe0), which writes the 4-byte directory
//!   hash there; typed code reads `lw(frame+0)`, stores it into the state hash word or passes it
//!   as `a0` to legacy `memcmp` (0x00415fc8). Frontier: type `SLoginStore_HashDirectory` with an
//!   owned hash result (itself blocked on `SLoginStore_Hash`).
//! - `SLoginStore_AllocBlock` (0x003fce10): its `0x60`-byte frame's words at `frame+0` and
//!   `frame+4` are outputs of the legacy `SLoginStore_GetAlignment` (0x003fb858); typed code reads
//!   `lw(frame+0)` and passes it as `a2` to `TibExtMemAlloc` (0x00266728). Frontier: type
//!   `SLoginStore_GetAlignment` (returning its alignment/flag pair natively).
//!
//! The installed `SLoginStore_FreeBlock` calls `SLoginStore_GetAlignment` with the same
//! `0x10`-byte local scratch (typed code fills `4`/`1` and lends it to that one call) but does not
//! read it back; it omits the old dead `a3` load of the alignment word (the callee ignores it).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (apart from the scratch frames of the held functions and `FreeBlock`), event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), and stale argument lanes for callees that ignore them. Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SLOGIN_STORE_HASH_DIRECTORY: u32 = 0x003f_bbe0;
const SLOGIN_MC_START_CLOSE: u32 = 0x003f_9b38;
const SLOGIN_STORE_MAP_MC_ERROR: u32 = 0x003f_b810;
const SLOGIN_STORE_FIND_RECORD: u32 = 0x003f_ba20;
const SLOGIN_STORE_HASH: u32 = 0x003f_bb50;
const SLOGIN_STORE_ADD_RECORD: u32 = 0x003f_bad0;
const SLOGIN_STORE_SET_RECORD_CRC: u32 = 0x003f_ba78;
const SLOGIN_MC_START_SEEK: u32 = 0x003f_9c48;
const SLOGIN_STORE_IS_INITIALIZED: u32 = 0x003f_c0d8;
const SLOGIN_MC_SET_ICON_SYS: u32 = 0x003f_a240;
const SLOGIN_STORE_GET_ALIGNMENT: u32 = 0x003f_b858;
const SLOGIN_STORE_CALC_ALLOC_SIZE: u32 = 0x003f_b898;
const TIB_EXT_MEM_ALLOC: u32 = 0x0026_6728;
const TIB_EXT_MEM_FREE: u32 = 0x0026_6760;
const LIBC_MEMSET: u32 = 0x0041_6210;
const SLOGIN_STORE_GET_BLOCK_HEADER: u32 = 0x003f_b910;
const SLOGIN_STORE_WRITE_SENTINEL: u32 = 0x003f_b9a0;
const SLOGIN_STORE_DECRYPT: u32 = 0x003f_bcd8;
const SLOGIN_STORE_MAP_CIPHER_ERROR: u32 = 0x003f_b828;
const SLOGIN_MC_POLL: u32 = 0x003f_a040;
const SLOGIN_STORE_WRITE_RECORD: u32 = 0x003f_bed0;
const SLOGIN_STORE_READ_RECORD: u32 = 0x003f_bf80;
const SLOGIN_STORE_VERIFY_RECORD: u32 = 0x003f_bfe0;
const SLOGIN_STORE_SEEK_TO_START: u32 = 0x003f_bdb8;
const SLOGIN_STORE_READ_DIR_HEADER: u32 = 0x003f_bdf0;
const SLOGIN_STORE_LOAD_DIR_ENTRY: u32 = 0x003f_be40;
const LIBC_MEMCMP: u32 = 0x0041_5fc8;
const SLOGIN_MC_GET_FILE_STATE: u32 = 0x003f_95e8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp` word: the store state block.
const STATE_GP: u32 = 0x2a30;

/// Store state fields.
const ST_DIR_HASH: u32 = 0x60;
const ST_OPERATION: u32 = 0x74;
const ST_STEP: u32 = 0x78;
const ST_RECORD_BUFFER: u32 = 0x7c;
const ST_DIR_BUFFER: u32 = 0x80;
const ST_RECORD_SIZE: u32 = 0x84;
const ST_RECORD_CRC: u32 = 0x88;
const ST_RECORD_KIND: u32 = 0x8c;
const ST_RECORD_CAPACITY: u32 = 0x90;
const ST_RECORD_COUNT: u32 = 0x94;
const ST_DATA_END: u32 = 0x98;
const ST_RECORDS: u32 = 0x9c;
const ST_SEEK_OFFSET: u32 = 0xa4;
const ST_CREATED: u32 = 0xa8;

/// Directory header copy length (`dir..dir+0x60` plus the hash word at `+0x60`).
const HEADER_BYTES: u32 = 0x60;

/// Directory entry words (`RECORD_STRIDE` = 0x10 bytes each).
const ENTRY_OFFSET: u32 = 0x4;
const ENTRY_SIZE: u32 = 0x8;

/// Allocated-block header size and the 12-byte sentinel at `.rodata` `0x497550`
/// (`"TAG SENTINEL"`).
const BLOCK_HEADER_BYTES: u32 = 12;
const BLOCK_MAGIC_QWORD: u64 = 0x544e_4553_2047_4154;
const BLOCK_MAGIC_WORD: u32 = 0x4c45_4e49;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_state(c: &mut Cpu) -> u32 {
    let slot = (c.g[GP][0] as u32).wrapping_add(STATE_GP);
    c.lw(slot) as u32
}

#[inline]
fn gp_state_word(c: &mut Cpu) -> u64 {
    let slot = (c.g[GP][0] as u32).wrapping_add(STATE_GP);
    c.lw(slot)
}

/// Little-endian 4-byte load at any alignment (the old `lwl`/`lwr` pair).
fn rd32u(c: &mut Cpu, a: u32) -> u32 {
    let mut v = 0u32;
    for i in 0..4u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u32) << (8 * i);
    }
    v
}

/// Little-endian 4-byte store at any alignment (the old `swl`/`swr` pair).
fn wr32u(c: &mut Cpu, a: u32, v: u32) {
    for i in 0..4u32 {
        c.bus
            .write8(a.wrapping_add(i), ((v >> (8 * i)) & 0xff) as u8);
    }
}

/// Little-endian 8-byte unaligned load (the old `ldl`/`ldr` pair).
fn rd64u(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// Little-endian 8-byte unaligned store (the old `sdl`/`sdr` pair).
fn wr64u(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus
            .write8(a.wrapping_add(i), ((v >> (8 * i)) & 0xff) as u8);
    }
}

/// Call `f` with the four whole 64-bit argument registers `a0`..`a3`; returns the whole `v0`.
fn call_lanes(c: &mut Cpu, f: u32, lanes: [u64; 4]) -> R<u64> {
    for (i, v) in lanes.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on normal return and
/// left lowered when unwinding.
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

/// Copy the 0x64-byte directory header (`src..src+0x60` plus the hash word at `+0x60`) to `dst`,
/// using aligned doubleword copies or unaligned `ldl`/`ldr` pairs, with the old event checks at
/// the loop back edges.
fn copy_header(
    c: &mut Cpu,
    src: u32,
    dst: u32,
    aligned: bool,
    aligned_event: u32,
    unaligned_event: u32,
) {
    let end = src.wrapping_add(HEADER_BYTES);
    let mut s = src;
    let mut d = dst;
    if aligned {
        while s != end {
            let q0 = c.ld(s);
            let q1 = c.ld(s.wrapping_add(8));
            let q2 = c.ld(s.wrapping_add(16));
            let q3 = c.ld(s.wrapping_add(24));
            c.sd(d, q0);
            c.sd(d.wrapping_add(8), q1);
            c.sd(d.wrapping_add(16), q2);
            c.sd(d.wrapping_add(24), q3);
            s = s.wrapping_add(0x20);
            let more = s != end;
            d = d.wrapping_add(0x20);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, aligned_event);
            }
        }
    } else {
        while s != end {
            let q0 = rd64u(c, s);
            let q1 = rd64u(c, s.wrapping_add(8));
            let q2 = rd64u(c, s.wrapping_add(16));
            let q3 = rd64u(c, s.wrapping_add(24));
            wr64u(c, d, q0);
            wr64u(c, d.wrapping_add(8), q1);
            wr64u(c, d.wrapping_add(16), q2);
            wr64u(c, d.wrapping_add(24), q3);
            s = s.wrapping_add(0x20);
            let more = s != end;
            d = d.wrapping_add(0x20);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, unaligned_event);
            }
        }
    }
    let word = c.lw(s);
    c.sw(d, word);
}

// --- SLoginStore_Close (0x003fc4e8). ------------------------------------------------------------

/// `int SLoginStore_Close(Directory* dir)` (0x3fc4e8): hash the directory, copy its hash word into
/// the store state, mark operation/step 3, clear the record count/data end, start the close on
/// the card and map its result.
pub fn slogin_store_close(c: &mut Cpu, dir: u64) -> R<u64> {
    let dir32 = dir as u32;
    call_lanes(
        c,
        SLOGIN_STORE_HASH_DIRECTORY,
        [sx(dir32.wrapping_add(ST_DIR_HASH)) as u64, 0, 0, 0],
    )?;
    let hash = c.lw(dir32.wrapping_add(ST_DIR_HASH));
    let state_w = gp_state_word(c);
    let state = state_w as u32;
    c.sw(state.wrapping_add(ST_DIR_HASH), hash);
    let state2 = gp_state(c);
    c.sw(state2.wrapping_add(ST_STEP), 3);
    c.sw(state2.wrapping_add(ST_OPERATION), 3);
    c.sw(state2.wrapping_add(ST_RECORD_COUNT), 0);
    c.sw(state2.wrapping_add(ST_DATA_END), 0);
    let result = call_lanes(c, SLOGIN_MC_START_CLOSE, [dir, state_w, 3, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [result, 0, 0, 0])
}

// --- SLoginStore_Write (0x003fc548), held under Rule 4. ---------------------------------------

/// `int SLoginStore_Write(Directory* dir, uint kind, uint occurrence, void* buffer, uint size)`
/// (0x3fc548): copy the directory header, mark operations 6/5, remember the record buffer/size/
/// kind, find or add the record, hash the payload, update the directory and its hash, then seek
/// to the record. Held under Rule 4 (the legacy `SLoginStore_Hash` out-record at `frame+0`).
#[allow(dead_code)]
pub fn slogin_store_write(
    c: &mut Cpu,
    dir: u64,
    kind: u64,
    occurrence: u64,
    buffer: u64,
    size: u64,
) -> R<u64> {
    with_stack(c, 0x70, |c, base| {
        let dir32 = dir as u32;
        let state_w = gp_state_word(c);
        let state = state_w as u32;
        c.sw(base, 0);
        c.sw(state.wrapping_add(ST_OPERATION), 6);
        c.sw(state.wrapping_add(ST_STEP), 5);
        let aligned = ((dir32 | state) & 7) == 0;
        copy_header(c, dir32, state, aligned, 0x003fc600, 0x003fc5a4);
        let state2 = gp_state(c);
        c.sw(state2.wrapping_add(ST_RECORD_SIZE), size);
        c.sw(state2.wrapping_add(ST_RECORD_BUFFER), buffer);
        c.sw(state2.wrapping_add(ST_RECORD_KIND), kind);
        let found = call_lanes(c, SLOGIN_STORE_FIND_RECORD, [kind, occurrence, 0, 0])?;
        let state3 = gp_state(c);
        let rec_size = c.lw(state3.wrapping_add(ST_RECORD_SIZE));
        let rec_buf = c.lw(state3.wrapping_add(ST_RECORD_BUFFER));
        let hash_res = call_lanes(
            c,
            SLOGIN_STORE_HASH,
            [rec_buf, rec_size, sx(base) as u64, 0],
        )?;
        if hash_res != 0 {
            return Ok(hash_res);
        }
        let desc = c.lw(base) as u32;
        let crc_ptr = c.lw(desc.wrapping_add(4)) as u32;
        let crc = rd32u(c, crc_ptr);
        let state4 = gp_state(c);
        wr32u(c, state4.wrapping_add(ST_RECORD_CRC), crc);
        let state5 = gp_state(c);
        let dir_hash_slot = sx(dir32.wrapping_add(ST_DIR_HASH)) as u64;
        if found == 0 {
            let state6 = gp_state(c);
            let rec_size2 = c.lw(state6.wrapping_add(ST_RECORD_SIZE));
            let crc_addr = sx(state6.wrapping_add(ST_RECORD_CRC)) as u64;
            let data_end = c.lw(state6.wrapping_add(ST_DATA_END));
            call_lanes(c, SLOGIN_STORE_ADD_RECORD, [kind, rec_size2, crc_addr, 0])?;
            call_lanes(c, SLOGIN_STORE_HASH_DIRECTORY, [dir_hash_slot, 0, 0, 0])?;
            let seek_res = call_lanes(c, SLOGIN_MC_START_SEEK, [dir, data_end, 0, 0])?;
            call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [seek_res, 0, 0, 0])
        } else {
            let found32 = found as u32;
            let offset = c.lw(found32.wrapping_add(ENTRY_OFFSET));
            let crc_addr = sx(state5.wrapping_add(ST_RECORD_CRC)) as u64;
            call_lanes(
                c,
                SLOGIN_STORE_SET_RECORD_CRC,
                [kind, occurrence, crc_addr, 0],
            )?;
            call_lanes(c, SLOGIN_STORE_HASH_DIRECTORY, [dir_hash_slot, 0, 0, 0])?;
            let seek_res = call_lanes(c, SLOGIN_MC_START_SEEK, [dir, offset, 0, 0])?;
            call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [seek_res, 0, 0, 0])
        }
    })
}

// --- SLoginStore_Read (0x003fc708). ------------------------------------------------------------

/// `int SLoginStore_Read(Directory* dir, uint kind, uint occurrence, void* buffer, uint size)`
/// (0x3fc708): copy the directory header, mark operations 8/5, remember buffer/size/kind, find
/// the record and, if its size matches, seek to its offset and map the card result. Returns 7
/// when missing, 0x6e on a size mismatch.
pub fn slogin_store_read(
    c: &mut Cpu,
    dir: u64,
    kind: u64,
    occurrence: u64,
    buffer: u64,
    size: u64,
) -> R<u64> {
    let dir32 = dir as u32;
    let state = gp_state(c);
    c.sw(state.wrapping_add(ST_OPERATION), 8);
    c.sw(state.wrapping_add(ST_STEP), 5);
    let aligned = ((dir32 | state) & 7) == 0;
    copy_header(c, dir32, state, aligned, 0x003fc7ac, 0x003fc754);
    let state2 = gp_state(c);
    c.sw(state2.wrapping_add(ST_RECORD_BUFFER), buffer);
    c.sw(state2.wrapping_add(ST_RECORD_SIZE), size);
    c.sw(state2.wrapping_add(ST_RECORD_KIND), kind);
    let rec = call_lanes(c, SLOGIN_STORE_FIND_RECORD, [kind, occurrence, 0, 0])?;
    if rec == 0 {
        return Ok(7);
    }
    let rec_size = c.lw((rec as u32).wrapping_add(ENTRY_SIZE));
    if size != rec_size {
        return Ok(0x6e);
    }
    let offset = c.lw((rec as u32).wrapping_add(ENTRY_OFFSET));
    let state3 = gp_state(c);
    c.sw(state3.wrapping_add(ST_SEEK_OFFSET), offset);
    let result = call_lanes(c, SLOGIN_MC_START_SEEK, [dir, offset, 0, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [result, 0, 0, 0])
}

// --- SLoginStore_CountRecords (0x003fc850). ----------------------------------------------------

/// `int SLoginStore_CountRecords(void* store, uint kind, int* count)` (0x3fc850): count directory
/// records of `kind` into `*count`; returns 2 when uninitialised, 4 for a null store/count, else
/// 0.
pub fn slogin_store_count_records(c: &mut Cpu, store: u64, kind: u64, out: u64) -> R<u64> {
    let init = call_lanes(c, SLOGIN_STORE_IS_INITIALIZED, [store, 0, 0, 0])?;
    if init == 0 {
        return Ok(2);
    }
    if store == 0 {
        return Ok(4);
    }
    if out == 0 {
        return Ok(4);
    }
    let out32 = out as u32;
    c.sw(out32, 0);
    let state = gp_state(c);
    let records = c.lw(state.wrapping_add(ST_RECORDS));
    let count = c.lw(state.wrapping_add(ST_RECORD_COUNT));
    let end = sx((records as u32).wrapping_add((count as u32) << 4)) as u64;
    if !(records < end) {
        return Ok(0);
    }
    let mut ptr = records as u32;
    let mut rec_kind = c.lw(ptr);
    loop {
        let different = kind != rec_kind;
        ptr = sx(ptr.wrapping_add(0x10)) as u32;
        if !different {
            let n = c.lw(out32) as u32;
            let next = sx(n.wrapping_add(1));
            c.sw(out32, next);
        }
        if !(sx(ptr) < end) {
            return Ok(0);
        }
        rec_kind = c.lw(ptr);
        if event_due(c) {
            deliver_event_here(c, 0x003fc8b8);
        }
    }
}

// --- SLoginStore_GetRecordSize (0x003fc8f8). ---------------------------------------------------

/// `int SLoginStore_GetRecordSize(void* store, uint kind, uint occurrence, uint* size)`
/// (0x3fc8f8): clear `*size`, find the record and write its size; returns 2/4 for
/// uninitialised/null and 7 when missing.
pub fn slogin_store_get_record_size(
    c: &mut Cpu,
    store: u64,
    kind: u64,
    occurrence: u64,
    out: u64,
) -> R<u64> {
    let init = call_lanes(c, SLOGIN_STORE_IS_INITIALIZED, [store, 0, 0, 0])?;
    if init == 0 {
        return Ok(2);
    }
    if store == 0 {
        return Ok(4);
    }
    if out == 0 {
        return Ok(4);
    }
    let out32 = out as u32;
    c.sw(out32, 0);
    let rec = call_lanes(c, SLOGIN_STORE_FIND_RECORD, [kind, occurrence, 0, 0])?;
    if rec == 0 {
        return Ok(7);
    }
    let rec_size = c.lw((rec as u32).wrapping_add(ENTRY_SIZE));
    c.sw(out32, rec_size);
    Ok(0)
}

// --- SLoginStore_GetInfo (0x003fc990). ---------------------------------------------------------

/// `int SLoginStore_GetInfo(void* out)` (0x3fc990): copy the 0x64-byte store directory header to
/// `out`; returns 4 for a null pointer, else 0.
pub fn slogin_store_get_info(c: &mut Cpu, out: u64) -> R<u64> {
    if out == 0 {
        return Ok(4);
    }
    let state = gp_state(c);
    let out32 = out as u32;
    let aligned = ((state | out32) & 7) == 0;
    copy_header(c, state, out32, aligned, 0x003fca04, 0x003fc9b0);
    Ok(0)
}

// --- SLoginStore_Poll (0x003fca40), held under Rule 4. ----------------------------------------

/// `int SLoginStore_Poll(int* status, int* detail)` (0x3fca40): poll the memory card and finish
/// the store operation named by the state's operation/step words (write/read/decrypt/verify
/// records, directory header/entries, hash compare). Held under Rule 4 (the legacy
/// `SLoginStore_HashDirectory` out-record at `frame+0`).
#[allow(dead_code)]
pub fn slogin_store_poll(c: &mut Cpu, status_ptr: u64, detail_ptr: u64) -> R<u64> {
    with_stack(c, 0x50, |c, base| {
        let init = call_lanes(c, SLOGIN_STORE_IS_INITIALIZED, [status_ptr, 0, 0, 0])?;
        if init == 0 {
            return Ok(2);
        }
        if status_ptr == 0 {
            return Ok(4);
        }
        if detail_ptr == 0 {
            return Ok(4);
        }
        let status = status_ptr as u32;
        let detail = detail_ptr as u32;
        let card_result = call_lanes(c, SLOGIN_MC_POLL, [status_ptr, detail_ptr, 0, 0])?;
        let mut status_val = c.lw(status);
        if status_val == 0 {
            let state = gp_state(c);
            let op = c.lw(state.wrapping_add(ST_OPERATION));
            if op != 0 {
                return Ok(8);
            }
            status_val = c.lw(status);
        }
        if status_val != 2 {
            return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [card_result, 0, 0, 0]);
        }
        let state_addr = gp_state(c);
        if card_result != 0 {
            let op = c.lw(state_addr.wrapping_add(ST_OPERATION));
            if op != 4 && op != 5 {
                return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [card_result, 0, 0, 0]);
            }
        }
        // Operation 1 sets the flag byte on success; every operation but 4 clears it otherwise.
        {
            let op = c.lw(state_addr.wrapping_add(ST_OPERATION));
            let mut clear_flag = true;
            if op != 1 {
                let _ = gp_state(c);
            } else {
                if card_result == 0 {
                    c.sb(state_addr.wrapping_add(ST_CREATED), 1u64);
                }
                let state = gp_state(c);
                let op_again = c.lw(state.wrapping_add(ST_OPERATION));
                let _ = gp_state(c);
                if op_again == op {
                    clear_flag = false;
                }
            }
            if clear_flag {
                let state = gp_state(c);
                let op_now = c.lw(state.wrapping_add(ST_OPERATION));
                if op_now != 4 {
                    c.sb(state.wrapping_add(ST_CREATED), 0u64);
                }
            }
        }
        // Operation 6: write the record (step 5), or check the read record's size and decrypt it.
        let state_op6 = gp_state(c);
        let op_a1 = c.lw(state_op6.wrapping_add(ST_OPERATION));
        let _ = gp_state(c);
        let state_for_op8: u32;
        if op_a1 != 6 {
            state_for_op8 = gp_state(c);
        } else {
            let step = c.lw(state_op6.wrapping_add(ST_STEP));
            if step == 5 {
                c.sw(status, 1);
                let r = call_lanes(c, SLOGIN_STORE_WRITE_RECORD, [0, 0, 0, 0])?;
                return Ok(r);
            }
            if step != op_a1 {
                state_for_op8 = gp_state(c);
            } else {
                let buffer = c.lw(state_op6.wrapping_add(ST_RECORD_BUFFER));
                let header = call_lanes(c, SLOGIN_STORE_GET_BLOCK_HEADER, [buffer, 0, 0, 0])?;
                call_lanes(c, SLOGIN_STORE_WRITE_SENTINEL, [header, 0, 0, 0])?;
                let state = gp_state(c);
                let rec_size = c.lw(state.wrapping_add(ST_RECORD_SIZE));
                let calc = call_lanes(c, SLOGIN_STORE_CALC_ALLOC_SIZE, [rec_size, 2, 0, 0])?;
                let detail_val = c.lw(detail);
                if calc != detail_val {
                    return Ok(0x6e);
                }
                let state = gp_state(c);
                let rec_size = c.lw(state.wrapping_add(ST_RECORD_SIZE));
                c.sw(detail, rec_size);
                let state = gp_state(c);
                let buffer = c.lw(state.wrapping_add(ST_RECORD_BUFFER));
                let rec_size = c.lw(state.wrapping_add(ST_RECORD_SIZE));
                let dec = call_lanes(c, SLOGIN_STORE_DECRYPT, [buffer, rec_size, 0, 0])?;
                if dec != 0 {
                    return call_lanes(c, SLOGIN_STORE_MAP_CIPHER_ERROR, [dec, 0, 0, 0]);
                }
                if card_result != 0 {
                    state_for_op8 = gp_state(c);
                } else {
                    let state = gp_state(c);
                    call_lanes(
                        c,
                        SLOGIN_STORE_HASH_DIRECTORY,
                        [sx(state.wrapping_add(ST_DIR_HASH)) as u64, 0, 0, 0],
                    )?;
                    state_for_op8 = gp_state(c);
                }
            }
        }
        // Operation 8: read the record (step 5), or check its size and verify it (step 10).
        let state_p = state_for_op8;
        let op8 = c.lw(state_p.wrapping_add(ST_OPERATION));
        let op_after: u32;
        if op8 != 8 {
            op_after = c.lw(state_p.wrapping_add(ST_OPERATION)) as u32;
        } else {
            let step = c.lw(state_p.wrapping_add(ST_STEP));
            if step == 5 {
                c.sw(status, 1);
                let r = call_lanes(c, SLOGIN_STORE_READ_RECORD, [0, 0, 0, 0])?;
                return Ok(r);
            }
            if step != 0xa {
                op_after = c.lw(state_p.wrapping_add(ST_OPERATION)) as u32;
            } else {
                let buffer = c.lw(state_p.wrapping_add(ST_RECORD_BUFFER));
                let block_header = call_lanes(c, SLOGIN_STORE_GET_BLOCK_HEADER, [buffer, 0, 0, 0])?;
                let state = gp_state(c);
                let rec_size = c.lw(state.wrapping_add(ST_RECORD_SIZE));
                let calc = call_lanes(c, SLOGIN_STORE_CALC_ALLOC_SIZE, [rec_size, 1, 0, 0])?;
                let detail_val = c.lw(detail);
                let result;
                if calc != detail_val {
                    result = 0x6e;
                } else {
                    let state = gp_state(c);
                    let rec_size = c.lw(state.wrapping_add(ST_RECORD_SIZE));
                    c.sw(detail, rec_size);
                    result = call_lanes(c, SLOGIN_STORE_VERIFY_RECORD, [0, 0, 0, 0])?;
                }
                call_lanes(c, SLOGIN_STORE_WRITE_SENTINEL, [block_header, 0, 0, 0])?;
                return Ok(result);
            }
        }
        let sub = sx(op_after.wrapping_sub(4));
        let directory_op = sub < 2;
        if !directory_op {
            let st = c.lw(status);
            if st == 2 {
                c.sw(state_p.wrapping_add(ST_STEP), 0);
                c.sw(state_p.wrapping_add(ST_OPERATION), 0);
            }
            return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [card_result, 0, 0, 0]);
        }
        let step = c.lw(state_p.wrapping_add(ST_STEP));
        if step == 4 {
            if card_result != 0 {
                c.sb(state_p.wrapping_add(ST_CREATED), 0u64);
                return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [card_result, 0, 0, 0]);
            }
            call_lanes(c, SLOGIN_MC_GET_FILE_STATE, [sx(state_p) as u64, 0, 0, 0])?;
            c.sw(status, 1);
            let r = call_lanes(c, SLOGIN_STORE_SEEK_TO_START, [0, 0, 0, 0])?;
            return Ok(r);
        }
        if step == 9 {
            if card_result != 0 {
                c.sb(state_p.wrapping_add(ST_CREATED), 0u64);
                return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [card_result, 0, 0, 0]);
            }
            let flag = c.lbu(state_p.wrapping_add(ST_CREATED));
            if flag != 0 {
                c.sb(state_p.wrapping_add(ST_CREATED), 0u64);
                c.sw(status, 2);
                return Ok(0);
            }
            c.sb(state_p.wrapping_add(ST_CREATED), 0u64);
            c.sw(status, 1);
            let r = call_lanes(c, SLOGIN_STORE_READ_DIR_HEADER, [0, 0, 0, 0])?;
            return Ok(r);
        }
        if step == 7 {
            let status_to_write: u64;
            if card_result == 0 {
                let capacity = c.lw(state_p.wrapping_add(ST_RECORD_CAPACITY));
                let count = c.lw(state_p.wrapping_add(ST_RECORD_COUNT));
                if count != capacity {
                    status_to_write = 1;
                    c.sw(status, status_to_write);
                    let r = call_lanes(c, SLOGIN_STORE_LOAD_DIR_ENTRY, [0, 0, 0, 0])?;
                    return Ok(r);
                }
                status_to_write = 2;
            } else if card_result == 0xa {
                status_to_write = 2;
            } else {
                c.sb(state_p.wrapping_add(ST_CREATED), 0u64);
                return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [card_result, 0, 0, 0]);
            }
            c.sw(status, status_to_write);
            let state = gp_state(c);
            let dir_buffer = c.lw(state.wrapping_add(ST_DIR_BUFFER));
            call_lanes(c, SLOGIN_STORE_WRITE_SENTINEL, [dir_buffer, 0, 0, 0])?;
            call_lanes(c, SLOGIN_STORE_HASH_DIRECTORY, [sx(base) as u64, 0, 0, 0])?;
            let state = gp_state(c);
            let op = c.lw(state.wrapping_add(ST_OPERATION));
            let hash = c.lw(base);
            if op != 5 {
                c.sw(state.wrapping_add(ST_DIR_HASH), hash);
                return Ok(0);
            }
            let cmp = call_lanes(
                c,
                LIBC_MEMCMP,
                [
                    sx(base) as u64,
                    sx(state.wrapping_add(ST_DIR_HASH)) as u64,
                    4,
                    0,
                ],
            )?;
            return Ok(if cmp == 0 { 0 } else { 9 });
        }
        if card_result != 0 {
            return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [card_result, 0, 0, 0]);
        }
        c.sw(status, 1);
        let r = call_lanes(c, SLOGIN_STORE_READ_DIR_HEADER, [0, 0, 0, 0])?;
        Ok(r)
    })
}

// --- SLoginStore_SetIconSys (0x003fcdc8). ------------------------------------------------------

/// `int SLoginStore_SetIconSys(const IconSys* icon)` (0x3fcdc8): hand the save icon description
/// to the memory-card layer when initialised and map its result; 2 when uninitialised.
pub fn slogin_store_set_icon_sys(c: &mut Cpu, icon: u64) -> R<u64> {
    let init = call_lanes(c, SLOGIN_STORE_IS_INITIALIZED, [icon, 0, 0, 0])?;
    if init == 0 {
        return Ok(2);
    }
    let code = call_lanes(c, SLOGIN_MC_SET_ICON_SYS, [icon, 0, 0, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [code, 0, 0, 0])
}

// --- SLoginStore_AllocBlock (0x003fce10), held under Rule 4. ----------------------------------

/// `int SLoginStore_AllocBlock(void** out, Heap* heap, uint payload_bytes, int format)`
/// (0x3fce10): allocate a zeroed block, stamp the 12-byte sentinel at its start and store the
/// payload pointer (`block + 12`) in `*out`. Held under Rule 4 (`SLoginStore_GetAlignment`'s
/// out-record at `frame+0`).
#[allow(dead_code)]
pub fn slogin_store_alloc_block(
    c: &mut Cpu,
    out: u64,
    heap: u64,
    payload_bytes: u64,
    format: u64,
) -> R<u64> {
    with_stack(c, 0x10, |c, base| {
        c.sw(base, 4);
        c.sw(base.wrapping_add(4), 1);
        call_lanes(
            c,
            SLOGIN_STORE_GET_ALIGNMENT,
            [format, sx(base) as u64, sx(base | 4) as u64, 0],
        )?;
        let calc = call_lanes(
            c,
            SLOGIN_STORE_CALC_ALLOC_SIZE,
            [payload_bytes, format, 0, 0],
        )?;
        if out == 0 {
            return Ok(4);
        }
        let align = c.lw(base);
        let alloc = call_lanes(c, TIB_EXT_MEM_ALLOC, [heap, calc, align, 0])?;
        c.sw(out as u32, alloc);
        if alloc == 0 {
            return Ok(6);
        }
        call_lanes(c, LIBC_MEMSET, [alloc, 0, calc, 0])?;
        let block = c.lw(out as u32) as u32;
        wr64u(c, block, BLOCK_MAGIC_QWORD);
        wr32u(c, block.wrapping_add(8), BLOCK_MAGIC_WORD);
        let current = c.lw(out as u32) as u32;
        let payload = sx(current.wrapping_add(BLOCK_HEADER_BYTES));
        c.sw(out as u32, payload);
        Ok(0)
    })
}

// --- SLoginStore_FreeBlock (0x003fcf00). -------------------------------------------------------

/// `int SLoginStore_FreeBlock(void* payload, Heap* heap, uint payload_bytes, int format)`
/// (0x3fcf00): free the block 12 bytes before `payload` with the same rounded size and
/// alignment; returns 4 for a null payload, else 0.
pub fn slogin_store_free_block(
    c: &mut Cpu,
    payload: u64,
    heap: u64,
    payload_bytes: u64,
    format: u64,
) -> R<u64> {
    with_stack(c, 0x10, |c, base| {
        c.sw(base, 4);
        c.sw(base.wrapping_add(4), 1);
        call_lanes(
            c,
            SLOGIN_STORE_GET_ALIGNMENT,
            [format, sx(base) as u64, sx(base | 4) as u64, 0],
        )?;
        let calc = call_lanes(
            c,
            SLOGIN_STORE_CALC_ALLOC_SIZE,
            [payload_bytes, format, 0, 0],
        )?;
        if payload == 0 {
            return Ok(4);
        }
        call_lanes(
            c,
            TIB_EXT_MEM_FREE,
            [
                heap,
                sx((payload as u32).wrapping_sub(BLOCK_HEADER_BYTES)) as u64,
                calc,
                0,
            ],
        )?;
        Ok(0)
    })
}

// --- SLoginStore_GetBlockSize (0x003fcf98). ----------------------------------------------------

/// `int SLoginStore_GetBlockSize(uint payload_bytes, uint* size)` (0x3fcf98): write the
/// allocation size of a format-2 payload to `*size`; returns 4 for a null pointer, else 0.
pub fn slogin_store_get_block_size(c: &mut Cpu, payload_bytes: u64, out: u64) -> R<u64> {
    if out == 0 {
        return Ok(4);
    }
    let size = call_lanes(c, SLOGIN_STORE_CALC_ALLOC_SIZE, [payload_bytes, 2, 0, 0])?;
    c.sw(out as u32, size);
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_slogin_store_close(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_close(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// Adapter of the held `SLoginStore_Write` (Rule 4); used by the boundary test only.
#[allow(dead_code)]
fn a_slogin_store_write(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_write(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_slogin_store_read(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_read(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_slogin_store_count_records(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_count_records(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_store_get_record_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_get_record_size(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_store_get_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_get_info(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// Adapter of the held `SLoginStore_Poll` (Rule 4); used by the boundary test only.
#[allow(dead_code)]
fn a_slogin_store_poll(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_poll(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_slogin_store_set_icon_sys(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_set_icon_sys(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// Adapter of the held `SLoginStore_AllocBlock` (Rule 4); used by the boundary test only.
#[allow(dead_code)]
fn a_slogin_store_alloc_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_alloc_block(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_store_free_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_free_block(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_store_get_block_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_get_block_size(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `SLoginStore_Write` (0x003fc548), `SLoginStore_Poll` (0x003fca40) and
/// `SLoginStore_AllocBlock` (0x003fce10) are held out under Rule 4 (legacy callee out-records in
/// their private guest frames; see the module header); their old bodies stay installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_c4e8, a_slogin_store_close, "SLoginStore_Close"),
    (0x003f_c708, a_slogin_store_read, "SLoginStore_Read"),
    (
        0x003f_c850,
        a_slogin_store_count_records,
        "SLoginStore_CountRecords",
    ),
    (
        0x003f_c8f8,
        a_slogin_store_get_record_size,
        "SLoginStore_GetRecordSize",
    ),
    (0x003f_c990, a_slogin_store_get_info, "SLoginStore_GetInfo"),
    (
        0x003f_cdc8,
        a_slogin_store_set_icon_sys,
        "SLoginStore_SetIconSys",
    ),
    (
        0x003f_cf00,
        a_slogin_store_free_block,
        "SLoginStore_FreeBlock",
    ),
    (
        0x003f_cf98,
        a_slogin_store_get_block_size,
        "SLoginStore_GetBlockSize",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `slogin_8`).
    const GATE: u32 = DATA + 0x2900;
    const MAGIC: u32 = 0x5e21_0021;

    // Result / fake-configuration words: DATA + 0x10000 .. 0x12000.
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x11000;

    const CFG_INIT: u32 = 0x00;
    const CFG_FIND: u32 = 0x04;
    const CFG_HASH: u32 = 0x08;
    const CFG_DESC: u32 = 0x0c;
    const CFG_HDIR: u32 = 0x10;
    const CFG_SEEK: u32 = 0x14;
    const CFG_CLOSE: u32 = 0x18;
    const CFG_ICON: u32 = 0x1c;
    const CFG_ALIGN_A: u32 = 0x20;
    const CFG_ALIGN_B: u32 = 0x24;
    const CFG_CALC: u32 = 0x28;
    const CFG_ALLOC: u32 = 0x2c;
    const CFG_ADD: u32 = 0x30;
    const CFG_SETCRC: u32 = 0x34;
    const CFG_WRITE_REC: u32 = 0x38;
    const CFG_READ_REC: u32 = 0x3c;
    const CFG_READDIR: u32 = 0x40;
    const CFG_DECRYPT: u32 = 0x44;
    const CFG_VERIFY: u32 = 0x48;
    const CFG_MEMCMP: u32 = 0x4c;
    const CFG_POLL_CARD: u32 = 0x50;
    const CFG_POLL_STATUS: u32 = 0x54;
    const CFG_POLL_DETAIL: u32 = 0x58;
    const CFG_LOAD: u32 = 0x5c;

    // Fixture regions: DATA + 0x14000 .. 0x20000.
    const DIR_BUF: u32 = DATA + 0x14000;
    const STATE_BUF: u32 = DATA + 0x15000;
    const RECORD_BUF: u32 = DATA + 0x16000;
    const PAYLOAD_BUF: u32 = DATA + 0x17000;
    const OUT_BUF: u32 = DATA + 0x18000;
    const DESC_BUF: u32 = DATA + 0x19000;
    const WORD_BUF: u32 = DATA + 0x19020;
    const POLL_STATUS: u32 = DATA + 0x19030;
    const POLL_DETAIL: u32 = DATA + 0x19034;
    const BLOCK_BUF: u32 = DATA + 0x1a000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn cfg(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn write_magic_bytes(c: &mut Cpu) {
        for (i, b) in b"TAG SENTINEL".iter().enumerate() {
            c.bus.write8(0x0049_7550 + i as u32, *b);
        }
    }

    fn defaults(c: &mut Cpu) {
        put32(c, CFG + CFG_INIT, 1);
        put32(c, CFG + CFG_FIND, 0);
        put32(c, CFG + CFG_HASH, 0);
        put32(c, CFG + CFG_DESC, DESC_BUF);
        put32(c, CFG + CFG_HDIR, 0x1234_5678);
        put32(c, CFG + CFG_SEEK, 0);
        put32(c, CFG + CFG_CLOSE, 0);
        put32(c, CFG + CFG_ICON, 0);
        put32(c, CFG + CFG_ALIGN_A, 4);
        put32(c, CFG + CFG_ALIGN_B, 1);
        put32(c, CFG + CFG_CALC, 0x40);
        put32(c, CFG + CFG_ALLOC, 0);
        put32(c, CFG + CFG_ADD, 0);
        put32(c, CFG + CFG_SETCRC, 0);
        put32(c, CFG + CFG_WRITE_REC, 0x11);
        put32(c, CFG + CFG_READ_REC, 0x22);
        put32(c, CFG + CFG_READDIR, 0x55);
        put32(c, CFG + CFG_DECRYPT, 0);
        put32(c, CFG + CFG_VERIFY, 0);
        put32(c, CFG + CFG_MEMCMP, 0);
        put32(c, CFG + CFG_POLL_CARD, 0);
        put32(c, CFG + CFG_POLL_STATUS, 2);
        put32(c, CFG + CFG_POLL_DETAIL, 0x40);
        put32(c, CFG + CFG_LOAD, 0x33);
        put32(c, DESC_BUF + 4, WORD_BUF);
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

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_hdirectory s15 OVERRIDE_003FBBE0 f_003fbbe0__generated |c| {
            let out = c.g[A0][0] as u32;
            let v = cfg(c, CFG_HDIR);
            c.sw(out, v as u64);
            answer(c, 0)
        };
        fake_start_close s14 OVERRIDE_003F9B38 f_003f9b38__generated |c| {
            let v = cfg(c, CFG_CLOSE);
            answer(c, v)
        };
        fake_map_mc s15 OVERRIDE_003FB810 f_003fb810__generated |c| {
            let a0 = c.g[A0][0];
            let v = if a0 == 0 {
                0
            } else {
                (a0 as u32).wrapping_add(0x64)
            };
            answer(c, v)
        };
        fake_find_record s15 OVERRIDE_003FBA20 f_003fba20__generated |c| {
            let v = cfg(c, CFG_FIND);
            answer(c, v)
        };
        fake_hash s15 OVERRIDE_003FBB50 f_003fbb50__generated |c| {
            let out = c.g[A2][0] as u32;
            let err = cfg(c, CFG_HASH);
            if err == 0 {
                let desc = cfg(c, CFG_DESC);
                c.sw(out, desc as u64);
            }
            answer(c, err)
        };
        fake_add_record s15 OVERRIDE_003FBAD0 f_003fbad0__generated |c| {
            let v = cfg(c, CFG_ADD);
            answer(c, v)
        };
        fake_set_crc s15 OVERRIDE_003FBA78 f_003fba78__generated |c| {
            let v = cfg(c, CFG_SETCRC);
            answer(c, v)
        };
        fake_start_seek s14 OVERRIDE_003F9C48 f_003f9c48__generated |c| {
            let v = cfg(c, CFG_SEEK);
            answer(c, v)
        };
        fake_is_initialized s15 OVERRIDE_003FC0D8 f_003fc0d8__generated |c| {
            let v = cfg(c, CFG_INIT);
            answer(c, v)
        };
        fake_set_icon s14 OVERRIDE_003FA240 f_003fa240__generated |c| {
            let v = cfg(c, CFG_ICON);
            answer(c, v)
        };
        fake_get_alignment s15 OVERRIDE_003FB858 f_003fb858__generated |c| {
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            let va = cfg(c, CFG_ALIGN_A);
            let vb = cfg(c, CFG_ALIGN_B);
            c.sw(a1, va as u64);
            c.sw(a2, vb as u64);
            let fmt = c.g[A0][0];
            answer(c, (fmt < 5) as u32)
        };
        fake_calc_alloc s15 OVERRIDE_003FB898 f_003fb898__generated |c| {
            let v = cfg(c, CFG_CALC);
            answer(c, v)
        };
        fake_alloc s07 OVERRIDE_00266728 f_00266728__generated |c| {
            let v = cfg(c, CFG_ALLOC);
            answer(c, v)
        };
        fake_free s07 OVERRIDE_00266760 f_00266760__generated |c| answer(c, 0);
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let v = c.g[A0][0] as u32;
            answer(c, v)
        };
        fake_get_block_header s15 OVERRIDE_003FB910 f_003fb910__generated |c| {
            let a0 = c.g[A0][0] as u32;
            answer(c, a0.wrapping_sub(0xc))
        };
        fake_write_sentinel s15 OVERRIDE_003FB9A0 f_003fb9a0__generated |c| answer(c, 0);
        fake_decrypt s15 OVERRIDE_003FBCD8 f_003fbcd8__generated |c| {
            let v = cfg(c, CFG_DECRYPT);
            answer(c, v)
        };
        fake_map_cipher s15 OVERRIDE_003FB828 f_003fb828__generated |c| {
            let a0 = c.g[A0][0];
            let v = if a0 == 0 {
                0
            } else {
                (a0 as u32).wrapping_add(0xc8)
            };
            answer(c, v)
        };
        fake_mc_poll s14 OVERRIDE_003FA040 f_003fa040__generated |c| {
            let status = c.g[A0][0] as u32;
            let detail = c.g[A1][0] as u32;
            let st = cfg(c, CFG_POLL_STATUS);
            let dt = cfg(c, CFG_POLL_DETAIL);
            c.sw(status, st as u64);
            c.sw(detail, dt as u64);
            let card = cfg(c, CFG_POLL_CARD);
            answer(c, card)
        };
        fake_write_record s15 OVERRIDE_003FBED0 f_003fbed0__generated |c| {
            let v = cfg(c, CFG_WRITE_REC);
            answer(c, v)
        };
        fake_read_record s15 OVERRIDE_003FBF80 f_003fbf80__generated |c| {
            let v = cfg(c, CFG_READ_REC);
            answer(c, v)
        };
        fake_verify_record s15 OVERRIDE_003FBFE0 f_003fbfe0__generated |c| {
            let v = cfg(c, CFG_VERIFY);
            answer(c, v)
        };
        fake_seek_to_start s15 OVERRIDE_003FBDB8 f_003fbdb8__generated |c| {
            let v = cfg(c, CFG_SEEK);
            answer(c, v)
        };
        fake_read_dir_header s15 OVERRIDE_003FBDF0 f_003fbdf0__generated |c| {
            let v = cfg(c, CFG_READDIR);
            answer(c, v)
        };
        fake_load_dir_entry s15 OVERRIDE_003FBE40 f_003fbe40__generated |c| {
            let v = cfg(c, CFG_LOAD);
            answer(c, v)
        };
        fake_memcmp s15 OVERRIDE_00415FC8 f_00415fc8__generated |c| {
            let v = cfg(c, CFG_MEMCMP);
            answer(c, v)
        };
        fake_get_file_state s14 OVERRIDE_003F95E8 f_003f95e8__generated |c| answer(c, 0);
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
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            defaults(c);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    macro_rules! wrapped_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- SLoginStore_Close. --------------------------------------------------------------------
    // Branches: HashDirectory writes the hash word into the directory; StartClose answers zero and
    // nonzero (mapped through MapMcError); state hash/step/operation/count/data-end writes.

    wrapped_pair!(
        old_close,
        new_close,
        ssx3_ee::s15::f_003fc4e8__generated,
        a_slogin_store_close
    );

    #[test]
    fn slogin_store_close_boundary() {
        run(old_close, new_close, 0x003f_c4e8, 120, &|c, r, seed| {
            fill(c, r, DIR_BUF, 0x70 / 4);
            fill(c, r, STATE_BUF, 0x100 / 4);
            put32(c, GAME_GP + STATE_GP, STATE_BUF);
            put32(c, CFG + CFG_HDIR, r.next_u32());
            let close = match seed % 5 {
                0 => 0,
                1 => r.next_u32() | 1,
                2 => 0xffff_ffff,
                3 => 0xffff_fffe,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_CLOSE, close);
            c.g[A0][0] = sx(DIR_BUF + 4 * (r.next_u32() % 2));
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- SLoginStore_Read. ---------------------------------------------------------------------
    // Branches: aligned and unaligned header copies; FindRecord missing (returns 7), size mismatch
    // (returns 0x6e), and a present record of matching size seeking to its offset and mapping the
    // card result (zero/nonzero).

    wrapped_pair!(
        old_read,
        new_read,
        ssx3_ee::s15::f_003fc708__generated,
        a_slogin_store_read
    );

    #[test]
    fn slogin_store_read_boundary() {
        run(old_read, new_read, 0x003f_c708, 120, &|c, r, seed| {
            let dir = DIR_BUF + 4 * ((seed / 2) % 2);
            let state = STATE_BUF + 4 * (seed % 2);
            fill(c, r, DIR_BUF, 0x70 / 4);
            fill(c, r, STATE_BUF, 0x100 / 4);
            fill(c, r, RECORD_BUF, 0x10 / 4);
            put32(c, GAME_GP + STATE_GP, state);
            let rec_size = r.next_u32() | 1;
            let offset = r.next_u32();
            put32(c, RECORD_BUF + ENTRY_OFFSET, offset);
            put32(c, RECORD_BUF + ENTRY_SIZE, rec_size);
            let found = if seed % 5 == 0 { 0 } else { RECORD_BUF };
            put32(c, CFG + CFG_FIND, found);
            let input_size = if seed % 3 == 0 && found != 0 {
                rec_size.wrapping_add(4)
            } else {
                rec_size
            };
            let seek = match seed % 6 {
                0 => 0,
                1 => r.next_u32() | 1,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_SEEK, seek);
            let kind = r.next_u32();
            let occ = r.next_u32();
            c.g[A0][0] = sx(dir);
            c.g[A1][0] = sx(kind);
            c.g[A2][0] = sx(occ);
            c.g[A3][0] = sx(PAYLOAD_BUF + 4 * (seed % 4));
            c.g[T0][0] = sx(input_size);
        });
    }

    // --- SLoginStore_CountRecords. -------------------------------------------------------------
    // Branches: uninitialised (2), null store (4), null count (4), empty directory (0), records of
    // matching and other kinds counted into *count (the kind comparison is whole-register).

    wrapped_pair!(
        old_count_records,
        new_count_records,
        ssx3_ee::s15::f_003fc850__generated,
        a_slogin_store_count_records
    );

    #[test]
    fn slogin_store_count_records_boundary() {
        run(
            old_count_records,
            new_count_records,
            0x003f_c850,
            120,
            &|c, r, seed| {
                fill(c, r, STATE_BUF, 0x100 / 4);
                put32(c, GAME_GP + STATE_GP, STATE_BUF);
                let records = DATA + 0x16000;
                let n = (seed % 5) as u32;
                put32(c, STATE_BUF + ST_RECORDS, records);
                put32(c, STATE_BUF + ST_RECORD_COUNT, n);
                let kinds = [1u32, 2, 1, 3, 1];
                for i in 0..5u32 {
                    put32(c, records + 0x10 * i, kinds[i as usize]);
                }
                let kind_u = match seed % 4 {
                    0 => 1u64,
                    1 => 2u64,
                    2 => 3u64,
                    _ => (seed as u64) << 32 | 1,
                };
                let init = if seed % 7 == 0 { 0 } else { 1 };
                put32(c, CFG + CFG_INIT, init);
                let store = if seed % 11 == 0 { 0 } else { STATE_BUF };
                let out = if seed % 13 == 0 { 0 } else { WORD_BUF };
                if out != 0 {
                    put32(c, WORD_BUF, r.next_u32());
                }
                c.g[A0][0] = sx(store);
                c.g[A1][0] = kind_u;
                c.g[A2][0] = sx(out);
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SLoginStore_GetRecordSize. ------------------------------------------------------------
    // Branches: uninitialised (2), null store (4), null size (4), record missing (7, *size cleared),
    // record present (size written, returns 0).

    wrapped_pair!(
        old_get_record_size,
        new_get_record_size,
        ssx3_ee::s15::f_003fc8f8__generated,
        a_slogin_store_get_record_size
    );

    #[test]
    fn slogin_store_get_record_size_boundary() {
        run(
            old_get_record_size,
            new_get_record_size,
            0x003f_c8f8,
            120,
            &|c, r, seed| {
                fill(c, r, STATE_BUF, 0x100 / 4);
                fill(c, r, RECORD_BUF, 0x10 / 4);
                put32(c, GAME_GP + STATE_GP, STATE_BUF);
                put32(c, RECORD_BUF + ENTRY_SIZE, r.next_u32());
                let init = if seed % 6 == 0 { 0 } else { 1 };
                put32(c, CFG + CFG_INIT, init);
                let found = if seed % 5 == 0 { 0 } else { RECORD_BUF };
                put32(c, CFG + CFG_FIND, found);
                let store = if seed % 7 == 0 { 0 } else { STATE_BUF };
                let out = if seed % 11 == 0 { 0 } else { WORD_BUF };
                if out != 0 {
                    put32(c, WORD_BUF, r.next_u32());
                }
                c.g[A0][0] = sx(store);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(out);
            },
        );
    }

    // --- SLoginStore_GetInfo. ------------------------------------------------------------------
    // Branches: null out (4); aligned and unaligned 0x64-byte copies of the store header to out
    // (returns 0). Leaf: no guest calls.

    wrapped_pair!(
        old_get_info,
        new_get_info,
        ssx3_ee::s15::f_003fc990__generated,
        a_slogin_store_get_info
    );

    #[test]
    fn slogin_store_get_info_boundary() {
        fakes::boundary_mapped(
            old_get_info,
            new_get_info,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x003f_c990, 0);
                c.pc = 0x003f_c990;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                defaults(c);
                let state = STATE_BUF + 4 * ((seed / 2) % 2);
                let out = if seed % 7 == 0 {
                    0
                } else {
                    OUT_BUF + 4 * (seed % 2)
                };
                fill(c, &mut r, STATE_BUF, 0x100 / 4);
                fill(c, &mut r, OUT_BUF, 0x100 / 4);
                put32(c, GAME_GP + STATE_GP, state);
                arm(c);
                c.g[A0][0] = sx(out);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginStore_SetIconSys. ---------------------------------------------------------------
    // Branches: uninitialised (returns 2, no icon call); initialised (hands the icon to the card
    // layer, maps the result).

    wrapped_pair!(
        old_set_icon_sys,
        new_set_icon_sys,
        ssx3_ee::s15::f_003fcdc8__generated,
        a_slogin_store_set_icon_sys
    );

    #[test]
    fn slogin_store_set_icon_sys_boundary() {
        run(
            old_set_icon_sys,
            new_set_icon_sys,
            0x003f_cdc8,
            120,
            &|c, r, seed| {
                fill(c, r, STATE_BUF, 0x100 / 4);
                put32(c, GAME_GP + STATE_GP, STATE_BUF);
                let init = if seed % 5 == 0 { 0 } else { 1 };
                put32(c, CFG + CFG_INIT, init);
                let icon = match seed % 4 {
                    0 => 0,
                    1 => r.next_u32() | 1,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(
                    c,
                    CFG + CFG_ICON,
                    match seed % 3 {
                        0 => 0,
                        1 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = sx(icon);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SLoginStore_FreeBlock. ----------------------------------------------------------------
    // Branches: null payload (returns 4, no free); non-null payload (GetAlignment/CalcAllocSize
    // then TibExtMemFree(heap, payload-12, computed size), returns 0). The alignment out word is
    // filled in the lent stack scratch and not read back; the old dead a3 load of it is omitted.

    wrapped_pair!(
        old_free_block,
        new_free_block,
        ssx3_ee::s15::f_003fcf00__generated,
        a_slogin_store_free_block
    );

    #[test]
    fn slogin_store_free_block_boundary() {
        run(
            old_free_block,
            new_free_block,
            0x003f_cf00,
            120,
            &|c, r, seed| {
                fill(c, r, PAYLOAD_BUF, 0x100 / 4);
                put32(c, CFG + CFG_ALIGN_A, if seed % 2 == 0 { 4 } else { 8 });
                put32(c, CFG + CFG_ALIGN_B, 1);
                put32(
                    c,
                    CFG + CFG_CALC,
                    match seed % 4 {
                        0 => 0,
                        1 => 0x40,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                let payload = if seed % 5 == 0 {
                    0
                } else {
                    PAYLOAD_BUF + 0xc + 0x10 * (seed % 4)
                };
                let heap = DATA + 0x1b000;
                let bytes = r.next_u32() | 1;
                let format = (seed % 7) as u32;
                c.g[A0][0] = sx(payload);
                c.g[A1][0] = sx(heap);
                c.g[A2][0] = sx(bytes);
                c.g[A3][0] = sx(format);
            },
        );
    }

    // --- SLoginStore_GetBlockSize. -------------------------------------------------------------
    // Branches: null size pointer (returns 4, no call); non-null out (calls CalcAllocSize with
    // format 2, writes the size, returns 0).

    wrapped_pair!(
        old_get_block_size,
        new_get_block_size,
        ssx3_ee::s15::f_003fcf98__generated,
        a_slogin_store_get_block_size
    );

    #[test]
    fn slogin_store_get_block_size_boundary() {
        run(
            old_get_block_size,
            new_get_block_size,
            0x003f_cf98,
            120,
            &|c, r, seed| {
                put32(
                    c,
                    CFG + CFG_CALC,
                    match seed % 4 {
                        0 => 0,
                        1 => 0x40,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                let out = if seed % 5 == 0 { 0 } else { WORD_BUF };
                if out != 0 {
                    put32(c, WORD_BUF, r.next_u32());
                }
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = sx(out);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SLoginStore_Write (held under Rule 4). ------------------------------------------------
    // Branches: aligned/unaligned header copies; hash error early return; record found (Update/
    // SetRecordCrc path) vs absent (AddRecord path); directory rehash and seek mapped; the hash
    // fake fills the stack out slot with a descriptor pointer whose CRC word is written unaligned
    // into the state.

    wrapped_pair!(
        old_write,
        new_write,
        ssx3_ee::s15::f_003fc548__generated,
        a_slogin_store_write
    );

    #[test]
    fn slogin_store_write_boundary() {
        run(old_write, new_write, 0x003f_c548, 120, &|c, r, seed| {
            let dir = DIR_BUF + 4 * ((seed / 2) % 2);
            let state = STATE_BUF + 4 * (seed % 2);
            fill(c, r, DIR_BUF, 0x70 / 4);
            fill(c, r, STATE_BUF, 0x100 / 4);
            fill(c, r, RECORD_BUF, 0x10 / 4);
            put32(c, GAME_GP + STATE_GP, state);
            put32(c, RECORD_BUF + ENTRY_OFFSET, r.next_u32());
            put32(c, DESC_BUF + 4, WORD_BUF);
            put32(c, WORD_BUF, r.next_u32());
            put32(c, CFG + CFG_DESC, DESC_BUF);
            put32(c, CFG + CFG_HDIR, r.next_u32());
            let hash_err = if seed % 7 == 0 {
                match seed % 3 {
                    0 => 1,
                    1 => 0xffff_ffff,
                    _ => r.next_u32() | 1,
                }
            } else {
                0
            };
            put32(c, CFG + CFG_HASH, hash_err);
            let found = if seed % 3 == 0 { 0 } else { RECORD_BUF };
            put32(c, CFG + CFG_FIND, found);
            let seek = match seed % 6 {
                0 => 0,
                1 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_SEEK, seek);
            put32(c, STATE_BUF + ST_DATA_END, r.next_u32());
            let kind = r.next_u32();
            let occurrence = r.next_u32();
            let buffer = r.next_u32() & !3;
            let size = r.next_u32();
            c.g[A0][0] = sx(dir);
            c.g[A1][0] = sx(kind);
            c.g[A2][0] = sx(occurrence);
            c.g[A3][0] = sx(buffer);
            c.g[T0][0] = sx(size);
            c.g[T1][0] = 0;
            c.g[T2][0] = 0;
            c.g[T3][0] = 0;
        });
    }

    // --- SLoginStore_AllocBlock (held under Rule 4). -------------------------------------------
    // Branches: null out (returns 4 after the alignment/size calls); allocation failure (stores 0
    // in *out, returns 6); allocation success (zero via fake memset, 12-byte sentinel stamped from
    // the old frame's .rodata copy, payload pointer stored in *out, returns 0). The alignment fake
    // fills frame+0/frame+4 and the typed body reads back frame+0 for TibExtMemAlloc's a2.

    wrapped_pair!(
        old_alloc_block,
        new_alloc_block,
        ssx3_ee::s15::f_003fce10__generated,
        a_slogin_store_alloc_block
    );

    #[test]
    fn slogin_store_alloc_block_boundary() {
        run(
            old_alloc_block,
            new_alloc_block,
            0x003f_ce10,
            120,
            &|c, r, seed| {
                write_magic_bytes(c);
                fill(c, r, BLOCK_BUF, 0x100 / 4);
                put32(c, CFG + CFG_ALIGN_A, if seed % 2 == 0 { 4 } else { 8 });
                put32(c, CFG + CFG_ALIGN_B, 1);
                put32(c, CFG + CFG_CALC, 0x40 + 0x10 * (seed % 4));
                let alloc = if seed % 5 == 0 { 0 } else { BLOCK_BUF };
                put32(c, CFG + CFG_ALLOC, alloc);
                let out = if seed % 7 == 0 { 0 } else { OUT_BUF };
                if out != 0 {
                    put32(c, OUT_BUF, r.next_u32());
                }
                let heap = DATA + 0x1b000;
                let bytes = r.next_u32() | 1;
                let format = (seed % 7) as u32;
                c.g[A0][0] = sx(out);
                c.g[A1][0] = sx(heap);
                c.g[A2][0] = sx(bytes);
                c.g[A3][0] = sx(format);
            },
        );
    }

    // --- SLoginStore_Poll (held under Rule 4). -------------------------------------------------
    // Branches: uninitialised (2); null status (4); null detail (4); status 0 with busy store (8)
    // and idle store (map); status != 2 (map); status 2 with card error and operation not 4/5
    // (map); operation 1 flag set/kept; operation 6 step 5 write, step 6 decrypt success/size
    // mismatch/cipher error, other step; operation 8 step 5 read, step 10 verify success/size
    // mismatch, other step; operations 4/5 step 4 (card ok seek, card error), step 9 (flag set
    // finish, flag clear header, card error), step 7 (more entry, hash store, card 10 no more,
    // hash verify equal/different, card error), any other step (ok header, card error). The
    // directory hash fake writes into the frame stack slot; the typed body reads it back.

    wrapped_pair!(
        old_poll,
        new_poll,
        ssx3_ee::s15::f_003fca40__generated,
        a_slogin_store_poll
    );

    #[test]
    fn slogin_store_poll_boundary() {
        run(old_poll, new_poll, 0x003f_ca40, 280, &|c, r, seed| {
            // 30 deterministic scenarios plus random variations in the same categories.
            let scenario = seed % 30;
            fill(c, r, STATE_BUF, 0x100 / 4);
            fill(c, r, PAYLOAD_BUF, 0x100 / 4);
            put32(c, GAME_GP + STATE_GP, STATE_BUF);
            put32(c, STATE_BUF + ST_RECORD_BUFFER, PAYLOAD_BUF);
            put32(c, STATE_BUF + ST_DIR_BUFFER, DATA + 0x1b000);
            put32(c, STATE_BUF + ST_RECORD_SIZE, 0x40);
            put32(c, STATE_BUF + ST_RECORD_CAPACITY, 4);
            put32(c, STATE_BUF + ST_RECORD_COUNT, 4);
            put32(c, STATE_BUF + ST_CREATED, 0);
            put32(c, CFG + CFG_HDIR, r.next_u32());
            put32(c, CFG + CFG_POLL_DETAIL, 0x40);
            put32(c, CFG + CFG_CALC, 0x40);
            put32(c, CFG + CFG_DECRYPT, 0);
            put32(c, CFG + CFG_VERIFY, 0);
            put32(c, CFG + CFG_MEMCMP, 0);
            let mut status_ptr = POLL_STATUS;
            let mut detail_ptr = POLL_DETAIL;
            put32(c, POLL_STATUS, 0);
            put32(c, POLL_DETAIL, 0x40);
            match scenario {
                0 => put32(c, CFG + CFG_INIT, 0),
                1 => {
                    put32(c, POLL_STATUS, 0);
                    status_ptr = 0;
                }
                2 => detail_ptr = 0,
                3 => {
                    put32(c, CFG + CFG_POLL_STATUS, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 6);
                    put32(c, CFG + CFG_POLL_CARD, 3);
                }
                4 => {
                    put32(c, CFG + CFG_POLL_STATUS, 1);
                    put32(c, CFG + CFG_POLL_CARD, 3);
                }
                5 => {
                    put32(c, CFG + CFG_POLL_STATUS, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 0);
                    put32(c, CFG + CFG_POLL_CARD, 2);
                }
                6 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 3);
                    put32(c, STATE_BUF + ST_OPERATION, 2);
                }
                7 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 4);
                    put32(c, CFG + CFG_SEEK, 0x44);
                }
                8 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 3);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 4);
                    put32(c, STATE_BUF + ST_CREATED, 1);
                }
                9 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 0);
                    put32(c, CFG + CFG_READDIR, 0x55);
                }
                10 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 3);
                    put32(c, STATE_BUF + ST_OPERATION, 5);
                    put32(c, STATE_BUF + ST_STEP, 0);
                }
                11 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 9);
                    put32(c, STATE_BUF + ST_CREATED, 1);
                }
                12 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 9);
                    put32(c, STATE_BUF + ST_CREATED, 0);
                    put32(c, CFG + CFG_READDIR, 0x56);
                }
                13 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 3);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 9);
                    put32(c, STATE_BUF + ST_CREATED, 1);
                }
                14 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 7);
                    put32(c, STATE_BUF + ST_RECORD_CAPACITY, 4);
                    put32(c, STATE_BUF + ST_RECORD_COUNT, 1);
                    put32(c, CFG + CFG_LOAD, 0x33);
                }
                15 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 7);
                    put32(c, STATE_BUF + ST_RECORD_CAPACITY, 4);
                    put32(c, STATE_BUF + ST_RECORD_COUNT, 4);
                    put32(c, STATE_BUF + ST_DIR_HASH, 0xaaaa_bbbb);
                }
                16 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0xa);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 7);
                    put32(c, STATE_BUF + ST_RECORD_CAPACITY, 4);
                    put32(c, STATE_BUF + ST_RECORD_COUNT, 4);
                    put32(c, STATE_BUF + ST_DIR_HASH, 0xcccc_dddd);
                }
                17 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 3);
                    put32(c, STATE_BUF + ST_OPERATION, 4);
                    put32(c, STATE_BUF + ST_STEP, 7);
                    put32(c, STATE_BUF + ST_CREATED, 1);
                }
                18 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 5);
                    put32(c, STATE_BUF + ST_STEP, 7);
                    put32(c, STATE_BUF + ST_RECORD_CAPACITY, 4);
                    put32(c, STATE_BUF + ST_RECORD_COUNT, 4);
                    put32(c, CFG + CFG_MEMCMP, 0);
                }
                19 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 5);
                    put32(c, STATE_BUF + ST_STEP, 7);
                    put32(c, STATE_BUF + ST_RECORD_CAPACITY, 4);
                    put32(c, STATE_BUF + ST_RECORD_COUNT, 4);
                    put32(c, CFG + CFG_MEMCMP, 1);
                }
                20 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 6);
                    put32(c, STATE_BUF + ST_STEP, 5);
                    put32(c, CFG + CFG_WRITE_REC, 0x77);
                }
                21 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 6);
                    put32(c, STATE_BUF + ST_STEP, 6);
                    put32(c, CFG + CFG_POLL_DETAIL, 0x40);
                    put32(c, CFG + CFG_CALC, 0x40);
                    put32(c, CFG + CFG_DECRYPT, 0);
                    put32(c, STATE_BUF + ST_RECORD_SIZE, 0x80);
                }
                22 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 6);
                    put32(c, STATE_BUF + ST_STEP, 6);
                    put32(c, CFG + CFG_POLL_DETAIL, 0x40);
                    put32(c, CFG + CFG_CALC, 0x40);
                    put32(c, CFG + CFG_DECRYPT, 5);
                }
                23 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 6);
                    put32(c, STATE_BUF + ST_STEP, 6);
                    put32(c, CFG + CFG_POLL_DETAIL, 0x40);
                    put32(c, CFG + CFG_CALC, 0x50);
                }
                24 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 6);
                    put32(c, STATE_BUF + ST_STEP, 4);
                }
                25 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 8);
                    put32(c, STATE_BUF + ST_STEP, 5);
                    put32(c, CFG + CFG_READ_REC, 0x88);
                }
                26 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 8);
                    put32(c, STATE_BUF + ST_STEP, 10);
                    put32(c, CFG + CFG_POLL_DETAIL, 0x40);
                    put32(c, CFG + CFG_CALC, 0x40);
                    put32(c, CFG + CFG_VERIFY, 7);
                    put32(c, STATE_BUF + ST_RECORD_SIZE, 0x90);
                }
                27 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 8);
                    put32(c, STATE_BUF + ST_STEP, 10);
                    put32(c, CFG + CFG_POLL_DETAIL, 0x40);
                    put32(c, CFG + CFG_CALC, 0x50);
                }
                28 => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(c, CFG + CFG_POLL_CARD, 0);
                    put32(c, STATE_BUF + ST_OPERATION, 8);
                    put32(c, STATE_BUF + ST_STEP, 9);
                }
                _ => {
                    put32(c, CFG + CFG_POLL_STATUS, 2);
                    put32(
                        c,
                        CFG + CFG_POLL_CARD,
                        if (seed / 30) % 2 == 0 {
                            0
                        } else {
                            r.next_u32() % 3 + 1
                        },
                    );
                    put32(c, STATE_BUF + ST_OPERATION, 1);
                    put32(c, STATE_BUF + ST_STEP, 5);
                    put32(c, STATE_BUF + ST_CREATED, 0);
                }
            }
            c.g[A0][0] = sx(status_ptr);
            c.g[A1][0] = sx(detail_ptr);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }
}
