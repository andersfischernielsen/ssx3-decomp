//! `slogin_7` (dirtysock): the save-record store's layout, directory, checksum/cipher wrappers and
//! lifecycle, native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-slogin-7`).
//!
//! The save-record store state block (`*(gp+0x2a30)`, `sMcState`) and its record table and buffers
//! stay in guest RAM at their game addresses and layouts, accessed through the named offsets
//! below. Calls to every other function stay `call_lanes`/`call_ptr` by address (same-unit and
//! same-file functions included) so the call logs match the generated twins'.
//!
//! `SLoginStore_CalcAllocSize` and `SLoginStore_LoadDirEntry` pass a scratch buffer below `sp` to
//! one legacy callee (`SLoginStore_GetAlignment` / `SLoginStore_GetRecordHeader`) and ignore the
//! callee's writes; they compute the needed values natively, so no legacy private stack output is
//! read back or passed on (accepted Rule 4 bridge: a buffer typed code fills and lends to one
//! call). All other frames below `sp` are absent from the typed code.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the two accepted scratch frames), event back-edge delivery in the directory loops
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due), stale
//! argument lanes for callees that ignore them, and dead `v0` leftovers of the void functions
//! (`SetRecordHeader`, `WriteSentinel`, `GetRecordHeader`, `SetRecordCrc`, `GetAlignment`).
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::slogin_10::finish_checksum;
use crate::tagsunk_2::{call_through, call_wide, request_frame};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SLOGIN_STORE_GET_ALIGNMENT: u32 = 0x003f_b858;
const SLOGIN_STORE_CALC_ALLOC_SIZE: u32 = 0x003f_b898;
const SLOGIN_STORE_GET_BLOCK_HEADER: u32 = 0x003f_b910;
const SLOGIN_STORE_SET_RECORD_HEADER: u32 = 0x003f_b958;
const SLOGIN_STORE_GET_RECORD_HEADER: u32 = 0x003f_b9d0;
const SLOGIN_STORE_ADD_RECORD: u32 = 0x003f_bad0;
const SLOGIN_STORE_MAP_HASH_ERROR: u32 = 0x003f_b840;
const SLOGIN_STORE_MAP_CIPHER_ERROR: u32 = 0x003f_b828;
const SLOGIN_STORE_MAP_MC_ERROR: u32 = 0x003f_b810;
const SLOGIN_STORE_ENCRYPT: u32 = 0x003f_bc40;
const SLOGIN_STORE_DECRYPT: u32 = 0x003f_bcd8;
const SLOGIN_STORE_BEGIN_OPEN: u32 = 0x003f_bd70;
const SLOGIN_STORE_WRITE_SENTINEL: u32 = 0x003f_b9a0;
const SLOGIN_STORE_FREE_BLOCK: u32 = 0x003f_cf00;
const SLOGIN_STORE_ALLOC_BLOCK: u32 = 0x003f_ce10;
const SLOGIN_STORE_IS_INITIALIZED: u32 = 0x003f_c0d8;
const SLOGIN_MC_INIT: u32 = 0x003f_9218;
const SLOGIN_MC_GET_CHECKSUM_IFACE: u32 = 0x003f_a6c8;
const SLOGIN_MC_SHUTDOWN: u32 = 0x003f_9530;
const SLOGIN_MC_START_OPEN: u32 = 0x003f_99b8;
const SLOGIN_MC_START_SEEK: u32 = 0x003f_9c48;
const SLOGIN_MC_START_READ: u32 = 0x003f_9dc0;
const SLOGIN_MC_START_WRITE: u32 = 0x003f_9f00;
const SLOGIN_MC_START_CREATE: u32 = 0x003f_9818;
const SLOGIN_MC_START_DELETE: u32 = 0x003f_9698;
const TIB_EXT_MEM_ALLOC: u32 = 0x0026_6728;
const TIB_EXT_MEM_FREE: u32 = 0x0026_6760;
const MEMCPY: u32 = 0x0041_605c;
const MEMCMP: u32 = 0x0041_5fc8;

// --- Guest data and offsets. -------------------------------------------------------------------

const DATA_PAGE: u32 = 0x0049_0000;
/// The alignment of a block, for every format.
pub(crate) const ALIGNMENT_FIRST: u32 = 4;
const ALIGNMENT_UNIT: u32 = 1;

/// The 12-byte sentinel template at `0x497550` (`"TAG SENTINEL"`) and the block header size.
const BLOCK_HEADER_TEMPLATE: u32 = DATA_PAGE + 0x7550;
const BLOCK_HEADER_BYTES: u32 = 12;

/// `gp` word: the save-record store state block (`sMcState`, 0xac bytes).
const STATE_GP: u32 = 0x2a30;

/// `sMcState` fields.
const CIPHER_KEY: u32 = 0x64;
const CIPHER_KEY_LEN: u32 = 0x68;
const CIPHER_IFACE: u32 = 0x6c;
const HASH_IFACE: u32 = 0x70;
const OPERATION: u32 = 0x74;
const STEP: u32 = 0x78;
const RECORD_BUFFER: u32 = 0x7c;
const DIR_BUFFER: u32 = 0x80;
const RECORD_SIZE: u32 = 0x84;
const RECORD_CRC: u32 = 0x88;
const RECORD_KIND: u32 = 0x8c;
const RECORD_CAPACITY: u32 = 0x90;
const RECORD_COUNT: u32 = 0x94;
const DATA_END: u32 = 0x98;
const RECORDS: u32 = 0x9c;
const HEAP: u32 = 0xa0;
const CREATED: u32 = 0xa8;
const STATE_BYTES: u32 = 0xac;

/// Record-table entry stride and fields.
const RECORD_STRIDE: u32 = 0x10;
const RECORD_OFFSET: u32 = 4;
const ENTRY_SIZE: u32 = 8;
const ENTRY_CRC: u32 = 0xc;

/// Store configuration (`SLoginStore_Init` argument) words.
const CONFIG_MAX_RECORDS: u32 = 0x0;
const CONFIG_DEVICES: u32 = 0x4;
const CONFIG_MC_FUNCS: u32 = 0x8;
const CONFIG_KEY: u32 = 0xc;
const CONFIG_KEY_LEN: u32 = 0x10;
const CONFIG_CIPHER: u32 = 0x14;
const CONFIG_HEAP: u32 = 0x18;

/// Checksum interface (`sMcIfB`) slots: start (used by Init), reset/update/finish (used by Hash).
const HASH_START: u32 = 0x0;
const HASH_RESET: u32 = 0xc;
const HASH_UPDATE: u32 = 0x10;
const HASH_FINAL: u32 = 0x14;
const IFACE_STOP: u32 = 0x4;

/// Cipher interface (`sMcIfA`) slots.
const CIPHER_SET_KEY: u32 = 0xc;
const CIPHER_ENCRYPT: u32 = 0x10;
const CIPHER_DECRYPT: u32 = 0x14;
const CIPHER_RESET: u32 = 0x18;

/// Event back-edge heads of the directory loops.
const FIND_RECORD_HEAD: u32 = 0x003f_ba48;
const SET_RECORD_CRC_HEAD: u32 = 0x003f_baa0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Little-endian 32-bit load at any byte alignment (the old `lwl`/`lwr` pair).
fn rd32_le(c: &mut Cpu, a: u32) -> u32 {
    let mut v = 0u32;
    for i in 0..4u32 {
        v |= (c.lbu(a.wrapping_add(i)) as u32) << (8 * i);
    }
    v
}

/// Little-endian 32-bit store at any byte alignment (the old `swl`/`swr` pair).
fn wr32_le(c: &mut Cpu, a: u32, v: u32) {
    for i in 0..4u32 {
        c.sb(a.wrapping_add(i), ((v >> (8 * i)) & 0xff) as u64);
    }
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds.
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

/// Call `target` with whole 64-bit lanes in `a0`..`a3` and return its whole `v0`.
fn call_lanes(c: &mut Cpu, target: u32, lanes: [u64; 4]) -> R<u64> {
    for (i, v) in lanes.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Layout helpers. ---------------------------------------------------------------------------

/// `int SLoginStore_MapHashError(int hash_error)` (0x3fb840): map a checksum error into the
/// store's range (`+300`), zero stays zero. The zero test is on the whole 64-bit register.
pub fn slogin_store_map_hash_error(error: u64) -> u32 {
    if error == 0 {
        0
    } else {
        (error as u32).wrapping_add(300)
    }
}

/// `void SLoginStore_GetAlignment(int format, int* first, int* unit)` (0x3fb858): every row of
/// the game's five-entry table at `0x497580` is `0x3fb884`, so every format (and the defaults for
/// formats outside 0..4) writes `4` and `1`.
pub fn slogin_store_get_alignment(c: &mut Cpu, _format: u64, first: u64, unit: u64) {
    // The table rows are the fixed `0x3fb884` arm; the compare is 64-bit (and every row yields
    // the same pair, as does the default path).
    c.sw(first as u32, ALIGNMENT_FIRST as u64);
    c.sw(unit as u32, ALIGNMENT_UNIT as u64);
}

/// `uint SLoginStore_CalcAllocSize(uint payload_bytes, int format)` (0x3fb898): the 12-byte block
/// header plus the payload, rounded up to `SLoginStore_GetAlignment`'s granularity (always 1);
/// when `payload + 12` wraps to zero the granularity word is returned instead.
pub fn slogin_store_calc_alloc_size(c: &mut Cpu, payload: u64, format: u64) -> R<u32> {
    with_stack(c, 0x30, |c, base| {
        // The old frame holds the alignment/unit words at sp+0 / sp+4 and lends them to
        // GetAlignment. We keep the writes for the callee's arguments but do not read the
        // legacy callee's writes back: the contract is fixed (4, 1).
        c.sw(base, ALIGNMENT_FIRST as u64);
        c.sw(base.wrapping_add(4), ALIGNMENT_UNIT as u64);
        let unit = ALIGNMENT_UNIT;
        let _ = call_lanes(
            c,
            SLOGIN_STORE_GET_ALIGNMENT,
            [format, sx(base), sx(base) | 4, 0],
        )?;
        let raw = (payload as u32).wrapping_add(BLOCK_HEADER_BYTES);
        let raw64 = sx(raw);
        if raw64 < sx(unit) {
            return Ok(unit);
        }
        let rem = if unit == 0 { raw } else { raw % unit };
        let extra = if unit == 0 {
            unit.wrapping_sub(rem)
        } else {
            unit.wrapping_sub(rem) % unit
        };
        Ok((payload as u32)
            .wrapping_add(BLOCK_HEADER_BYTES)
            .wrapping_add(extra))
    })
}

/// `BlockHeader* SLoginStore_GetBlockHeader(void* payload, bool validate)` (0x3fb910): return the
/// 12-byte header before a record payload, rejecting it when `validate & 0xff` is set and its
/// bytes differ from the sentinel template at `0x497550`.
pub fn slogin_store_get_block_header(c: &mut Cpu, payload: u32, validate: u64) -> R<u32> {
    let header = payload.wrapping_sub(BLOCK_HEADER_BYTES);
    if (validate & 0xff) != 0 {
        let cmp = call_lanes(
            c,
            MEMCMP,
            [
                sx(header),
                sx(BLOCK_HEADER_TEMPLATE),
                BLOCK_HEADER_BYTES as u64,
                0,
            ],
        )?;
        if cmp != 0 {
            return Ok(0);
        }
    }
    Ok(header)
}

/// `void SLoginStore_SetRecordHeader(RecordHeader* header, uint kind, uint size, const uint* crc)`
/// (0x3fb958): write the kind, size and CRC words into the 12-byte record header with the
/// guest's unaligned little-endian copies.
pub fn slogin_store_set_record_header(c: &mut Cpu, header: u32, kind: u32, size: u32, crc: u32) {
    wr32_le(c, header, kind);
    wr32_le(c, header.wrapping_add(4), size);
    let crc_word = rd32_le(c, crc);
    wr32_le(c, header.wrapping_add(8), crc_word);
}

/// `void SLoginStore_WriteSentinel(void* block)` (0x3fb9a0): copy the 12-byte sentinel template
/// at `0x497550` to the start of a block.
pub fn slogin_store_write_sentinel(c: &mut Cpu, block: u32) {
    let mut pattern = [0u8; BLOCK_HEADER_BYTES as usize];
    for (i, b) in pattern.iter_mut().enumerate() {
        *b = c.lbu(BLOCK_HEADER_TEMPLATE.wrapping_add(i as u32)) as u8;
    }
    for (i, b) in pattern.into_iter().enumerate() {
        c.sb(block.wrapping_add(i as u32), b as u64);
    }
}

/// `void SLoginStore_GetRecordHeader(const RecordHeader* header, uint* kind, uint* size, uint* crc)`
/// (0x3fb9d0): copy each requested header word to its optional output pointer.
pub fn slogin_store_get_record_header(c: &mut Cpu, header: u32, kind: u64, size: u64, crc: u64) {
    for (n, out) in (0..).zip([kind, size, crc]) {
        if out != 0 {
            let word = record_header_word(c, header, n);
            wr32_le(c, out as u32, word);
        }
    }
}

/// Word `n` of the record header: its kind, its size, its checksum.
fn record_header_word(c: &mut Cpu, header: u32, n: u32) -> u32 {
    rd32_le(c, header.wrapping_add(4 * n))
}

// --- Directory helpers. -----------------------------------------------------------------------

/// `Record* SLoginStore_FindRecord(uint kind, uint occurrence)` (0x3fba20): the `occurrence`-th
/// directory entry of `kind`, or 0.
pub fn slogin_store_find_record(c: &mut Cpu, kind: u64, occurrence: u64) -> u32 {
    let state = c.lw(gp(c, STATE_GP)) as u32;
    let count = c.lw(state.wrapping_add(RECORD_COUNT)) as u32;
    let records = c.lw(state.wrapping_add(RECORDS)) as u32;
    let end = records.wrapping_add(count << 4);
    let mut occ = 0u32;
    if sx(records) < sx(end) {
        let mut entry = records;
        let mut current = c.lw(entry);
        loop {
            if kind != current {
                entry = entry.wrapping_add(RECORD_STRIDE);
            } else {
                let other = occurrence != sx(occ);
                occ = occ.wrapping_add(1);
                if other {
                    entry = entry.wrapping_add(RECORD_STRIDE);
                } else {
                    return entry;
                }
            }
            if !(sx(entry) < sx(end)) {
                break;
            }
            current = c.lw(entry);
            if event_due(c) {
                deliver_event_here(c, FIND_RECORD_HEAD);
            }
        }
    }
    0
}

/// `void SLoginStore_SetRecordCrc(uint kind, uint occurrence, const uint* crc)` (0x3fba78):
/// store `*crc` as the CRC word of the requested occurrence of `kind`; the whole directory is
/// scanned either way.
pub fn slogin_store_set_record_crc(c: &mut Cpu, kind: u64, occurrence: u64, crc: u32) {
    let state = c.lw(gp(c, STATE_GP)) as u32;
    let count = c.lw(state.wrapping_add(RECORD_COUNT)) as u32;
    let records = c.lw(state.wrapping_add(RECORDS)) as u32;
    let end = records.wrapping_add(count << 4);
    let mut occ = 0u32;
    if sx(records) < sx(end) {
        let mut entry = records;
        let mut current = c.lw(entry);
        loop {
            if kind != current {
                entry = entry.wrapping_add(RECORD_STRIDE);
            } else {
                let other = occurrence != sx(occ);
                occ = occ.wrapping_add(1);
                if !other {
                    current = c.lw(crc);
                    c.sw(entry.wrapping_add(ENTRY_CRC), current);
                }
                entry = entry.wrapping_add(RECORD_STRIDE);
            }
            if !(sx(entry) < sx(end)) {
                break;
            }
            current = c.lw(entry);
            if event_due(c) {
                deliver_event_here(c, SET_RECORD_CRC_HEAD);
            }
        }
    }
}

/// `uint SLoginStore_AddRecord(uint kind, uint size, const uint* crc)` (0x3fbad0): append a
/// directory entry and advance the store's data end; a full directory returns the current data
/// end instead.
pub fn slogin_store_add_record(c: &mut Cpu, kind: u32, size: u32, crc: u32) -> u32 {
    let state = c.lw(gp(c, STATE_GP)) as u32;
    let count = c.lw(state.wrapping_add(RECORD_COUNT)) as u32;
    let capacity = c.lw(state.wrapping_add(RECORD_CAPACITY)) as u32;
    if count == capacity {
        return c.lw(state.wrapping_add(DATA_END)) as u32;
    }
    let records = c.lw(state.wrapping_add(RECORDS)) as u32;
    let entry = records.wrapping_add(count << 4);
    if count == 0 {
        c.sw(records.wrapping_add(RECORD_OFFSET), 0);
    }
    c.sw(entry, kind as u64);
    let mut len = size.wrapping_add(BLOCK_HEADER_BYTES);
    c.sw(entry.wrapping_add(ENTRY_SIZE), size as u64);
    if len == 0 {
        len = 1;
    }
    let crc_word = c.lw(crc) as u32;
    c.sw(entry.wrapping_add(ENTRY_CRC), crc_word as u64);
    let state_now = c.lw(gp(c, STATE_GP)) as u32;
    let new_count = c.lw(state_now.wrapping_add(RECORD_COUNT)).wrapping_add(1) as u32;
    let cap_now = c.lw(state_now.wrapping_add(RECORD_CAPACITY));
    c.sw(state_now.wrapping_add(RECORD_COUNT), sx(new_count));
    let offset = c.lw(entry.wrapping_add(RECORD_OFFSET)) as u32;
    let end = offset.wrapping_add(len);
    let now_full = sx(new_count) == cap_now;
    c.sw(state_now.wrapping_add(DATA_END), sx(end));
    if !now_full {
        c.sw(entry.wrapping_add(RECORD_STRIDE + RECORD_OFFSET), sx(end));
    }
    c.lw(entry.wrapping_add(RECORD_OFFSET)) as u32
}

// --- Checksum and cipher wrappers. -------------------------------------------------------------

/// `int SLoginStore_Hash(const void* data, uint size, void* out)` (0x3fbb50): begin/update/final
/// on the checksum interface; failing steps are mapped into the store's range.
pub fn slogin_store_hash(c: &mut Cpu, data: u64, size: u64, out: u64) -> R<u64> {
    let iface = match hash_data(c, [data, size, out, 0])? {
        Ok(iface) => iface,
        Err(error) => return Ok(error),
    };
    let finish = c.lw(iface.wrapping_add(HASH_FINAL));
    match call_through(c, finish, [out, size, out, 0])? {
        0 => Ok(0),
        error => map_hash_error(c, error),
    }
}

/// Run the checksum interface over the data of `lanes`: the interface, or the store's error.
fn hash_data(c: &mut Cpu, lanes: [u64; 4]) -> R<Result<u32, u64>> {
    let state = c.lw(gp(c, STATE_GP)) as u32;
    let iface = c.lw(state.wrapping_add(HASH_IFACE)) as u32;
    for method in [HASH_RESET, HASH_UPDATE] {
        let method = c.lw(iface.wrapping_add(method));
        let error = call_through(c, method, lanes)?;
        if error != 0 {
            return Ok(Err(map_hash_error(c, error)?));
        }
    }
    Ok(Ok(iface))
}

fn map_hash_error(c: &mut Cpu, error: u64) -> R<u64> {
    call_lanes(c, SLOGIN_STORE_MAP_HASH_ERROR, [error, 0, 0, 0])
}

/// The digest that [`slogin_store_hash`] finds for `size` bytes at `data`, or the store's error.
/// `slot` is a free word on the caller's stack for a checksum other than the game's.
pub(crate) fn store_digest(c: &mut Cpu, data: u64, size: u64, slot: u32) -> R<Result<Digest, u64>> {
    const FRAME: u32 = 0x50;
    request_frame(c, FRAME, |c, _| {
        let iface = match hash_data(c, [data, size, 0, 0])? {
            Ok(iface) => iface,
            Err(error) => return Ok(Err(error)),
        };
        let finish = c.lw(iface.wrapping_add(HASH_FINAL));
        Ok(match finish_checksum(c, finish, slot)? {
            Ok(at) => Ok(Digest { at }),
            Err(error) => Err(map_hash_error(c, error)?),
        })
    })
}

/// A finished checksum: the descriptor `{ size, address }` at `at`.
pub(crate) struct Digest {
    at: u32,
}

impl Digest {
    fn size(&self, c: &mut Cpu) -> u64 {
        c.lw(self.at)
    }

    /// Where the checksum is.
    fn address(&self, c: &mut Cpu) -> u64 {
        c.lw(self.at.wrapping_add(4))
    }

    /// The first four bytes of the checksum.
    pub(crate) fn word(&self, c: &mut Cpu) -> u32 {
        let at = self.address(c);
        rd32_le(c, at as u32)
    }
}

/// `void SLoginStore_HashDirectory(uint* out)` (0x3fbbe0): store the checksum of the directory
/// entries at `out`, at any alignment. Leaves `v0` as the original does.
pub fn slogin_store_hash_directory(c: &mut Cpu, out: u32) -> R<u64> {
    let (checksum, v0) = directory_checksum(c)?;
    wr32_le(c, out, checksum);
    Ok(v0)
}

/// The checksum of the directory entries, 0 without any, and what the original leaves in `v0`.
pub(crate) fn directory_checksum(c: &mut Cpu) -> R<(u32, u64)> {
    const FRAME: u32 = 0x30;
    request_frame(c, FRAME, |c, sp| {
        let state = c.lw(gp(c, STATE_GP)) as u32;
        let count = c.lw(state.wrapping_add(RECORD_COUNT));
        let size = sx((count as u32) << RECORD_STRIDE.ilog2());
        if size == 0 {
            return Ok((0, count));
        }
        let records = c.lw(state.wrapping_add(RECORDS));
        Ok(match store_digest(c, records, size, sp)? {
            Ok(digest) => (digest.word(c), digest.address(c)),
            // The original goes on with a pointer that nobody wrote.
            Err(_) => (0, 0),
        })
    })
}

fn cipher_pass(c: &mut Cpu, data: u64, size: u64, transform_slot: u32) -> R<u64> {
    let state = c.lw(gp(c, STATE_GP)) as u32;
    let iface = c.lw(state.wrapping_add(CIPHER_IFACE)) as u32;
    if iface != 0 {
        let set_key = c.lw(iface.wrapping_add(CIPHER_SET_KEY)) as u32;
        let key_len = c.lw(state.wrapping_add(CIPHER_KEY_LEN));
        let key = c.lw(state.wrapping_add(CIPHER_KEY));
        let r0 = call_lanes(c, set_key, [key, key_len, 0, 0])?;
        if r0 != 0 {
            return call_lanes(c, SLOGIN_STORE_MAP_CIPHER_ERROR, [r0, 0, 0, 0]);
        }
        let state_now = c.lw(gp(c, STATE_GP)) as u32;
        let iface_now = c.lw(state_now.wrapping_add(CIPHER_IFACE)) as u32;
        let transform = c.lw(iface_now.wrapping_add(transform_slot)) as u32;
        let r1 = call_lanes(c, transform, [data, size, 0, 0])?;
        if r1 != 0 {
            return call_lanes(c, SLOGIN_STORE_MAP_CIPHER_ERROR, [r1, 0, 0, 0]);
        }
        let state_now = c.lw(gp(c, STATE_GP)) as u32;
        let iface_now = c.lw(state_now.wrapping_add(CIPHER_IFACE)) as u32;
        let reset = c.lw(iface_now.wrapping_add(CIPHER_RESET)) as u32;
        let r2 = call_lanes(c, reset, [data, size, 0, 0])?;
        if r2 != 0 {
            return call_lanes(c, SLOGIN_STORE_MAP_CIPHER_ERROR, [r2, 0, 0, 0]);
        }
    }
    Ok(0)
}

/// `int SLoginStore_Encrypt(void* data, uint size)` (0x3fbc40): encrypt `data` in place with the
/// store cipher (set key, encrypt, reset); no cipher means success.
pub fn slogin_store_encrypt(c: &mut Cpu, data: u64, size: u64) -> R<u64> {
    cipher_pass(c, data, size, CIPHER_ENCRYPT)
}

/// `int SLoginStore_Decrypt(void* data, uint size)` (0x3fbcd8): decrypt `data` in place with the
/// store cipher (set key, decrypt, reset); no cipher means success.
pub fn slogin_store_decrypt(c: &mut Cpu, data: u64, size: u64) -> R<u64> {
    cipher_pass(c, data, size, CIPHER_DECRYPT)
}

// --- Card operations. -------------------------------------------------------------------------

/// `int SLoginStore_BeginOpen(const char* name, int device, uint arg2, uint arg3)` (0x3fbd70):
/// start opening the store file, record `a3` as the operation and empty the directory.
pub fn slogin_store_begin_open(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let operation = a3;
    let r = call_lanes(c, SLOGIN_MC_START_OPEN, [a0, a1, a2, a3])?;
    let state = c.lw(gp(c, STATE_GP)) as u32;
    c.sw(state.wrapping_add(OPERATION), operation);
    c.sw(state.wrapping_add(STEP), 4);
    c.sw(state.wrapping_add(DATA_END), 0);
    c.sw(state.wrapping_add(RECORD_COUNT), 0);
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r, 0, 0, 0])
}

/// `int SLoginStore_SeekToStart(void)` (0x3fbdb8): pending operation 9, seek to offset 0.
pub fn slogin_store_seek_to_start(c: &mut Cpu) -> R<u64> {
    let state = c.lw(gp(c, STATE_GP));
    c.sw((state as u32).wrapping_add(STEP), 9);
    let r = call_lanes(c, SLOGIN_MC_START_SEEK, [state, 0, 0, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r, 0, 0, 0])
}

/// `int SLoginStore_ReadDirHeader(void)` (0x3fbdf0): pending operation 7, read one header-sized
/// chunk into the directory buffer.
pub fn slogin_store_read_dir_header(c: &mut Cpu) -> R<u64> {
    let state_before = c.lw(gp(c, STATE_GP));
    c.sw((state_before as u32).wrapping_add(STEP), 7);
    let alloc = call_lanes(c, SLOGIN_STORE_CALC_ALLOC_SIZE, [0, 1, 0, 0])?;
    let dir_buffer = c.lw((state_before as u32).wrapping_add(DIR_BUFFER));
    let state_after = c.lw(gp(c, STATE_GP));
    let r = call_lanes(c, SLOGIN_MC_START_READ, [state_after, dir_buffer, alloc, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r, 0, 0, 0])
}

/// `int SLoginStore_LoadDirEntry(void)` (0x3fbe40): pending operation 11, decrypt the record
/// header in the directory buffer, add it to the directory and seek to the next one.
pub fn slogin_store_load_dir_entry(c: &mut Cpu) -> R<u64> {
    let state0 = c.lw(gp(c, STATE_GP));
    with_stack(c, 0x20, |c, base| {
        c.sw(base, 0);
        c.sw(base.wrapping_add(4), 0);
        let dir_buffer = c.lw((state0 as u32).wrapping_add(DIR_BUFFER));
        c.sw((state0 as u32).wrapping_add(STEP), 11);
        let r0 = call_lanes(c, SLOGIN_STORE_DECRYPT, [dir_buffer, 12, 0, 0])?;
        if r0 != 0 {
            return Ok(r0);
        }
        let state_a = c.lw(gp(c, STATE_GP)) as u32;
        let dir_buffer_a = c.lw(state_a.wrapping_add(DIR_BUFFER));
        let crc_slot = sx(state_a.wrapping_add(RECORD_CRC));
        let _ = call_lanes(
            c,
            SLOGIN_STORE_GET_RECORD_HEADER,
            [dir_buffer_a, sx(base), sx(base) | 4, crc_slot],
        )?;
        // The legacy GetRecordHeader wrote kind and size to the two stack words; compute the
        // same split natively from the header bytes (no stack out-record read-back).
        let header = dir_buffer_a as u32;
        let kind = sx(rd32_le(c, header));
        let size = sx(rd32_le(c, header.wrapping_add(4)));
        let state_b = c.lw(gp(c, STATE_GP));
        let crc_dest = sx((state_b as u32).wrapping_add(RECORD_CRC));
        let offset = call_lanes(c, SLOGIN_STORE_ADD_RECORD, [kind, size, crc_dest, 0])?;
        let state_c = c.lw(gp(c, STATE_GP));
        let data_end = c.lw((state_c as u32).wrapping_add(DATA_END));
        if data_end == offset {
            return Ok(5);
        }
        let r1 = call_lanes(c, SLOGIN_MC_START_SEEK, [state_c, data_end, 0, 0])?;
        call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r1, 0, 0, 0])
    })
}

/// `int SLoginStore_WriteRecord(void)` (0x3fbed0): step 6; fill and encrypt the block header
/// and payload, then write the block.
pub fn slogin_store_write_record(c: &mut Cpu) -> R<u64> {
    let state0 = c.lw(gp(c, STATE_GP));
    c.sw((state0 as u32).wrapping_add(STEP), 6);
    let record_buffer0 = c.lw((state0 as u32).wrapping_add(RECORD_BUFFER));
    let header = call_lanes(c, SLOGIN_STORE_GET_BLOCK_HEADER, [record_buffer0, 1, 0, 0])?;
    if header == 0 {
        return Ok(4);
    }
    let state1 = c.lw(gp(c, STATE_GP));
    let kind = c.lw((state1 as u32).wrapping_add(RECORD_KIND));
    let size = c.lw((state1 as u32).wrapping_add(RECORD_SIZE));
    let crc_slot = sx((state1 as u32).wrapping_add(RECORD_CRC));
    let _ = call_lanes(
        c,
        SLOGIN_STORE_SET_RECORD_HEADER,
        [header, kind, size, crc_slot],
    )?;
    let e0 = call_lanes(c, SLOGIN_STORE_ENCRYPT, [header, 12, 0, 0])?;
    if e0 != 0 {
        return Ok(e0);
    }
    let state2 = c.lw(gp(c, STATE_GP));
    let size2 = c.lw((state2 as u32).wrapping_add(RECORD_SIZE));
    let record_buffer2 = c.lw((state2 as u32).wrapping_add(RECORD_BUFFER));
    let e1 = call_lanes(c, SLOGIN_STORE_ENCRYPT, [record_buffer2, size2, 0, 0])?;
    if e1 != 0 {
        return Ok(e1);
    }
    let state3 = c.lw(gp(c, STATE_GP));
    let size3 = c.lw((state3 as u32).wrapping_add(RECORD_SIZE));
    let block = call_lanes(c, SLOGIN_STORE_CALC_ALLOC_SIZE, [size3, 2, 0, 0])?;
    let state4 = c.lw(gp(c, STATE_GP));
    let r = call_lanes(c, SLOGIN_MC_START_WRITE, [state4, header, block, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r, 0, 0, 0])
}

/// `int SLoginStore_ReadRecord(void)` (0x3fbf80): step 10; read the record header and its
/// payload block into the record buffer.
pub fn slogin_store_read_record(c: &mut Cpu) -> R<u64> {
    let state0 = c.lw(gp(c, STATE_GP));
    c.sw((state0 as u32).wrapping_add(STEP), 10);
    let record_buffer = c.lw((state0 as u32).wrapping_add(RECORD_BUFFER));
    let header = call_lanes(c, SLOGIN_STORE_GET_BLOCK_HEADER, [record_buffer, 0, 0, 0])?;
    let state1 = c.lw(gp(c, STATE_GP));
    let size = c.lw((state1 as u32).wrapping_add(RECORD_SIZE));
    let block = call_lanes(c, SLOGIN_STORE_CALC_ALLOC_SIZE, [size, 1, 0, 0])?;
    let state2 = c.lw(gp(c, STATE_GP));
    let r = call_lanes(c, SLOGIN_MC_START_READ, [state2, header, block, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r, 0, 0, 0])
}

/// `int SLoginStore_VerifyRecord(void)` (0x3fbfe0): decrypt the record that was read and compare
/// its kind, size and checksum with the directory's.
pub fn slogin_store_verify_record(c: &mut Cpu) -> R<u64> {
    const FRAME: u32 = 0x40;
    const STEP_VERIFY: u64 = 0xa;
    const WRONG_CHECKSUM: u64 = 0xa;
    const WRONG_KIND: u64 = 0xb;
    const WRONG_SIZE: u64 = 0x6e;
    const DIGEST_SIZE: u64 = 4;
    const DIGEST_SLOT: u32 = 8;
    request_frame(c, FRAME, |c, sp| {
        let state = c.lw(gp(c, STATE_GP)) as u32;
        let record = c.lw(state.wrapping_add(RECORD_BUFFER));
        c.sw(state.wrapping_add(STEP), STEP_VERIFY);
        let header = call_wide(c, SLOGIN_STORE_GET_BLOCK_HEADER, [record, 0])?;
        let error = call_wide(c, SLOGIN_STORE_DECRYPT, [header, BLOCK_HEADER_BYTES as u64])?;
        if error != 0 {
            return Ok(error);
        }
        let [kind, size, crc] = [0, 1, 2].map(|n| record_header_word(c, header as u32, n));
        let state = c.lw(gp(c, STATE_GP)) as u32;
        wr32_le(c, state.wrapping_add(RECORD_CRC), crc);
        if c.lw(state.wrapping_add(RECORD_KIND)) as u32 != kind {
            return Ok(WRONG_KIND);
        }
        if c.lw(state.wrapping_add(RECORD_SIZE)) as u32 != size {
            return Ok(WRONG_SIZE);
        }
        let record = c.lw(state.wrapping_add(RECORD_BUFFER));
        let error = call_wide(c, SLOGIN_STORE_DECRYPT, [record, sx(size)])?;
        if error != 0 {
            return Ok(error);
        }
        let state = c.lw(gp(c, STATE_GP)) as u32;
        let size = c.lw(state.wrapping_add(RECORD_SIZE));
        let record = c.lw(state.wrapping_add(RECORD_BUFFER));
        let digest = match store_digest(c, record, size, sp + DIGEST_SLOT)? {
            Ok(digest) => digest,
            Err(error) => return Ok(error),
        };
        if digest.size(c) != DIGEST_SIZE {
            return Ok(WRONG_KIND);
        }
        let state = c.lw(gp(c, STATE_GP)) as u32;
        let found = digest.address(c);
        let expected = sx(state.wrapping_add(RECORD_CRC));
        let differs = call_wide(c, MEMCMP, [found, expected, DIGEST_SIZE])?;
        Ok(if differs == 0 { 0 } else { WRONG_CHECKSUM })
    })
}

// --- Lifecycle. -------------------------------------------------------------------------------

/// `bool SLoginStore_IsInitialized(void)` (0x3fc0d8): whether the store state pointer exists.
pub fn slogin_store_is_initialized(c: &mut Cpu) -> u32 {
    (c.lw(gp(c, STATE_GP)) != 0) as u32
}

/// `int SLoginStore_Init(const StoreConfig* config)` (0x3fc0e8): start the card layer, allocate
/// the store state, set up the checksum interface and optional cipher (with its key copy),
/// allocate the record table and the directory block.
pub fn slogin_store_init(c: &mut Cpu, config: u32) -> R<u64> {
    let initialized = call_lanes(c, SLOGIN_STORE_IS_INITIALIZED, [0, 0, 0, 0])?;
    if initialized != 0 {
        return Ok(1);
    }
    let devices = c.lw(config.wrapping_add(CONFIG_DEVICES));
    let mc_funcs = c.lw(config.wrapping_add(CONFIG_MC_FUNCS));
    let heap = c.lw(config.wrapping_add(CONFIG_HEAP));
    let mc = call_lanes(c, SLOGIN_MC_INIT, [devices, mc_funcs, heap, 0])?;
    if mc != 0 {
        return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [mc, 0, 0, 0]);
    }
    let heap0 = c.lw(config.wrapping_add(CONFIG_HEAP));
    let state64 = call_lanes(c, TIB_EXT_MEM_ALLOC, [heap0, STATE_BYTES as u64, 4, 0])?;
    let state_slot = gp(c, STATE_GP);
    c.sw(state_slot, state64);
    if state64 == 0 {
        return Ok(6);
    }
    let state = state64 as u32;
    let iface_slot = sx(state.wrapping_add(HASH_IFACE));
    let _ = call_lanes(c, SLOGIN_MC_GET_CHECKSUM_IFACE, [iface_slot, 0, 0, 0])?;
    let state1 = c.lw(gp(c, STATE_GP)) as u32;
    let hash_iface = c.lw(state1.wrapping_add(HASH_IFACE)) as u32;
    let hash_start = c.lw(hash_iface.wrapping_add(HASH_START)) as u32;
    let heap1 = c.lw(config.wrapping_add(CONFIG_HEAP));
    let r = call_lanes(c, hash_start, [heap1, 0, 0, 0])?;
    if r != 0 {
        return call_lanes(c, SLOGIN_STORE_MAP_HASH_ERROR, [r, 0, 0, 0]);
    }
    let state2 = c.lw(gp(c, STATE_GP));
    let cipher_iface = c.lw(config.wrapping_add(CONFIG_CIPHER));
    c.sw((state2 as u32).wrapping_add(CIPHER_IFACE), cipher_iface);
    if cipher_iface != 0 {
        let cipher_start = c.lw(cipher_iface as u32) as u32;
        let heap2 = c.lw(config.wrapping_add(CONFIG_HEAP));
        let r = call_lanes(c, cipher_start, [heap2, 0, 0, 0])?;
        if r != 0 {
            return call_lanes(c, SLOGIN_STORE_MAP_CIPHER_ERROR, [r, 0, 0, 0]);
        }
        let key_len = c.lw(config.wrapping_add(CONFIG_KEY_LEN));
        let state3 = c.lw(gp(c, STATE_GP));
        c.sw((state3 as u32).wrapping_add(CIPHER_KEY_LEN), key_len);
        let heap3 = c.lw(config.wrapping_add(CONFIG_HEAP));
        let key64 = call_lanes(c, TIB_EXT_MEM_ALLOC, [heap3, key_len, 4, 0])?;
        let state4 = c.lw(gp(c, STATE_GP)) as u32;
        c.sw(state4.wrapping_add(CIPHER_KEY), key64);
        if key64 == 0 {
            return Ok(6);
        }
        let key_len2 = c.lw(state4.wrapping_add(CIPHER_KEY_LEN));
        let cfg_key = c.lw(config.wrapping_add(CONFIG_KEY));
        let _ = call_lanes(c, MEMCPY, [key64, cfg_key, key_len2, 0])?;
    }
    let state5 = c.lw(gp(c, STATE_GP));
    let max_records_cfg = c.lw(config.wrapping_add(CONFIG_MAX_RECORDS));
    let s5 = state5 as u32;
    c.sw(s5.wrapping_add(DATA_END), 0);
    c.sw(s5.wrapping_add(RECORD_CAPACITY), max_records_cfg);
    c.sw(s5.wrapping_add(RECORD_COUNT), 0);
    let max_records = c.lw(config.wrapping_add(CONFIG_MAX_RECORDS));
    let heap5 = c.lw(config.wrapping_add(CONFIG_HEAP));
    let table_bytes = sx((max_records as u32) << 4);
    let table64 = call_lanes(c, TIB_EXT_MEM_ALLOC, [heap5, table_bytes, 4, 0])?;
    let state6 = c.lw(gp(c, STATE_GP)) as u32;
    c.sw(state6.wrapping_add(RECORDS), table64);
    if table64 == 0 {
        return Ok(6);
    }
    let heap6 = c.lw(state6.wrapping_add(HEAP));
    let dir_slot = sx(state6.wrapping_add(DIR_BUFFER));
    let ab = call_lanes(c, SLOGIN_STORE_ALLOC_BLOCK, [dir_slot, heap6, 0, 1])?;
    if ab != 0 {
        return Ok(ab);
    }
    let state7 = c.lw(gp(c, STATE_GP)) as u32;
    let dir_buf = c.lw(state7.wrapping_add(DIR_BUFFER));
    let dir_head = sx((dir_buf as u32).wrapping_sub(BLOCK_HEADER_BYTES));
    c.sw(state7.wrapping_add(DIR_BUFFER), dir_head);
    let heap7 = c.lw(config.wrapping_add(CONFIG_HEAP));
    c.sb(state7.wrapping_add(CREATED), 0);
    c.sw(state7.wrapping_add(HEAP), heap7);
    Ok(0)
}

/// `int SLoginStore_Shutdown(void)` (0x3fc260): restore the sentinel over the directory block
/// and free it, free the record table, shut down the cipher (freeing its key) and the checksum
/// interface, shut down the card layer and free the state.
pub fn slogin_store_shutdown(c: &mut Cpu) -> R<u64> {
    let initialized = call_lanes(c, SLOGIN_STORE_IS_INITIALIZED, [0, 0, 0, 0])?;
    let state0 = c.lw(gp(c, STATE_GP));
    if initialized == 0 {
        return Ok(2);
    }
    let dir_buffer = c.lw((state0 as u32).wrapping_add(DIR_BUFFER));
    let _ = call_lanes(c, SLOGIN_STORE_WRITE_SENTINEL, [dir_buffer, 0, 0, 0])?;
    let state1 = c.lw(gp(c, STATE_GP)) as u32;
    let dir_buffer1 = c.lw(state1.wrapping_add(DIR_BUFFER));
    let heap1 = c.lw(state1.wrapping_add(HEAP));
    let block = sx((dir_buffer1 as u32).wrapping_add(BLOCK_HEADER_BYTES));
    c.sw(state1.wrapping_add(DIR_BUFFER), block);
    let r = call_lanes(c, SLOGIN_STORE_FREE_BLOCK, [block, heap1, 0, 1])?;
    if r != 0 {
        return Ok(r);
    }
    let state2 = c.lw(gp(c, STATE_GP)) as u32;
    let cap = c.lw(state2.wrapping_add(RECORD_CAPACITY));
    let records = c.lw(state2.wrapping_add(RECORDS));
    let heap2 = c.lw(state2.wrapping_add(HEAP));
    let cap_bytes = sx((cap as u32) << 4);
    let _ = call_lanes(c, TIB_EXT_MEM_FREE, [heap2, records, cap_bytes, 4])?;
    let state3 = c.lw(gp(c, STATE_GP)) as u32;
    let cipher = c.lw(state3.wrapping_add(CIPHER_IFACE));
    c.sw(state3.wrapping_add(RECORDS), 0);
    if cipher != 0 {
        let stop = c.lw((cipher as u32).wrapping_add(IFACE_STOP)) as u32;
        let r = call_lanes(c, stop, [0, 0, 0, 0])?;
        if r != 0 {
            return call_lanes(c, SLOGIN_STORE_MAP_CIPHER_ERROR, [r, 0, 0, 0]);
        }
        let state4 = c.lw(gp(c, STATE_GP)) as u32;
        let key_len = c.lw(state4.wrapping_add(CIPHER_KEY_LEN));
        let heap4 = c.lw(state4.wrapping_add(HEAP));
        let key = c.lw(state4.wrapping_add(CIPHER_KEY));
        let _ = call_lanes(c, TIB_EXT_MEM_FREE, [heap4, key, key_len, 4])?;
        let state5 = c.lw(gp(c, STATE_GP)) as u32;
        c.sw(state5.wrapping_add(CIPHER_KEY), 0);
    }
    let state6 = c.lw(gp(c, STATE_GP)) as u32;
    let hash = c.lw(state6.wrapping_add(HASH_IFACE));
    c.sw(state6.wrapping_add(CIPHER_IFACE), 0);
    let hash_stop = c.lw((hash as u32).wrapping_add(IFACE_STOP)) as u32;
    let r = call_lanes(c, hash_stop, [0, 0, 0, 0])?;
    if r != 0 {
        return call_lanes(c, SLOGIN_STORE_MAP_HASH_ERROR, [r, 0, 0, 0]);
    }
    let state7 = c.lw(gp(c, STATE_GP));
    c.sw((state7 as u32).wrapping_add(HASH_IFACE), 0);
    let r = call_lanes(c, SLOGIN_MC_SHUTDOWN, [0, 0, 0, 0])?;
    if r != 0 {
        return call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r, 0, 0, 0]);
    }
    let state_ptr = c.lw(gp(c, STATE_GP));
    let heap7 = c.lw((state_ptr as u32).wrapping_add(HEAP));
    let _ = call_lanes(
        c,
        TIB_EXT_MEM_FREE,
        [heap7, state_ptr, STATE_BYTES as u64, 4],
    )?;
    let state_slot = gp(c, STATE_GP);
    c.sw(state_slot, 0);
    Ok(0)
}

/// `int SLoginStore_Create(a0, a1, a2)` (0x3fc390): mark operation/step 1 and start creating the
/// save file on the card.
pub fn slogin_store_create(c: &mut Cpu, a0: u64, a1: u64, a2: u64) -> R<u64> {
    let state = c.lw(gp(c, STATE_GP)) as u32;
    c.sw(state.wrapping_add(OPERATION), 1);
    c.sw(state.wrapping_add(STEP), 1);
    let r = call_lanes(c, SLOGIN_MC_START_CREATE, [a0, a1, a2, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r, 0, 0, 0])
}

/// `int SLoginStore_Delete(a0, a1, a2)` (0x3fc3c0): mark operation/step 2 and start deleting the
/// save file on the card.
pub fn slogin_store_delete(c: &mut Cpu, a0: u64, a1: u64, a2: u64) -> R<u64> {
    let state = c.lw(gp(c, STATE_GP)) as u32;
    c.sw(state.wrapping_add(OPERATION), 2);
    c.sw(state.wrapping_add(STEP), 2);
    let r = call_lanes(c, SLOGIN_MC_START_DELETE, [a0, a1, a2, 0])?;
    call_lanes(c, SLOGIN_STORE_MAP_MC_ERROR, [r, 0, 0, 0])
}

/// `int SLoginStore_Open(a0, a1, a2)` (0x3fc4c8): `SLoginStore_BeginOpen` with 4 as `a3`.
pub fn slogin_store_open(c: &mut Cpu, a0: u64, a1: u64, a2: u64) -> R<u64> {
    call_lanes(c, SLOGIN_STORE_BEGIN_OPEN, [a0, a1, a2, 4])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64) {
    c.g[RA][0] = ra;
    c.pc = ra as u32;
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

fn a_slogin_store_map_hash_error(c: &mut Cpu) {
    let v = slogin_store_map_hash_error(arg64(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_store_get_alignment(c: &mut Cpu) {
    let ra = c.g[RA][0];
    slogin_store_get_alignment(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra);
}

fn a_slogin_store_calc_alloc_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_calc_alloc_size(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_slogin_store_get_block_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_get_block_header(c, arg(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_slogin_store_set_record_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    slogin_store_set_record_header(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra);
}

fn a_slogin_store_write_sentinel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    slogin_store_write_sentinel(c, arg(c, 0));
    done_void(c, ra);
}

fn a_slogin_store_get_record_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    slogin_store_get_record_header(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra);
}

fn a_slogin_store_find_record(c: &mut Cpu) {
    let v = slogin_store_find_record(c, arg64(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_store_set_record_crc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    slogin_store_set_record_crc(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_void(c, ra);
}

fn a_slogin_store_add_record(c: &mut Cpu) {
    let v = slogin_store_add_record(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_store_hash(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_hash(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_store_encrypt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_encrypt(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_slogin_store_decrypt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_decrypt(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_slogin_store_begin_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_begin_open(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_store_seek_to_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_seek_to_start(c);
    done_u64(c, ra, r);
}

fn a_slogin_store_read_dir_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_read_dir_header(c);
    done_u64(c, ra, r);
}

fn a_slogin_store_load_dir_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_load_dir_entry(c);
    done_u64(c, ra, r);
}

fn a_slogin_store_write_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_write_record(c);
    done_u64(c, ra, r);
}

fn a_slogin_store_read_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_read_record(c);
    done_u64(c, ra, r);
}

fn a_slogin_store_is_initialized(c: &mut Cpu) {
    let v = slogin_store_is_initialized(c);
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_store_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_init(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_slogin_store_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_shutdown(c);
    done_u64(c, ra, r);
}

fn a_slogin_store_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_create(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_store_delete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_delete(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_store_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_open(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_store_hash_directory(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_hash_directory(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_slogin_store_verify_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_store_verify_record(c);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003f_b840,
        a_slogin_store_map_hash_error,
        "SLoginStore_MapHashError",
    ),
    (
        0x003f_b858,
        a_slogin_store_get_alignment,
        "SLoginStore_GetAlignment",
    ),
    (
        0x003f_b898,
        a_slogin_store_calc_alloc_size,
        "SLoginStore_CalcAllocSize",
    ),
    (
        0x003f_b910,
        a_slogin_store_get_block_header,
        "SLoginStore_GetBlockHeader",
    ),
    (
        0x003f_b958,
        a_slogin_store_set_record_header,
        "SLoginStore_SetRecordHeader",
    ),
    (
        0x003f_b9a0,
        a_slogin_store_write_sentinel,
        "SLoginStore_WriteSentinel",
    ),
    (
        0x003f_b9d0,
        a_slogin_store_get_record_header,
        "SLoginStore_GetRecordHeader",
    ),
    (
        0x003f_ba20,
        a_slogin_store_find_record,
        "SLoginStore_FindRecord",
    ),
    (
        0x003f_ba78,
        a_slogin_store_set_record_crc,
        "SLoginStore_SetRecordCrc",
    ),
    (
        0x003f_bad0,
        a_slogin_store_add_record,
        "SLoginStore_AddRecord",
    ),
    (0x003f_bb50, a_slogin_store_hash, "SLoginStore_Hash"),
    (
        0x003f_bbe0,
        a_slogin_store_hash_directory,
        "SLoginStore_HashDirectory",
    ),
    (0x003f_bc40, a_slogin_store_encrypt, "SLoginStore_Encrypt"),
    (0x003f_bcd8, a_slogin_store_decrypt, "SLoginStore_Decrypt"),
    (
        0x003f_bd70,
        a_slogin_store_begin_open,
        "SLoginStore_BeginOpen",
    ),
    (
        0x003f_bdb8,
        a_slogin_store_seek_to_start,
        "SLoginStore_SeekToStart",
    ),
    (
        0x003f_bdf0,
        a_slogin_store_read_dir_header,
        "SLoginStore_ReadDirHeader",
    ),
    (
        0x003f_be40,
        a_slogin_store_load_dir_entry,
        "SLoginStore_LoadDirEntry",
    ),
    (
        0x003f_bed0,
        a_slogin_store_write_record,
        "SLoginStore_WriteRecord",
    ),
    (
        0x003f_bf80,
        a_slogin_store_read_record,
        "SLoginStore_ReadRecord",
    ),
    (
        0x003f_bfe0,
        a_slogin_store_verify_record,
        "SLoginStore_VerifyRecord",
    ),
    (
        0x003f_c0d8,
        a_slogin_store_is_initialized,
        "SLoginStore_IsInitialized",
    ),
    (0x003f_c0e8, a_slogin_store_init, "SLoginStore_Init"),
    (0x003f_c260, a_slogin_store_shutdown, "SLoginStore_Shutdown"),
    (0x003f_c390, a_slogin_store_create, "SLoginStore_Create"),
    (0x003f_c3c0, a_slogin_store_delete, "SLoginStore_Delete"),
    (0x003f_c4c8, a_slogin_store_open, "SLoginStore_Open"),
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

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `slogin_7`).
    const GATE: u32 = DATA + 0x28f0;
    const MAGIC: u32 = 0x5e21_0020;

    /// The five-row alignment table at `0x497580` (`0x3fb884` in every row of the game image).
    const ALIGNMENT_TABLE: u32 = 0x0049_7580;
    const ALIGNMENT_ALL_4_1: u32 = 0x003f_b884;

    // Script and answer cells: DATA+0x10000..0x10180.
    const SCRIPT: u32 = DATA + 0x10000;
    const RESULT: u32 = SCRIPT;
    const RET_HEADER: u32 = SCRIPT + 0x10;
    const RET_ALLOC: u32 = SCRIPT + 0x18;
    const RET_OPEN: u32 = SCRIPT + 0x20;
    const RET_SEEK: u32 = SCRIPT + 0x28;
    const RET_READ: u32 = SCRIPT + 0x30;
    const RET_WRITE: u32 = SCRIPT + 0x38;
    const RET_CREATE: u32 = SCRIPT + 0x40;
    const RET_DELETE: u32 = SCRIPT + 0x48;
    const RET_MCSHUT: u32 = SCRIPT + 0x50;
    const RET_MCINIT: u32 = SCRIPT + 0x58;
    const RET_DECRYPT: u32 = SCRIPT + 0x60;
    const RET_ADD: u32 = SCRIPT + 0x68;
    const RET_ALLOCBLOCK: u32 = SCRIPT + 0x70;
    const RET_FREEBLOCK: u32 = SCRIPT + 0x78;
    const ALLOC_IDX: u32 = SCRIPT + 0x80;
    const ENC_IDX: u32 = SCRIPT + 0x84;
    const ALLOC_ANS: u32 = SCRIPT + 0x88;
    const ENC_ANS: u32 = SCRIPT + 0xd0;
    const CHECKSUM_TABLE: u32 = SCRIPT + 0xf0;
    const DIR_BUF_PTR: u32 = SCRIPT + 0xf4;
    const MUTATE_GATE: u32 = SCRIPT + 0x100;
    const MUTATE_TO: u32 = SCRIPT + 0x104;
    const MUTATE_MAGIC: u32 = 0x4d55_5441;

    // Fixture objects: DATA+0x11000..0x30000.
    const IFACE: u32 = DATA + 0x11000;
    const HASH_TABLE: u32 = IFACE;
    const CIPHER_TABLE: u32 = IFACE + 0x100;
    const STATE: u32 = DATA + 0x20000;
    const STATE_ALT: u32 = DATA + 0x20200;
    const RECORDS_BUF: u32 = DATA + 0x21000;
    const BLOCK: u32 = DATA + 0x22000;
    const HEADER: u32 = DATA + 0x23000;
    const OUT: u32 = DATA + 0x28000;
    const CONFIG: u32 = DATA + 0x25000;
    const KEY_SRC: u32 = DATA + 0x25100;
    const KEY_DST: u32 = DATA + 0x26000;
    const TABLE: u32 = DATA + 0x27000;

    /// The interface method targets the fixture writes into its tables (not in the function table,
    /// so they land in the test `miss` hook).
    const IFACE_OK: u32 = FAKE + 0x300;
    const IFACE_FAIL: u32 = FAKE + 0x310;

    fn iface_miss(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if target == IFACE_OK {
            c.g[V0][0] = 0;
        }
    }

    fn maybe_mutate(c: &mut Cpu) {
        if c.bus.read32(MUTATE_GATE) == MUTATE_MAGIC {
            let to = c.bus.read32(MUTATE_TO);
            c.bus.write32(GAME_GP + STATE_GP, to);
        }
    }

    macro_rules! cell64_fake {
        ($name:ident, $gen:path, $cell:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                maybe_mutate(c);
                let v = c.bus.read64($cell);
                c.g[V0][0] = v;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    cell64_fake!(
        fake_get_block_header,
        ssx3_ee::s15::f_003fb910__generated,
        RET_HEADER
    );
    cell64_fake!(
        fake_calc_alloc,
        ssx3_ee::s15::f_003fb898__generated,
        RET_ALLOC
    );
    cell64_fake!(
        fake_start_open,
        ssx3_ee::s14::f_003f99b8__generated,
        RET_OPEN
    );
    cell64_fake!(
        fake_start_seek,
        ssx3_ee::s14::f_003f9c48__generated,
        RET_SEEK
    );
    cell64_fake!(
        fake_start_read,
        ssx3_ee::s14::f_003f9dc0__generated,
        RET_READ
    );
    cell64_fake!(
        fake_start_write,
        ssx3_ee::s14::f_003f9f00__generated,
        RET_WRITE
    );
    cell64_fake!(
        fake_start_create,
        ssx3_ee::s14::f_003f9818__generated,
        RET_CREATE
    );
    cell64_fake!(
        fake_start_delete,
        ssx3_ee::s14::f_003f9698__generated,
        RET_DELETE
    );
    cell64_fake!(
        fake_mc_shutdown,
        ssx3_ee::s14::f_003f9530__generated,
        RET_MCSHUT
    );
    cell64_fake!(
        fake_mc_init,
        ssx3_ee::s14::f_003f9218__generated,
        RET_MCINIT
    );
    cell64_fake!(
        fake_decrypt,
        ssx3_ee::s15::f_003fbcd8__generated,
        RET_DECRYPT
    );
    cell64_fake!(
        fake_add_record,
        ssx3_ee::s15::f_003fbad0__generated,
        RET_ADD
    );
    cell64_fake!(
        fake_free_block,
        ssx3_ee::s15::f_003fcf00__generated,
        RET_FREEBLOCK
    );

    fn fake_encrypt(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_encrypt),
                ssx3_ee::s15::f_003fbc40__generated,
            );
        }
        maybe_mutate(c);
        let idx = c.bus.read32(ENC_IDX);
        c.bus.write32(ENC_IDX, idx.wrapping_add(1));
        let v = if idx < 4 {
            c.bus.read64(ENC_ANS + 8 * idx)
        } else {
            0
        };
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s07::f_00266728__generated,
            );
        }
        let idx = c.bus.read32(ALLOC_IDX);
        c.bus.write32(ALLOC_IDX, idx.wrapping_add(1));
        let v = if idx < 8 {
            c.bus.read64(ALLOC_ANS + 8 * idx)
        } else {
            0
        };
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s07::f_00266760__generated);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = (c.g[A2][0] as u32).min(0x100);
        for i in 0..n {
            let b = c.lbu(src.wrapping_add(i));
            c.sb(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memcmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcmp),
                ssx3_ee::s15::f_00415fc8__generated,
            );
        }
        let a = c.g[A0][0] as u32;
        let b = c.g[A1][0] as u32;
        let n = (c.g[A2][0] as u32).min(0x100);
        let mut eq = true;
        for i in 0..n {
            let va = c.lbu(a.wrapping_add(i));
            let vb = c.lbu(b.wrapping_add(i));
            if va != vb {
                eq = false;
                break;
            }
        }
        c.g[V0][0] = if eq { 0 } else { 1 };
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_checksum(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_checksum),
                ssx3_ee::s14::f_003fa6c8__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let table = c.bus.read32(CHECKSUM_TABLE);
        c.sw(dst, table as u64);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_block),
                ssx3_ee::s15::f_003fce10__generated,
            );
        }
        let v = c.bus.read64(RET_ALLOCBLOCK);
        if v == 0 {
            let dst = c.g[A0][0] as u32;
            let ptr = c.bus.read32(DIR_BUF_PTR);
            c.sw(dst, ptr as u64);
        }
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: Once = Once::new();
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
            hook_fake!(s15, OVERRIDE_003FB910, fake_get_block_header);
            hook_fake!(s15, OVERRIDE_003FB898, fake_calc_alloc);
            hook_fake!(s14, OVERRIDE_003F99B8, fake_start_open);
            hook_fake!(s14, OVERRIDE_003F9C48, fake_start_seek);
            hook_fake!(s14, OVERRIDE_003F9DC0, fake_start_read);
            hook_fake!(s14, OVERRIDE_003F9F00, fake_start_write);
            hook_fake!(s14, OVERRIDE_003F9818, fake_start_create);
            hook_fake!(s14, OVERRIDE_003F9698, fake_start_delete);
            hook_fake!(s14, OVERRIDE_003F9530, fake_mc_shutdown);
            hook_fake!(s14, OVERRIDE_003F9218, fake_mc_init);
            hook_fake!(s15, OVERRIDE_003FBCD8, fake_decrypt);
            hook_fake!(s15, OVERRIDE_003FBC40, fake_encrypt);
            hook_fake!(s15, OVERRIDE_003FBAD0, fake_add_record);
            hook_fake!(s15, OVERRIDE_003FCF00, fake_free_block);
            hook_fake!(s15, OVERRIDE_003FCE10, fake_alloc_block);
            hook_fake!(s07, OVERRIDE_00266728, fake_alloc);
            hook_fake!(s07, OVERRIDE_00266760, fake_free);
            hook_fake!(s15, OVERRIDE_0041605C, fake_memcpy);
            hook_fake!(s15, OVERRIDE_00415FC8, fake_memcmp);
            hook_fake!(s14, OVERRIDE_003FA6C8, fake_get_checksum);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x180u32 / 4 {
            c.bus.write32(SCRIPT + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        c.hooks.miss = iface_miss;
        arm(c);
        r
    }

    fn run(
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
                let mut r = start(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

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

    macro_rules! void_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
            }
        };
    }

    fn prime_state(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, STATE, 0xac / 4);
        c.bus.write32(GAME_GP + STATE_GP, STATE);
    }

    fn set_dir_state(c: &mut Cpu, r: &mut Rng, count: u32, capacity: u32, kinds: &[u32]) {
        prime_state(c, r);
        c.bus.write32(STATE + RECORD_COUNT, count);
        c.bus.write32(STATE + RECORD_CAPACITY, capacity);
        c.bus.write32(STATE + RECORDS, RECORDS_BUF);
        fill(c, r, RECORDS_BUF, 0x100 / 4);
        for (i, k) in kinds.iter().enumerate() {
            c.bus.write32(RECORDS_BUF + RECORD_STRIDE * i as u32, *k);
        }
    }

    fn fill_alt(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, STATE_ALT, 0xac / 4);
    }

    // --- Leaf layout and directory helpers. ----------------------------------------------------

    result_pair!(
        old_map_hash_error,
        new_map_hash_error,
        ssx3_ee::s15::f_003fb840__generated,
        a_slogin_store_map_hash_error
    );

    // Branches: zero, nonzero low word, negative low word, nonzero high word with zero low word,
    // all-ones, random 64-bit.
    #[test]
    fn slogin_store_map_hash_error_boundary() {
        run_leaf(
            old_map_hash_error,
            new_map_hash_error,
            0x003f_b840,
            48,
            &|c, r, seed| {
                c.g[A0][0] = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => u32::MAX as u64,
                    3 => 1u64 << 32,
                    4 => u64::MAX,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
            },
        );
    }

    void_pair!(
        old_get_alignment,
        new_get_alignment,
        ssx3_ee::s15::f_003fb858__generated,
        a_slogin_store_get_alignment
    );

    // Branches: table formats 0..4 (all rows 0x3fb884) and defaults 5, 6, high-word 1<<32, -1;
    // output pointers pre-filled with two distinct patterns.
    #[test]
    fn slogin_store_get_alignment_boundary() {
        run_leaf(
            old_get_alignment,
            new_get_alignment,
            0x003f_b858,
            45,
            &|c, _r, seed| {
                for i in 0..5u32 {
                    c.bus.write32(ALIGNMENT_TABLE + 4 * i, ALIGNMENT_ALL_4_1);
                }
                c.g[A0][0] = match seed % 9 {
                    0..=6 => (seed % 9) as u64,
                    7 => 1u64 << 32,
                    _ => u64::MAX,
                };
                let off = 4 * ((seed / 9) % 4);
                let first = OUT + off;
                let unit = OUT + 0x40 + off;
                c.bus.write32(first, 0x5a5a_5a5a);
                c.bus.write32(unit, 0xa5a5_a5a5);
                c.g[A1][0] = sx(first);
                c.g[A2][0] = sx(unit);
            },
        );
    }

    result_pair!(
        old_calc_alloc_size,
        new_calc_alloc_size,
        ssx3_ee::s15::f_003fb898__generated,
        a_slogin_store_calc_alloc_size
    );

    // Branches: payload + 12 wrapping to zero (returns the unit word 1), payload + 12 equal to
    // the unit word (divide path), normal payloads, high payload bits; formats 0..4 through the
    // game's table (rows 0x3fb884), defaults 5, 6, high-word 1<<32 and -1. The real GetAlignment
    // twin runs with the table seeded, so the boundary also compares its call arguments.
    #[test]
    fn slogin_store_calc_alloc_size_boundary() {
        run(
            old_calc_alloc_size,
            new_calc_alloc_size,
            0x003f_b898,
            126,
            &|c, r, seed| {
                for i in 0..5u32 {
                    c.bus.write32(ALIGNMENT_TABLE + 4 * i, ALIGNMENT_ALL_4_1);
                }
                let payload = match seed % 7 {
                    0 => 0u32,
                    1 => 1,
                    2 => 4,
                    3 => 0xfff,
                    4 => 0xffff_fff4,
                    5 => 0xffff_fff5,
                    _ => r.next_u32(),
                };
                let high = if (seed / 63) % 2 == 1 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[A0][0] = payload as u64 | high;
                c.g[A1][0] = match (seed / 7) % 9 {
                    0..=4 => ((seed / 7) % 9) as u64,
                    5 => 5,
                    6 => 6,
                    7 => 1u64 << 32,
                    _ => u64::MAX,
                };
            },
        );
    }

    result_pair!(
        old_get_block_header,
        new_get_block_header,
        ssx3_ee::s15::f_003fb910__generated,
        a_slogin_store_get_block_header
    );

    // Branches: validate low byte zero (0, 0x100, 1<<32) skips memcmp; nonzero compares matching
    // or one corrupted header byte; header misaligned 0..3; high payload bits ignored; the 12
    // template bytes at 0x497550 are random.
    #[test]
    fn slogin_store_get_block_header_boundary() {
        run(
            old_get_block_header,
            new_get_block_header,
            0x003f_b910,
            96,
            &|c, r, seed| {
                let validate = match seed % 6 {
                    0 => 0,
                    1 => 0x100,
                    2 => 1,
                    3 => 0x101,
                    4 => 1u64 << 32,
                    _ => u64::MAX,
                };
                let header = HEADER + seed % 4;
                let payload = header + BLOCK_HEADER_BYTES;
                let corrupt = if (seed / 6) % 2 == 1 {
                    (seed / 12) % BLOCK_HEADER_BYTES
                } else {
                    u32::MAX
                };
                for i in 0..BLOCK_HEADER_BYTES {
                    let b = r.next_u32() as u8;
                    c.bus.write8(BLOCK_HEADER_TEMPLATE + i, b);
                    c.bus
                        .write8(header + i, if i == corrupt { b ^ 0x5a } else { b });
                }
                let high = if (seed / 24) % 2 == 1 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[A0][0] = (payload as u64) | high;
                c.g[A1][0] = validate;
            },
        );
    }

    void_pair!(
        old_set_record_header,
        new_set_record_header,
        ssx3_ee::s15::f_003fb958__generated,
        a_slogin_store_set_record_header
    );

    // Branches: header misaligned 0..3 and CRC pointer misaligned 0..3 (all pairs); pre-filled
    // header bytes around the 12-byte write.
    #[test]
    fn slogin_store_set_record_header_boundary() {
        run_leaf(
            old_set_record_header,
            new_set_record_header,
            0x003f_b958,
            48,
            &|c, r, seed| {
                let header = HEADER + seed % 4;
                let crc = HEADER + 0x100 + (seed / 4) % 4;
                for i in 0..0x20u32 {
                    c.bus.write8(HEADER + i, 0xa5);
                }
                for i in 0..4u32 {
                    c.bus.write8(crc + i, r.next_u32() as u8);
                }
                c.g[A0][0] = sx(header);
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A3][0] = sx(crc);
            },
        );
    }

    void_pair!(
        old_write_sentinel,
        new_write_sentinel,
        ssx3_ee::s15::f_003fb9a0__generated,
        a_slogin_store_write_sentinel
    );

    // Branches: destination misaligned 0..3; the 12 template bytes at 0x497550 are random; the
    // surrounding 0x20 bytes are pre-filled.
    #[test]
    fn slogin_store_write_sentinel_boundary() {
        run_leaf(
            old_write_sentinel,
            new_write_sentinel,
            0x003f_b9a0,
            48,
            &|c, r, seed| {
                for i in 0..0x20u32 {
                    c.bus.write8(HEADER + i, 0xa5);
                }
                for i in 0..BLOCK_HEADER_BYTES {
                    c.bus.write8(BLOCK_HEADER_TEMPLATE + i, r.next_u32() as u8);
                }
                c.g[A0][0] = sx(HEADER + seed % 4);
            },
        );
    }

    void_pair!(
        old_get_record_header,
        new_get_record_header,
        ssx3_ee::s15::f_003fb9d0__generated,
        a_slogin_store_get_record_header
    );

    // Branches: all eight output-presence combinations, header misaligned 0..3, outputs
    // misaligned 0..3; a few absent pointers hold nonzero high words with zero low word (the
    // 64-bit null test writes to address 0).
    #[test]
    fn slogin_store_get_record_header_boundary() {
        run_leaf(
            old_get_record_header,
            new_get_record_header,
            0x003f_b9d0,
            256,
            &|c, r, seed| {
                let present = seed % 8;
                let header = HEADER + (seed / 8) % 4;
                let out = (seed / 32) % 4;
                let high_null = (seed / 128) % 2 == 1;
                for i in 0..0x40u32 {
                    c.bus.write8(HEADER + 0x100 + i, 0xa5);
                }
                for i in 0..12u32 {
                    c.bus.write8(header + i, r.next_u32() as u8);
                }
                c.g[A0][0] = sx(header);
                for (bit, (reg, base)) in [(A1, 0x23100u32), (A2, 0x23110), (A3, 0x23120)]
                    .into_iter()
                    .enumerate()
                {
                    c.g[reg][0] = if (present >> bit) & 1 == 0 {
                        if high_null && bit == 0 {
                            1u64 << 32
                        } else if high_null && bit == 1 {
                            0x8000_0000u64 << 32
                        } else {
                            0
                        }
                    } else {
                        sx(DATA + base + out)
                    };
                }
            },
        );
    }

    result_pair!(
        old_find_record,
        new_find_record,
        ssx3_ee::s15::f_003fba20__generated,
        a_slogin_store_find_record
    );

    // Branches: empty directory; first match; second occurrence after a miss; absent kind;
    // high-word kind and high-word occurrence (both 64-bit compares); scan to the end.
    #[test]
    fn slogin_store_find_record_boundary() {
        run_leaf(
            old_find_record,
            new_find_record,
            0x003f_ba20,
            90,
            &|c, r, seed| {
                let mode = seed % 6;
                let (count, kinds, kind, occ): (u32, &[u32], u64, u64) = match mode {
                    0 => (0, &[], 5, 0),
                    1 => (3, &[5, 7, 5], 5, 0),
                    2 => (
                        3,
                        &[5, 7, 5],
                        5,
                        if (seed / 6) % 2 == 0 {
                            1
                        } else {
                            (1u64 << 32) | 1
                        },
                    ),
                    3 => (3, &[5, 7, 5], 9, 0),
                    4 => (3, &[5, 7, 5], (1u64 << 32) | 5, 0),
                    _ => (
                        6,
                        &[5, 7, 5, 9, 5, 5],
                        if (seed / 6) % 2 == 0 { 5 } else { 7 },
                        if (seed / 6) % 2 == 0 { 2 } else { 1 },
                    ),
                };
                set_dir_state(c, r, count, 6, kinds);
                c.g[A0][0] = kind;
                c.g[A1][0] = occ;
            },
        );
    }

    void_pair!(
        old_set_record_crc,
        new_set_record_crc,
        ssx3_ee::s15::f_003fba78__generated,
        a_slogin_store_set_record_crc
    );

    // Branches: directory count 0, 1, 3, 6; kind present/absent/high-word; occurrence present,
    // absent, beyond the last match, high-word; the scan always runs to the end.
    #[test]
    fn slogin_store_set_record_crc_boundary() {
        run_leaf(
            old_set_record_crc,
            new_set_record_crc,
            0x003f_ba78,
            96,
            &|c, r, seed| {
                let count = [0u32, 1, 3, 6][(seed % 4) as usize];
                let kinds = [5u32, 7, 5, 9, 5, 5];
                set_dir_state(c, r, count, 6, &kinds);
                let kind = [5u64, 7, 9, (1u64 << 32) | 5][((seed / 4) % 4) as usize];
                let occ = if (seed / 32) % 2 == 0 {
                    ((seed / 16) % 4) as u64
                } else {
                    (1u64 << 32) | ((seed / 16) % 4) as u64
                };
                let crc = OUT + 0x20;
                c.bus.write32(crc, r.next_u32());
                c.g[A0][0] = kind;
                c.g[A1][0] = occ;
                c.g[A2][0] = sx(crc);
            },
        );
    }

    result_pair!(
        old_add_record,
        new_add_record,
        ssx3_ee::s15::f_003fbad0__generated,
        a_slogin_store_add_record
    );

    // Branches: directory full (returns data end); first entry; entry after others; size + 12
    // wrapping to zero (len forced to 1); full after this entry or room to spare; noncanonical
    // high words in kind/size/crc reads are stored as their low words.
    #[test]
    fn slogin_store_add_record_boundary() {
        run_leaf(
            old_add_record,
            new_add_record,
            0x003f_bad0,
            108,
            &|c, r, seed| {
                let count = [0u32, 1, 3][(seed % 3) as usize];
                let capacity = count + [0u32, 1, 4][((seed / 3) % 3) as usize];
                let size = match (seed / 9) % 4 {
                    0 => r.next_u32() & 0xfff,
                    1 => 0xffff_fff4,
                    2 => 0,
                    _ => r.next_u32(),
                };
                prime_state(c, r);
                c.bus.write32(STATE + RECORD_COUNT, count);
                c.bus.write32(STATE + RECORD_CAPACITY, capacity);
                c.bus.write32(STATE + RECORDS, RECORDS_BUF);
                let data_end = r.next_u32();
                c.bus.write32(STATE + DATA_END, data_end);
                fill(c, r, RECORDS_BUF, 0x100 / 4);
                let crc = OUT + 0x20;
                c.bus.write32(crc, r.next_u32());
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | size as u64;
                c.g[A2][0] = sx(crc);
            },
        );
    }

    result_pair!(
        old_is_initialized,
        new_is_initialized,
        ssx3_ee::s15::f_003fc0d8__generated,
        a_slogin_store_is_initialized
    );

    // Branches: state word zero, 1, pointer, 0x80000000 (sign-extended lw is positive u64),
    // 0xffffffff, random (the old 0 < lw test is true for every nonzero low word).
    #[test]
    fn slogin_store_is_initialized_boundary() {
        run_leaf(
            old_is_initialized,
            new_is_initialized,
            0x003f_c0d8,
            48,
            &|c, r, seed| {
                let word = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => STATE,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(GAME_GP + STATE_GP, word);
            },
        );
    }

    // --- Checksum / cipher wrappers. -----------------------------------------------------------

    result_pair!(
        old_hash,
        new_hash,
        ssx3_ee::s15::f_003fbb50__generated,
        a_slogin_store_hash
    );

    // Branches: begin fails, update fails, final fails, all succeed; interface targets are miss
    // hook fakes (success answers 0, failure a nonzero pointer); data/size/out carry full 64-bit
    // lanes. The mapped error path calls the real MapHashError leaf.
    #[test]
    fn slogin_store_hash_boundary() {
        run(old_hash, new_hash, 0x003f_bb50, 96, &|c, r, seed| {
            prime_state(c, r);
            fill(c, r, HASH_TABLE, 0x20 / 4);
            c.bus.write32(STATE + HASH_IFACE, HASH_TABLE);
            let arm = seed % 4;
            let begin = if arm == 0 { IFACE_FAIL } else { IFACE_OK };
            let update = if arm == 1 { IFACE_FAIL } else { IFACE_OK };
            let finish = if arm == 2 { IFACE_FAIL } else { IFACE_OK };
            c.bus.write32(HASH_TABLE + HASH_RESET, begin);
            c.bus.write32(HASH_TABLE + HASH_UPDATE, update);
            c.bus.write32(HASH_TABLE + HASH_FINAL, finish);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        });
    }

    result_pair!(
        old_encrypt,
        new_encrypt,
        ssx3_ee::s15::f_003fbc40__generated,
        a_slogin_store_encrypt
    );

    fn cipher_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, encrypt: bool) {
        let arm = seed % 5;
        prime_state(c, r);
        fill(c, r, CIPHER_TABLE, 0x20 / 4);
        c.bus.write32(STATE + CIPHER_KEY, KEY_DST);
        c.bus.write32(STATE + CIPHER_KEY_LEN, 0x10 + seed % 0x20);
        let present = arm != 0;
        c.bus
            .write32(STATE + CIPHER_IFACE, if present { CIPHER_TABLE } else { 0 });
        if present {
            let transform_slot = if encrypt {
                CIPHER_ENCRYPT
            } else {
                CIPHER_DECRYPT
            };
            let other_slot = if encrypt {
                CIPHER_DECRYPT
            } else {
                CIPHER_ENCRYPT
            };
            let set_key = if arm == 1 { IFACE_FAIL } else { IFACE_OK };
            let transform = if arm == 2 { IFACE_FAIL } else { IFACE_OK };
            let reset = if arm == 3 { IFACE_FAIL } else { IFACE_OK };
            c.bus.write32(CIPHER_TABLE + CIPHER_SET_KEY, set_key);
            c.bus.write32(CIPHER_TABLE + transform_slot, transform);
            c.bus.write32(
                CIPHER_TABLE + other_slot,
                if transform == IFACE_OK {
                    IFACE_FAIL
                } else {
                    IFACE_OK
                },
            );
            c.bus.write32(CIPHER_TABLE + CIPHER_RESET, reset);
        }
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
    }

    // Branches: no cipher; set-key fails; transform fails; reset fails; all succeed; the other
    // transform slot is given the opposite answer so a wrong slot choice shows in the log/result.
    #[test]
    fn slogin_store_encrypt_boundary() {
        run(old_encrypt, new_encrypt, 0x003f_bc40, 100, &|c, r, seed| {
            cipher_fixture(c, r, seed, true)
        });
    }

    result_pair!(
        old_decrypt,
        new_decrypt,
        ssx3_ee::s15::f_003fbcd8__generated,
        a_slogin_store_decrypt
    );

    // As Encrypt with the decrypt transform slot (+0x14).
    #[test]
    fn slogin_store_decrypt_boundary() {
        run(old_decrypt, new_decrypt, 0x003f_bcd8, 100, &|c, r, seed| {
            cipher_fixture(c, r, seed, false)
        });
    }

    // --- Card operations. ---------------------------------------------------------------------

    result_pair!(
        old_begin_open,
        new_begin_open,
        ssx3_ee::s15::f_003fbd70__generated,
        a_slogin_store_begin_open
    );

    // Branches: StartOpen answer 0, mapped error, noncanonical high/low-zero, random full; all
    // four incoming lanes forwarded whole; in half the seeds the callee moves the gp state
    // pointer to STATE_ALT, so the reload after the call writes the alternate state block.
    #[test]
    fn slogin_store_begin_open_boundary() {
        run(
            old_begin_open,
            new_begin_open,
            0x003f_bd70,
            48,
            &|c, r, seed| {
                prime_state(c, r);
                fill_alt(c, r);
                if seed % 3 == 0 {
                    c.bus.write32(MUTATE_GATE, MUTATE_MAGIC);
                    c.bus.write32(MUTATE_TO, STATE_ALT);
                }
                let v = match seed % 4 {
                    0 => 0,
                    1 => 0xd,
                    2 => 1u64 << 32,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_OPEN, v);
                for lane in 0..4usize {
                    c.g[A0 + lane][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                }
            },
        );
    }

    result_pair!(
        old_seek_to_start,
        new_seek_to_start,
        ssx3_ee::s15::f_003fbdb8__generated,
        a_slogin_store_seek_to_start
    );

    // Branches: StartSeek answer 0, 0xd, noncanonical high/low-zero, random; step word 9 stored;
    // incoming argument registers ignored.
    #[test]
    fn slogin_store_seek_to_start_boundary() {
        run(
            old_seek_to_start,
            new_seek_to_start,
            0x003f_bdb8,
            40,
            &|c, r, seed| {
                prime_state(c, r);
                let v = match seed % 4 {
                    0 => 0,
                    1 => 0xd,
                    2 => 1u64 << 32,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_SEEK, v);
                for lane in 0..4usize {
                    c.g[A0 + lane][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                }
            },
        );
    }

    result_pair!(
        old_read_dir_header,
        new_read_dir_header,
        ssx3_ee::s15::f_003fbdf0__generated,
        a_slogin_store_read_dir_header
    );

    // Branches: CalcAllocSize answer 0/high-word/random; StartRead answer 0/error/noncanonical;
    // half the seeds move gp state to STATE_ALT inside CalcAllocSize so the directory-buffer read
    // comes from the saved original state while the StartRead a0 is the reloaded alternate state.
    #[test]
    fn slogin_store_read_dir_header_boundary() {
        run(
            old_read_dir_header,
            new_read_dir_header,
            0x003f_bdf0,
            48,
            &|c, r, seed| {
                prime_state(c, r);
                fill_alt(c, r);
                c.bus.write32(STATE + DIR_BUFFER, BLOCK);
                c.bus.write32(STATE_ALT + DIR_BUFFER, BLOCK + 0x40);
                if seed % 2 == 0 {
                    c.bus.write32(MUTATE_GATE, MUTATE_MAGIC);
                    c.bus.write32(MUTATE_TO, STATE_ALT);
                }
                let alloc = match seed % 3 {
                    0 => 0,
                    1 => 1u64 << 32 | 0x18,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                let read = match (seed / 3) % 4 {
                    0 => 0,
                    1 => 0xd,
                    2 => 1u64 << 32,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_ALLOC, alloc);
                c.bus.write64(RET_READ, read);
            },
        );
    }

    result_pair!(
        old_load_dir_entry,
        new_load_dir_entry,
        ssx3_ee::s15::f_003fbe40__generated,
        a_slogin_store_load_dir_entry
    );

    // Branches: Decrypt fails (returns its error as is); directory full / offset equals data_end
    // (returns 5); seek error/noncanonical, mapped; AddRecord offset equal, unequal, high-word
    // unequal. Half the seeds move gp state to STATE_ALT inside the first fake, so every reload
    // (directory buffer, crc destination, data end, seek state) follows the alternate block.
    #[test]
    fn slogin_store_load_dir_entry_boundary() {
        run(
            old_load_dir_entry,
            new_load_dir_entry,
            0x003f_be40,
            80,
            &|c, r, seed| {
                prime_state(c, r);
                fill_alt(c, r);
                c.bus.write32(STATE + DIR_BUFFER, HEADER);
                c.bus.write32(STATE_ALT + DIR_BUFFER, HEADER + 0x40);
                let data_end_state = 0x1000 + seed % 0x200;
                let data_end_alt = 0x2000 + seed % 0x200;
                c.bus.write32(STATE + DATA_END, data_end_state);
                c.bus.write32(STATE_ALT + DATA_END, data_end_alt);
                for i in 0..12u32 {
                    c.bus.write8(HEADER + i, r.next_u32() as u8);
                    c.bus.write8(HEADER + 0x40 + i, r.next_u32() as u8);
                }
                if (seed / 5) % 2 == 0 {
                    c.bus.write32(MUTATE_GATE, MUTATE_MAGIC);
                    c.bus.write32(MUTATE_TO, STATE_ALT);
                }
                let decrypt = if seed % 5 == 0 {
                    match seed / 5 {
                        0 => 0xd,
                        1 => 1u64 << 32,
                        _ => (((r.next_u32() as u64) << 32) | r.next_u32() as u64) | 1,
                    }
                } else {
                    0
                };
                c.bus.write64(RET_DECRYPT, decrypt);
                let add = match seed % 4 {
                    0 => sx(data_end_alt),
                    1 => sx(data_end_state),
                    2 => (1u64 << 32) | data_end_alt as u64,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_ADD, add);
                let seek = match seed % 4 {
                    0 => 0,
                    1 => 0xd,
                    2 => 1u64 << 32,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_SEEK, seek);
            },
        );
    }

    result_pair!(
        old_write_record,
        new_write_record,
        ssx3_ee::s15::f_003fbed0__generated,
        a_slogin_store_write_record
    );

    // Branches: header invalid (returns 4); first encrypt fails; payload encrypt fails; both
    // encrypts pass and StartWrite is mapped (0/error/noncanonical). Half the seeds move gp state
    // to STATE_ALT inside GetBlockHeader so all later reloads use the alternate fields.
    #[test]
    fn slogin_store_write_record_boundary() {
        run(
            old_write_record,
            new_write_record,
            0x003f_bed0,
            96,
            &|c, r, seed| {
                prime_state(c, r);
                fill_alt(c, r);
                let header_addr = HEADER + r.next_u32() % 4;
                for (at, tag) in [(STATE, 0u32), (STATE_ALT, 1u32)] {
                    c.bus.write32(at + RECORD_BUFFER, BLOCK + tag * 0x40);
                    c.bus.write32(at + RECORD_KIND, 0x11 + tag);
                    c.bus
                        .write32(at + RECORD_SIZE, 0x40 + tag * 8 + seed % 0x20);
                    c.bus.write32(at + RECORD_CRC, 0xc0de_0000 | seed | tag);
                }
                if (seed / 4) % 2 == 0 {
                    c.bus.write32(MUTATE_GATE, MUTATE_MAGIC);
                    c.bus.write32(MUTATE_TO, STATE_ALT);
                }
                let header = match seed % 4 {
                    0 => 0,
                    1 => sx(header_addr) as u64,
                    2 => ((r.next_u32() as u64) << 32) | header_addr as u64,
                    _ => ((r.next_u32() as u64) << 32) | (header_addr as u64 | 1),
                };
                c.bus.write64(RET_HEADER, header);
                let mode = (seed / 16) % 4;
                let (e0, e1) = match mode {
                    0 => (0u64, 0u64),
                    1 => (if seed % 2 == 0 { 0x1c } else { 1u64 << 32 }, 0),
                    2 => (
                        0,
                        if seed % 2 == 0 {
                            0x1d
                        } else {
                            (1u64 << 32) | 5
                        },
                    ),
                    _ => (0, 0),
                };
                c.bus.write64(ENC_ANS, e0);
                c.bus.write64(ENC_ANS + 8, e1);
                let block = match seed % 3 {
                    0 => 0,
                    1 => 1u64 << 32 | 0x18,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_ALLOC, block);
                let write = match seed % 4 {
                    0 => 0,
                    1 => 0xd,
                    2 => 1u64 << 32,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_WRITE, write);
            },
        );
    }

    result_pair!(
        old_read_record,
        new_read_record,
        ssx3_ee::s15::f_003fbf80__generated,
        a_slogin_store_read_record
    );

    // Branches: header 0/noncanonical/pointer, CalcAllocSize 0/high-word/random, StartRead
    // answer 0/error/noncanonical; half the seeds move gp state to STATE_ALT inside GetBlockHeader
    // so the record size comes from the alternate block and StartRead's a0 is the reloaded one.
    #[test]
    fn slogin_store_read_record_boundary() {
        run(
            old_read_record,
            new_read_record,
            0x003f_bf80,
            64,
            &|c, r, seed| {
                prime_state(c, r);
                fill_alt(c, r);
                c.bus.write32(STATE + RECORD_BUFFER, BLOCK);
                c.bus.write32(STATE_ALT + RECORD_BUFFER, BLOCK + 0x40);
                c.bus.write32(STATE + RECORD_SIZE, 0x20 + seed % 0x40);
                c.bus.write32(STATE_ALT + RECORD_SIZE, 0x80 + seed % 0x40);
                if seed % 2 == 0 {
                    c.bus.write32(MUTATE_GATE, MUTATE_MAGIC);
                    c.bus.write32(MUTATE_TO, STATE_ALT);
                }
                let header = match seed % 4 {
                    0 => 0,
                    1 => sx(HEADER) as u64,
                    2 => 1u64 << 32,
                    _ => ((r.next_u32() as u64) << 32) | HEADER as u64,
                };
                c.bus.write64(RET_HEADER, header);
                let block = match (seed / 4) % 3 {
                    0 => 0,
                    1 => 1u64 << 32 | 0x18,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_ALLOC, block);
                let read = match (seed / 12) % 4 {
                    0 => 0,
                    1 => 0xd,
                    2 => 1u64 << 32,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(RET_READ, read);
            },
        );
    }

    // --- Store lifecycle. ---------------------------------------------------------------------

    result_pair!(
        old_init,
        new_init,
        ssx3_ee::s15::f_003fc0e8__generated,
        a_slogin_store_init
    );

    // Branches: already initialized; card layer fails (normal and high-word/low-zero); state
    // allocation fails; checksum init fails; cipher start fails; key allocation fails; record
    // table allocation fails (with and without cipher); AllocBlock fails; success without and
    // with cipher. The key allocation answer carries a noncanonical high word forwarded whole to
    // memcpy; the directory block pointer is written by the AllocBlock fake and decremented by 12.
    #[test]
    fn slogin_store_init_boundary() {
        run(old_init, new_init, 0x003f_c0e8, 100, &|c, r, seed| {
            let arm = seed % 10;
            let parity = (seed / 10) % 2 == 1;
            let cipher = match arm {
                4 | 5 | 9 => true,
                8 => false,
                3 | 6 | 7 => parity,
                _ => false,
            };
            fill(c, r, STATE, 0xac / 4);
            fill(c, r, STATE_ALT, 0xac / 4);
            fill(c, r, CONFIG, 0x20 / 4);
            c.bus.write32(CONFIG + CONFIG_MAX_RECORDS, 2 + seed % 3);
            c.bus.write32(CONFIG + CONFIG_DEVICES, DATA + 0x21100);
            c.bus.write32(CONFIG + CONFIG_MC_FUNCS, DATA + 0x21200);
            c.bus.write32(CONFIG + CONFIG_KEY, KEY_SRC);
            c.bus.write32(CONFIG + CONFIG_KEY_LEN, 0x10 + seed % 0x20);
            c.bus.write32(
                CONFIG + CONFIG_CIPHER,
                if cipher { CIPHER_TABLE } else { 0 },
            );
            c.bus.write32(CONFIG + CONFIG_HEAP, DATA + 0x25000);
            fill(c, r, KEY_SRC, 0x40 / 4);
            fill(c, r, BLOCK, 0x40 / 4);
            fill(c, r, TABLE, 0x40 / 4);
            c.bus
                .write32(GAME_GP + STATE_GP, if arm == 0 { STATE } else { 0 });
            fill(c, r, HASH_TABLE, 0x20 / 4);
            c.bus.write32(
                HASH_TABLE + HASH_START,
                if arm == 3 { IFACE_FAIL } else { IFACE_OK },
            );
            fill(c, r, CIPHER_TABLE, 0x20 / 4);
            c.bus
                .write32(CIPHER_TABLE, if arm == 4 { IFACE_FAIL } else { IFACE_OK });
            c.bus.write32(CHECKSUM_TABLE, HASH_TABLE);
            let mc = match arm {
                1 => {
                    if parity {
                        (1u64 << 32) | 0
                    } else {
                        0xd
                    }
                }
                _ => 0,
            };
            c.bus.write64(RET_MCINIT, mc);
            let mut ans = [0u64; 5];
            let mut n = 0usize;
            ans[n] = if arm == 2 {
                0
            } else if parity && arm != 0 {
                ((r.next_u32() as u64) << 32) | STATE as u64
            } else {
                STATE as u64
            };
            n += 1;
            if cipher {
                ans[n] = if arm == 5 {
                    0
                } else if parity {
                    ((r.next_u32() as u64) << 32) | KEY_DST as u64
                } else {
                    KEY_DST as u64
                };
                n += 1;
            }
            ans[n] = if arm == 6 { 0 } else { TABLE as u64 };
            for k in 0..5u32 {
                c.bus.write64(ALLOC_ANS + 8 * k, ans[k as usize]);
            }
            c.bus.write64(RET_ALLOCBLOCK, if arm == 7 { 7 } else { 0 });
            c.bus.write32(DIR_BUF_PTR, BLOCK);
            c.g[A0][0] = sx(CONFIG);
        });
    }

    result_pair!(
        old_shutdown,
        new_shutdown,
        ssx3_ee::s15::f_003fc260__generated,
        a_slogin_store_shutdown
    );

    // Branches: not initialized (2); FreeBlock fails (unmapped error, normal and noncanonical);
    // cipher stop fails (mapped, cipher interface remains); checksum stop fails (mapped, hash
    // interface remains, cipher interface cleared); McShutdown fails (mapped, noncanonical error);
    // success with and without cipher. Template bytes at 0x497550 and the directory block are
    // filled per seed; all three free calls and both stop interface calls are compared.
    #[test]
    fn slogin_store_shutdown_boundary() {
        run(
            old_shutdown,
            new_shutdown,
            0x003f_c260,
            72,
            &|c, r, seed| {
                let arm = seed % 6;
                let parity = (seed / 6) % 2 == 1;
                prime_state(c, r);
                fill(c, r, BLOCK, 0x40 / 4);
                for i in 0..BLOCK_HEADER_BYTES {
                    c.bus.write8(BLOCK_HEADER_TEMPLATE + i, r.next_u32() as u8);
                }
                fill(c, r, HASH_TABLE, 0x20 / 4);
                fill(c, r, CIPHER_TABLE, 0x20 / 4);
                let cipher = arm == 2 || ((arm == 3 || arm == 4 || arm == 5) && parity);
                let heap = DATA + 0x25000;
                c.bus.write32(STATE + DIR_BUFFER, BLOCK);
                c.bus.write32(STATE + HEAP, heap);
                c.bus.write32(STATE + RECORD_CAPACITY, 2 + seed % 4);
                c.bus.write32(STATE + RECORDS, RECORDS_BUF);
                c.bus.write32(STATE + CIPHER_KEY, KEY_DST);
                c.bus.write32(STATE + CIPHER_KEY_LEN, 0x10 + seed % 0x20);
                c.bus
                    .write32(STATE + CIPHER_IFACE, if cipher { CIPHER_TABLE } else { 0 });
                c.bus.write32(STATE + HASH_IFACE, HASH_TABLE);
                c.bus.write32(
                    CIPHER_TABLE + IFACE_STOP,
                    if arm == 2 { IFACE_FAIL } else { IFACE_OK },
                );
                c.bus.write32(
                    HASH_TABLE + IFACE_STOP,
                    if arm == 3 { IFACE_FAIL } else { IFACE_OK },
                );
                c.bus.write64(RET_FREEBLOCK, 0);
                c.bus.write64(RET_MCSHUT, 0);
                match arm {
                    0 => {
                        c.bus.write32(GAME_GP + STATE_GP, 0);
                    }
                    1 => {
                        let err = if parity {
                            ((r.next_u32() as u64) << 32) | 4
                        } else {
                            0x8000_0004u32 as u64
                        };
                        c.bus.write64(RET_FREEBLOCK, err);
                    }
                    4 => {
                        let err = if parity {
                            ((r.next_u32() as u64) << 32) | 0
                        } else {
                            0xd
                        };
                        c.bus.write64(RET_MCSHUT, err);
                    }
                    _ => {}
                }
                for lane in 0..4usize {
                    c.g[A0 + lane][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                }
            },
        );
    }

    // --- Store lifecycle entry points. ---------------------------------------------------------

    result_pair!(
        old_create,
        new_create,
        ssx3_ee::s15::f_003fc390__generated,
        a_slogin_store_create
    );

    // Branches: StartCreate answer 0, mapped error, noncanonical high/low-zero, random; step and
    // operation words set to 1 in the state block; three incoming argument lanes forwarded whole.
    #[test]
    fn slogin_store_create_boundary() {
        run(old_create, new_create, 0x003f_c390, 32, &|c, r, seed| {
            prime_state(c, r);
            let v = match seed % 4 {
                0 => 0,
                1 => 0xd,
                2 => 1u64 << 32,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            c.bus.write64(RET_CREATE, v);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A2][0] = ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64;
            c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        });
    }

    result_pair!(
        old_delete,
        new_delete,
        ssx3_ee::s15::f_003fc3c0__generated,
        a_slogin_store_delete
    );

    // Branches: StartDelete answer 0, mapped error, noncanonical high/low-zero, random; step and
    // operation words set to 2 in the state block; three incoming argument lanes forwarded whole.
    #[test]
    fn slogin_store_delete_boundary() {
        run(old_delete, new_delete, 0x003f_c3c0, 32, &|c, r, seed| {
            prime_state(c, r);
            let v = match seed % 4 {
                0 => 0,
                1 => 0xd,
                2 => 1u64 << 32,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            c.bus.write64(RET_DELETE, v);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A2][0] = ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64;
            c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        });
    }

    result_pair!(
        old_open,
        new_open,
        ssx3_ee::s15::f_003fc4c8__generated,
        a_slogin_store_open
    );

    // Branches: BeginOpen/StartOpen answer 0, mapped error, noncanonical high/low-zero, random;
    // the wrapper must pass the caller's first three lanes whole and set a3 = 4 (observed in the
    // StartOpen call log and the state operation word).
    #[test]
    fn slogin_store_open_boundary() {
        run(old_open, new_open, 0x003f_c4c8, 32, &|c, r, seed| {
            prime_state(c, r);
            let v = match seed % 4 {
                0 => 0,
                1 => 0xd,
                2 => 1u64 << 32,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            c.bus.write64(RET_OPEN, v);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A2][0] = ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64;
            c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        });
    }
}

#[cfg(all(test, feature = "ee-reference"))]
pub(crate) mod checksum_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::login_fakes::*;
    use crate::ssx3_ee::s15;

    const MAP_HASH: u32 = SLOGIN_STORE_MAP_HASH_ERROR;

    /// What the checksum interface does: each of its three calls may fail, then the digest's size
    /// and checksum. From 7 on it is the game's own last call, with and without its table.
    pub(crate) fn checksum(c: &mut Cpu, s: &mut Script, shape: u32, value: u32) {
        /// The running checksum: its table and its value before the last inversion.
        const RUNNING: u32 = 0x0045_1518;
        const DIGEST: u32 = SPARE + 0x80;
        let failures = [5, 0x1_0000_0000];
        for (n, call) in (0..).zip([CHECKSUM_RESET, CHECKSUM_UPDATE, CHECKSUM_FINAL]) {
            let fails = shape < 6 && shape / 2 == n;
            s.always(
                call,
                if fails {
                    failures[shape as usize % 2]
                } else {
                    0
                },
            );
        }
        c.bus.write32(DIGEST, 4);
        c.bus.write32(DIGEST + 4, DIGEST + 0x11);
        put32_unaligned(c, DIGEST + 0x11, value);
        s.effect(CHECKSUM_FINAL, |c, _| {
            let at = c.g[A0][0] as u32;
            c.bus.write32(at, DIGEST);
        });
        if shape >= 7 {
            c.bus
                .write32(CHECKSUM + 0x14, crate::slogin_10::CRC32_FINAL);
            c.bus.write32(RUNNING, u32::from(shape == 7));
            c.bus.write32(RUNNING + 0xc, !value);
        }
    }

    pub(crate) fn put32_unaligned(c: &mut Cpu, at: u32, value: u32) {
        for (at, byte) in (at..).zip(value.to_le_bytes()) {
            c.bus.write8(at, byte);
        }
    }

    fn hash_directory(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let count = [1, 3, 0, 0x1000_0000, 0x0fff_ffff][seed as usize / 9 % 5];
        c.bus.write32(STORE + RECORD_COUNT, count);
        // The original reads through a pointer that nobody wrote after an error.
        let shape = [6, 6, 7][seed as usize % 3];
        checksum(c, s, shape, r.next_u32());
        clear_stack(c);
        // Without entries the 0 goes out as one word, which needs an aligned address.
        let odd = if count << 4 == 0 { 0 } else { seed % 4 };
        args(c, &[pointer(r, SPARE + odd)]);
    }

    #[test]
    fn slogin_store_hash_directory_boundary() {
        check(Row {
            entry: 0x003f_bbe0,
            old: s15::f_003fbbe0__generated,
            table: TYPED,
            seeds: 45,
            fixture: hash_directory,
            exits: &[
                (&[], Some(0)),
                (&[], Some(0x1000_0000)),
                (&[CHECKSUM_RESET, CHECKSUM_UPDATE], None),
                (&[CHECKSUM_RESET, CHECKSUM_UPDATE, CHECKSUM_FINAL], None),
            ],
        });
    }

    /// Both forms of the hash, on the game's own checksum, with and without its table.
    #[test]
    fn store_digest_matches_pointer() {
        use crate::difftest::{elf_image, fresh, DATA, GAME_GP};
        /// The running checksum starts with the address of its table.
        const RUNNING: u32 = 0x0045_1518;
        const STATE: u32 = DATA + 0x100;
        const TABLE: u32 = DATA + 0x1000;
        const TEXT: u32 = DATA + 0x2001;
        const OUT: u32 = DATA + 0x3000;
        let mut c = fresh();
        elf_image(&mut c);
        c.g[GP][0] = sx(GAME_GP);
        c.bus.write32(GAME_GP + STATE_GP, STATE);
        let checksum = crate::slogin_6::crc32_get_interface() as u32;
        c.bus.write32(STATE + HASH_IFACE, checksum);
        assert!(crate::slogin_6::crc32_build_table(&mut c, TABLE.into()).is_ok());
        for (at, byte) in (TEXT..).zip(*b"123456789") {
            c.bus.write8(at, byte);
        }
        for (table, size, expected) in [(TABLE, 9, 0xcbf4_3926), (TABLE, 0, 0), (0, 9, 0)] {
            c.bus.write32(RUNNING, table);
            let Ok(error) = slogin_store_hash(&mut c, TEXT.into(), size, OUT.into()) else {
                panic!("unwound");
            };
            let Ok(digest) = store_digest(&mut c, TEXT.into(), size, OUT) else {
                panic!("unwound");
            };
            match digest {
                Ok(digest) => {
                    assert_eq!((error, digest.at), (0, c.bus.read32(OUT)));
                    assert_eq!(digest.word(&mut c), expected);
                }
                Err(same) => assert_eq!((error, table), (same, 0)),
            }
        }
    }

    /// Without a digest the directory's checksum is 0.
    #[test]
    fn hash_directory_after_an_error() {
        fn failing(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            hash_directory(c, r, s, 0);
            checksum(c, s, [0, 1, 2, 3, 4, 5, 8][seed as usize], 7);
            dirty_stack(c);
            c.bus.write32(SPARE, 0x5555_5555);
        }
        for seed in 0..7 {
            let row = Row {
                entry: 0x003f_bbe0,
                old: s15::f_003fbbe0__generated,
                table: TYPED,
                seeds: 7,
                fixture: failing,
                exits: &[],
            };
            let (outcome, mut c) = alone(row, seed);
            assert_eq!(outcome.calls.last().map(|call| call.target), Some(MAP_HASH));
            assert_eq!(c.bus.read32(SPARE), 0, "seed {seed}");
            assert_eq!(outcome.v0, 0, "seed {seed}");
        }
    }

    fn verify_record(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let header = SPARE + 0x40 + seed % 4;
        s.always(SLOGIN_STORE_GET_BLOCK_HEADER, sx(header));
        let shape = seed / 9;
        let [kind, size, crc] = [r.next_u32(), r.next_u32(), r.next_u32()];
        for (at, word) in (header..).step_by(4).zip([kind, size, crc]) {
            put32_unaligned(c, at, word);
        }
        c.bus
            .write32(STORE + RECORD_KIND, kind ^ u32::from(shape == 1));
        c.bus
            .write32(STORE + RECORD_SIZE, size ^ u32::from(shape == 2) << 31);
        let errors = match shape {
            3 => [0x1_0000_0000, 0],
            4 => [0, 9],
            _ => [0, 0],
        };
        s.answers(SLOGIN_STORE_DECRYPT, &errors);
        checksum(c, s, seed % 9, crc);
        c.bus.write32(SPARE + 0x80, if shape == 5 { 3 } else { 4 });
        s.always(MEMCMP, [0, 1, 0x1_0000_0000][seed as usize / 2 % 3]);
        dirty_stack(c);
    }

    #[test]
    fn slogin_store_verify_record_boundary() {
        const HEADER: u32 = SLOGIN_STORE_GET_BLOCK_HEADER;
        const DECRYPT: u32 = SLOGIN_STORE_DECRYPT;
        const RESET: u32 = CHECKSUM_RESET;
        const UPDATE: u32 = CHECKSUM_UPDATE;
        const FINAL: u32 = CHECKSUM_FINAL;
        check(Row {
            entry: 0x003f_bfe0,
            old: s15::f_003fbfe0__generated,
            table: TYPED,
            seeds: 72,
            fixture: verify_record,
            exits: &[
                (&[HEADER, DECRYPT], Some(0x1_0000_0000)),
                (&[HEADER, DECRYPT], Some(0xb)),
                (&[HEADER, DECRYPT], Some(0x6e)),
                (&[HEADER, DECRYPT, DECRYPT], Some(9)),
                (&[HEADER, DECRYPT, DECRYPT, RESET, MAP_HASH], None),
                (&[HEADER, DECRYPT, DECRYPT, RESET, UPDATE, MAP_HASH], None),
                (
                    &[HEADER, DECRYPT, DECRYPT, RESET, UPDATE, FINAL, MAP_HASH],
                    None,
                ),
                (&[HEADER, DECRYPT, DECRYPT, RESET, UPDATE, FINAL], Some(0xb)),
                (
                    &[HEADER, DECRYPT, DECRYPT, RESET, UPDATE, FINAL, MEMCMP],
                    Some(0),
                ),
                (
                    &[HEADER, DECRYPT, DECRYPT, RESET, UPDATE, FINAL, MEMCMP],
                    Some(0xa),
                ),
                (&[HEADER, DECRYPT, DECRYPT, RESET, UPDATE, MEMCMP], Some(0)),
            ],
        });
    }
}
