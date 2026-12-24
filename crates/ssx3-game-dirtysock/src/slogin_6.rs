//! `slogin_6` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-slogin-6`): the memory-card back-end queries, the CRC-32 service
//! (`Crc32_TableEntry`, `_BuildTable`, `_Init`, `_Shutdown`, `_GetInterface`) and the login
//! store error/interface accessors.
//!
//! The CRC-32 state block (`0x0045_1518`: table pointer `+0`, word `+4`, word `+8`, word `+0xc`,
//! heap `+0x10`) and the memory-card dispatch tables stay in guest RAM at their game addresses
//! and layouts, accessed through the named offsets below. Calls to every other function stay
//! `call_regs` by address so the call logs match the generated twins' (including the two
//! `Crc32_BuildTable` -> `Crc32_TableEntry` calls inside this file, and the allocator/free
//! calls).
//!
//! `SLoginMc_CreateStep` and `SLoginMc_DeleteStep` build the directory's path in Rust and lend it,
//! in their frame, to the card driver's search.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! the event back-edge delivery in the 60 Hz boundary fixtures (the loop heads are kept), and
//! the stale caller-saved lanes some callees ignore (`Crc32_BuildTable` only takes `a0` after
//! the allocator returns; the test's allocator fake clobbers `a1`..`a3` as the ABI allows).
//! Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::slogin_3::card::*;
use crate::tagsunk_2::{call_wide, request_frame};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TIB_EXT_MEM_ALLOC: u32 = 0x0026_6728;
const TIB_EXT_MEM_FREE: u32 = 0x0026_6760;
const CRC32_TABLE_ENTRY: u32 = 0x003f_b318;
const CRC32_BUILD_TABLE: u32 = 0x003f_b358;
const CRC32_GET_INTERFACE: u32 = 0x003f_b5e8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The CRC-32 service state block: `{ uint* table; int +0x4; int +0x8; uint +0xc; void* heap
/// +0x10 }`.
const CRC32_STATE: u32 = 0x0045_1518;
const CRC32_STATE_TABLE: u32 = 0x0;
const CRC32_STATE_WORD_4: u32 = 0x4;
const CRC32_STATE_WORD_8: u32 = 0x8;
const CRC32_STATE_WORD_C: u32 = 0xc;
const CRC32_STATE_HEAP: u32 = 0x10;

/// The CRC-32 table allocation: 256 words, 4-byte aligned.
const CRC32_TABLE_ENTRIES: u32 = 0x100;
const CRC32_TABLE_BYTES: u64 = 0x400;
const CRC32_TABLE_ALIGN: u64 = 4;

/// The reflected CRC-32 polynomial (`lui`/`ori`, sign-extended as the old body leaves it).
const CRC32_POLYNOMIAL: u32 = 0xedb8_8320;

/// Where [`slogin_mc_delete_step`] goes back to for the next device.
const DELETE_NEXT_DEVICE_HEAD: u32 = 0x003f_af60;

/// `Crc32_TableEntry` back-edge head.
const CRC32_TABLE_ENTRY_HEAD: u32 = 0x003f_b328;
/// `Crc32_BuildTable` back-edge head.
const CRC32_BUILD_TABLE_HEAD: u32 = 0x003f_b370;

/// The CRC-32 checksum interface at `0x0049_7508` and the login store's cipher interface at
/// `0x0049_7528` (the `lui` page is `0x0049_0000`).
const CRC32_INTERFACE: u32 = 0x0049_7508;
const SLOGIN_STORE_CIPHER_INTERFACE: u32 = 0x0049_7528;

/// `SLoginMc_CalcSaveSizeImpl` fields and overhead.
const CALC_SAVE_SIZE_FIRST: u32 = 0x3cc;
const CALC_SAVE_SIZE_SECOND: u32 = 0x4;
const CALC_SAVE_SIZE_OVERHEAD: u32 = 0x1400;

/// Error-range bases of the login store's mappers.
const SLOGIN_STORE_MC_ERROR_BASE: u32 = 100;
const SLOGIN_STORE_CIPHER_ERROR_BASE: u32 = 200;

/// Error results of the CRC-32 service.
const CRC32_ERR_ALREADY_INIT: u64 = 5;
const CRC32_ERR_NO_MEMORY: u64 = 1;
const CRC32_ERR_NOT_INIT: u64 = 6;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `f` by address with the four whole 64-bit argument lanes the old bodies leave in
/// `a0`..`a3`; returns the callee's whole 64-bit `v0`.
fn call_regs(c: &mut Cpu, f: u32, regs: [u64; 4]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Round a 32-bit byte count up to whole KiB.
#[inline]
fn round_up_kib(bytes: u32) -> u32 {
    let q = bytes >> 10;
    if bytes & 0x3ff != 0 {
        q.wrapping_add(1)
    } else {
        q
    }
}

/// `SLoginMc_IsAvailable` (0x3fb278): the card back end is always available; leaves 1 in `v0`.
pub fn slogin_mc_is_available() -> u64 {
    1
}

/// `void SLoginMc_CalcSaveSizeImpl(const void* icon, uint* bytes, uint* files)` (0x3fb280):
/// round the words at `icon+0x3cc` and `icon+4` up to whole KiB, add 5 KiB, store that size in
/// `*bytes` and 3 in `*files`; returns the computed size in `v0` (sign-extended, as the shifts
/// and add do).
pub fn slogin_mc_calc_save_size_impl(c: &mut Cpu, icon: u64, bytes: u64, files: u64) -> R<u64> {
    let icon = icon as u32;
    let first = rd32(c, icon.wrapping_add(CALC_SAVE_SIZE_FIRST));
    let first_rounded = sx(round_up_kib(first).wrapping_shl(10)) as u32;
    let second = rd32(c, icon.wrapping_add(CALC_SAVE_SIZE_SECOND));
    let second_rounded = sx(round_up_kib(second).wrapping_shl(10)) as u32;
    let size = first_rounded
        .wrapping_add(second_rounded)
        .wrapping_add(CALC_SAVE_SIZE_OVERHEAD);
    wr32(c, bytes as u32, size);
    wr32(c, files as u32, 3);
    Ok(sx(size))
}

/// `void SLoginMc_GetChecksumIfaceImpl(const ChecksumIface** out)` (0x3fb2c8): fetch the CRC-32
/// interface, store it in `*out` when `out` is non-null, and leave the interface pointer in
/// `v0`.
pub fn slogin_mc_get_checksum_iface_impl(
    c: &mut Cpu,
    out: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let iface = call_regs(c, CRC32_GET_INTERFACE, [out, a1, a2, a3])?;
    if out != 0 {
        c.sw(out as u32, iface);
    }
    Ok(iface)
}

/// `void SLoginMc_SetBusy(...)` (0x3fb2f8): no operation (leaves `v0` untouched).
pub fn slogin_mc_set_busy() {}

/// `int SLoginMc_GetDataOffsetImpl(void)` (0x3fb300): the login data starts at offset 0.
pub fn slogin_mc_get_data_offset_impl() -> u64 {
    0
}

/// `int SLoginMc_ValidateIconSys(const void* icon_sys)` (0x3fb308): 0 when an icon pointer is
/// given (any nonzero 64-bit register), else error 12.
pub fn slogin_mc_validate_icon_sys(icon: u64) -> R<u64> {
    Ok(if icon != 0 { 0 } else { 12 })
}

/// `uint Crc32_TableEntry(uint n)` (0x3fb318): the CRC-32 table entry for byte `n`; eight
/// right shifts, xoring the reflected polynomial whenever the shifted-out bit is set.
pub fn crc32_table_entry(c: &mut Cpu, n: u64) -> u64 {
    let mut a = n;
    let poly = sx(CRC32_POLYNOMIAL);
    for i in 0..8 {
        let bit = (a & 1) != 0;
        let shifted = sx((a as u32) >> 1);
        a = if bit { shifted ^ poly } else { shifted };
        if i != 7 && event_due(c) {
            deliver_event_here(c, CRC32_TABLE_ENTRY_HEAD);
        }
    }
    a
}

/// `void Crc32_BuildTable(uint table[256])` (0x3fb358): fill the 256-word CRC-32 lookup table
/// with `Crc32_TableEntry(0..255)`.
pub fn crc32_build_table(c: &mut Cpu, table: u64) -> R<()> {
    let mut ptr = table as u32;
    for i in 0..CRC32_TABLE_ENTRIES {
        let v = call_regs(c, CRC32_TABLE_ENTRY, [i as u64, 0, 0, 0])?;
        c.sw(ptr, v);
        ptr = ptr.wrapping_add(4);
        if i + 1 != CRC32_TABLE_ENTRIES && event_due(c) {
            deliver_event_here(c, CRC32_BUILD_TABLE_HEAD);
        }
    }
    // The old loop's exit comparison leaves 0 in v0 (the last iteration's `i < 256` is false).
    c.g[V0][0] = 0;
    Ok(())
}

/// `int Crc32_Init(void* heap)` (0x3fb3a0): allocate the 1 KiB CRC-32 table from `heap`, build
/// it, and set the state words (`+4 = 4`, `+8 = 0`, `+0xc = 0xffffffff`, `+0x10 = heap`); returns
/// 0, 5 when already initialised, or 1 when the allocation fails.
pub fn crc32_init(c: &mut Cpu, heap: u64, a3: u64) -> R<u64> {
    if c.lw(CRC32_STATE) != 0 {
        return Ok(CRC32_ERR_ALREADY_INIT);
    }
    let alloc = call_regs(
        c,
        TIB_EXT_MEM_ALLOC,
        [heap, CRC32_TABLE_BYTES, CRC32_TABLE_ALIGN, a3],
    )?;
    wr32(c, CRC32_STATE, alloc as u32);
    if alloc == 0 {
        return Ok(CRC32_ERR_NO_MEMORY);
    }
    wr32(c, CRC32_STATE + CRC32_STATE_HEAP, heap as u32);
    call_regs(c, CRC32_BUILD_TABLE, [alloc, 0, 0, 0])?;
    wr32(c, CRC32_STATE + CRC32_STATE_WORD_4, 4);
    wr32(c, CRC32_STATE + CRC32_STATE_WORD_C, 0xffff_ffff);
    wr32(c, CRC32_STATE + CRC32_STATE_WORD_8, 0);
    Ok(0)
}

/// `int Crc32_Shutdown(void)` (0x3fb430): free the CRC-32 table back to the heap stored in its
/// state and clear the table pointer; 6 when not initialised.
pub fn crc32_shutdown(c: &mut Cpu) -> R<u64> {
    let table = c.lw(CRC32_STATE + CRC32_STATE_TABLE);
    if table == 0 {
        return Ok(CRC32_ERR_NOT_INIT);
    }
    let heap = c.lw(CRC32_STATE + CRC32_STATE_HEAP);
    call_regs(
        c,
        TIB_EXT_MEM_FREE,
        [heap, table, CRC32_TABLE_BYTES, CRC32_TABLE_ALIGN],
    )?;
    c.sw(CRC32_STATE + CRC32_STATE_TABLE, 0);
    Ok(0)
}

/// `const ChecksumIface* Crc32_GetInterface(void)` (0x3fb5e8): the CRC-32 interface at
/// `0x0049_7508`.
pub fn crc32_get_interface() -> u64 {
    CRC32_INTERFACE as u64
}

/// `const CipherIface* SLoginStore_GetCipherIface(void)` (0x3fb800): the cipher interface at
/// `0x0049_7528`.
pub fn slogin_store_get_cipher_iface() -> u64 {
    SLOGIN_STORE_CIPHER_INTERFACE as u64
}

#[inline]
fn map_store_error(error: u64, base: u32) -> u64 {
    if error != 0 {
        sx((error as u32).wrapping_add(base))
    } else {
        0
    }
}

/// `int SLoginStore_MapMcError(int mc_error)` (0x3fb810): memory-card errors move into the
/// store's error range (`+100`, 0 stays 0).
pub fn slogin_store_map_mc_error(error: u64) -> u64 {
    map_store_error(error, SLOGIN_STORE_MC_ERROR_BASE)
}

/// `int SLoginStore_MapCipherError(int cipher_error)` (0x3fb828): cipher errors move into the
/// store's error range (`+200`, 0 stays 0).
pub fn slogin_store_map_cipher_error(error: u64) -> u64 {
    map_store_error(error, SLOGIN_STORE_CIPHER_ERROR_BASE)
}

// --- Card steps. -------------------------------------------------------------------------------

/// `int SLoginMc_CreateStep(int result, int* out, const int* detail)` (0x3fa8f8): one phase of
/// creating the save on the first device with room (mode 1) or on one device (mode 4): find that
/// it is not there yet, check the space, make the directory and its empty data file, write the icon
/// and `icon.sys`. `result` and `detail` are the driver's answer to the last phase.
pub fn slogin_mc_create_step(c: &mut Cpu, result: u64, out: u64, detail: u64) -> R<u64> {
    const FRAME: u32 = 0x80;
    const CREATE_ANY: u64 = 1;
    const CREATE_ONE: u64 = 4;
    const PHASE_FREE: u64 = 3;
    const PHASE_ENTRIES: u64 = 4;
    const PHASE_MAKE_DIR: u64 = 5;
    const PHASE_OPEN_ICON: u64 = 6;
    const PHASE_WRITE_ICON: u64 = 7;
    const PHASE_FLUSH_ICON: u64 = 8;
    const PHASE_CLOSE_ICON: u64 = 9;
    const PHASE_OPEN_ICON_SYS: u64 = 0xa;
    const PHASE_WRITE_ICON_SYS: u64 = 0xb;
    const PHASE_FLUSH_ICON_SYS: u64 = 0xc;
    const PHASE_CLOSE_ICON_SYS: u64 = 0xd;
    const PHASE_OPEN_DATA: u64 = 0xe;
    const PHASE_FLUSH_DATA: u64 = 0x10;
    const PHASE_CLOSE_DATA: u64 = 0x11;
    const FOUND: u64 = 1;
    const ALREADY_THERE: u64 = 8;
    const NO_ROOM: u64 = 0xe;
    /// Driver words: the icon's address and size, `icon.sys`, and what the save needs.
    const ICON: u32 = SAVE;
    const ICON_SIZE: u32 = SAVE + 4;
    const ICON_SYS: u32 = SAVE + 8;
    const ICON_SYS_BYTES: u64 = 0x3c4;
    const BYTES_NEEDED: u32 = 0x420;
    const ENTRIES_NEEDED: u32 = 0x424;

    if out == 0 || detail == 0 || !matches!(mode(c), CREATE_ANY | CREATE_ONE) {
        return Ok(BAD_STATE);
    }
    let at = out as u32;
    c.sw(at, WAITING);
    request_frame(c, FRAME, |c, sp| match (phase(c), result) {
        (PHASE_INFO, 0) => find_dir(c, sp),
        (PHASE_INFO, NO_CARD) if mode(c) == CREATE_ANY => match next_device(c)? {
            Some(device) => start_device(c, device),
            None => over_with_recorded(c, at),
        },
        (PHASE_FIND_DIR, 0) => match c.lw(detail as u32) {
            0 => {
                let device = device(c);
                start(c, PHASE_FREE, GET_FREE, [device])
            }
            FOUND => {
                set_error(c, ALREADY_THERE)?;
                finish(c)
            }
            _ => over(c, at, BAD_ANSWER),
        },
        (PHASE_FREE | PHASE_ENTRIES, 0) => {
            let checks_space = phase(c) == PHASE_FREE;
            let free = c.lw(detail as u32);
            if (free as i64) < 0 {
                return over(c, at, BAD_ANSWER);
            }
            let needed = if checks_space {
                BYTES_NEEDED
            } else {
                ENTRIES_NEEDED
            };
            if free < driver(c, needed) {
                set_error(c, NO_ROOM)?;
                return finish(c);
            }
            if checks_space {
                let device = device(c);
                return start(c, PHASE_ENTRIES, GET_ENTRIES, [device]);
            }
            build_file_paths(c)?;
            let args = [field(c, PATH_A), driver(c, BYTES_NEEDED), device(c)];
            start(c, PHASE_MAKE_DIR, MAKE_DIR, args)
        }
        (PHASE_MAKE_DIR, 0) => {
            let name = field(c, PATH_A);
            create_file(c, PHASE_OPEN_DATA, name)
        }
        (PHASE_OPEN_DATA, 0) => {
            let file = c.lw(detail as u32);
            if (file as i64) < 0 {
                return fail_and_flush(c, out, 0);
            }
            keep_file(c, file);
            flush_file(c, PHASE_FLUSH_DATA)
        }
        (PHASE_FLUSH_DATA, 0) => close_file(c, PHASE_CLOSE_DATA),
        (PHASE_CLOSE_DATA, 0) => create_file(c, PHASE_OPEN_ICON, sx(ICON_NAME)),
        (PHASE_OPEN_ICON, 0) => {
            let file = c.lw(detail as u32);
            keep_file(c, file);
            let args = [file, driver(c, ICON), driver(c, ICON_SIZE)];
            start(c, PHASE_WRITE_ICON, WRITE, args)
        }
        (PHASE_WRITE_ICON, 0) => flush_file(c, PHASE_FLUSH_ICON),
        (PHASE_FLUSH_ICON, 0) => close_file(c, PHASE_CLOSE_ICON),
        (PHASE_CLOSE_ICON, 0) => create_file(c, PHASE_OPEN_ICON_SYS, sx(ICON_SYS_NAME)),
        (PHASE_OPEN_ICON_SYS, 0) => {
            let file = c.lw(detail as u32);
            keep_file(c, file);
            let args = [file, driver_at(c, ICON_SYS), ICON_SYS_BYTES];
            start(c, PHASE_WRITE_ICON_SYS, WRITE, args)
        }
        (PHASE_WRITE_ICON_SYS, 0) => flush_file(c, PHASE_FLUSH_ICON_SYS),
        (PHASE_FLUSH_ICON_SYS, 0) => close_file(c, PHASE_CLOSE_ICON_SYS),
        (PHASE_CLOSE_ICON_SYS, 0) => finish(c),
        (PHASE_FINISH, 0) => {
            if mode(c) != CREATE_ONE {
                if recorded(c)? == 0 {
                    return over(c, at, 0);
                }
                if let Some(device) = next_device(c)? {
                    return start_device(c, device);
                }
            }
            over_with_recorded(c, at)
        }
        (PHASE_INFO | PHASE_FINISH, _) => over(c, at, result),
        (PHASE_WRITE_ICON | PHASE_WRITE_ICON_SYS | PHASE_OPEN_DATA, _) => {
            fail_and_flush(c, out, result)
        }
        (PHASE_FLUSH_ICON | PHASE_FLUSH_ICON_SYS | PHASE_FLUSH_DATA, _) => {
            fail_and_close(c, out, result)
        }
        (PHASE_FIND_DIR..=PHASE_OPEN_DATA | PHASE_CLOSE_DATA, _) => fail(c, out, result),
        _ => over(c, at, BAD_STATE),
    })
}

/// Create the file named at `name` in the save's directory.
fn create_file(c: &mut Cpu, phase: u64, name: u64) -> R<u64> {
    const CREATE_READ_WRITE: u64 = 0x203;
    let args = [field(c, PATH_A), name, device(c), CREATE_READ_WRITE];
    start(c, phase, OPEN, args)
}

fn flush_file(c: &mut Cpu, phase: u64) -> R<u64> {
    let file = open_file(c);
    start(c, phase, FLUSH, [file])
}

fn close_file(c: &mut Cpu, phase: u64) -> R<u64> {
    let file = open_file(c);
    start(c, phase, CLOSE, [file])
}

/// `int SLoginMc_DeleteStep(int result, int* out, const int* detail)` (0x3fae50): one phase of
/// deleting the save from the first device that has it (mode 2) or from one device (mode 5):
/// `icon.sys`, the icon and the data file, then the directory. `result` and `detail` are the
/// driver's answer to the last phase.
pub fn slogin_mc_delete_step(c: &mut Cpu, result: u64, out: u64, detail: u64) -> R<u64> {
    const FRAME: u32 = 0x80;
    const DELETE_ANY: u64 = 2;
    const DELETE_ONE: u64 = 5;
    const PHASE_DELETE_DIR: u64 = 0x12;
    const PHASE_DELETE_ICON_SYS: u64 = 0x13;
    const PHASE_DELETE_ICON: u64 = 0x14;
    const PHASE_DELETE_DATA: u64 = 0x15;
    const FOUND: u64 = 1;

    if out == 0 || detail == 0 || !matches!(mode(c), DELETE_ANY | DELETE_ONE) {
        return Ok(BAD_STATE);
    }
    let at = out as u32;
    c.sw(at, WAITING);
    request_frame(c, FRAME, |c, sp| match phase(c) {
        PHASE_INFO => {
            set_error(c, 0)?;
            match result {
                0 => find_dir(c, sp),
                NO_CARD if mode(c) == DELETE_ANY => match next_device(c)? {
                    Some(device) => start_device(c, device),
                    None => over_with_recorded(c, at),
                },
                _ => over(c, at, result),
            }
        }
        PHASE_FIND_DIR if result != 0 => fail(c, out, result),
        PHASE_FIND_DIR => match c.lw(detail as u32) {
            FOUND => {
                let get_name = driver(c, GET_FOUND_NAME);
                let path = field(c, PATH_A);
                call_wide(c, get_name as u32, [path])?;
                delete_file(c, PHASE_DELETE_ICON_SYS, sx(ICON_SYS_NAME))
            }
            0 => fail(c, out, NOT_FOUND),
            _ => over(c, at, BAD_ANSWER),
        },
        deleted @ (PHASE_DELETE_ICON_SYS | PHASE_DELETE_ICON | PHASE_DELETE_DATA) => {
            // A file that is not there is as good as deleted.
            if result != NOT_FOUND && recorded(c)? == 0 {
                set_error(c, result)?;
            }
            if result == NO_CARD {
                return abort(c, out);
            }
            match deleted {
                PHASE_DELETE_ICON_SYS => delete_file(c, PHASE_DELETE_ICON, sx(ICON_NAME)),
                PHASE_DELETE_ICON => {
                    let name = field(c, PATH_A);
                    delete_file(c, PHASE_DELETE_DATA, name)
                }
                _ => {
                    let args = [field(c, PATH_A), device(c)];
                    start(c, PHASE_DELETE_DIR, DELETE_DIR, args)
                }
            }
        }
        PHASE_DELETE_DIR => {
            if recorded(c)? == 0 {
                set_error(c, result)?;
            }
            if result == 0 {
                finish(c)
            } else {
                abort(c, out)
            }
        }
        PHASE_FINISH if result != 0 => over(c, at, result),
        PHASE_FINISH => {
            if mode(c) != DELETE_ONE {
                if recorded(c)? == 0 {
                    return over(c, at, 0);
                }
                if let Some(device) = next_device(c)? {
                    if event_due(c) {
                        deliver_event_here(c, DELETE_NEXT_DEVICE_HEAD);
                    }
                    return start_device(c, device);
                }
            }
            over_with_recorded(c, at)
        }
        _ => over(c, at, BAD_STATE),
    })
}

/// Delete the file named at `name` in the save's directory.
fn delete_file(c: &mut Cpu, phase: u64, name: u64) -> R<u64> {
    let args = [field(c, PATH_A), name, device(c)];
    start(c, phase, DELETE, args)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_slogin_mc_is_available(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u64(c, ra, Ok(slogin_mc_is_available()));
}

fn a_slogin_mc_calc_save_size_impl(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_calc_save_size_impl(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_mc_get_checksum_iface_impl(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        slogin_mc_get_checksum_iface_impl(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_slogin_mc_set_busy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    slogin_mc_set_busy();
    done_void(c, ra, Ok(()));
}

fn a_slogin_mc_get_data_offset_impl(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u64(c, ra, Ok(slogin_mc_get_data_offset_impl()));
}

fn a_slogin_mc_validate_icon_sys(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_validate_icon_sys(arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_crc32_table_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = crc32_table_entry(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_crc32_build_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crc32_build_table(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_crc32_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crc32_init(c, arg64(c, 0), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_crc32_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crc32_shutdown(c);
    done_u64(c, ra, r);
}

fn a_crc32_get_interface(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u64(c, ra, Ok(crc32_get_interface()));
}

fn a_slogin_store_get_cipher_iface(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u64(c, ra, Ok(slogin_store_get_cipher_iface()));
}

fn a_slogin_store_map_mc_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u64(c, ra, Ok(slogin_store_map_mc_error(arg64(c, 0))));
}

fn a_slogin_store_map_cipher_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u64(c, ra, Ok(slogin_store_map_cipher_error(arg64(c, 0))));
}

fn a_slogin_mc_create_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_create_step(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_slogin_mc_delete_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_delete_step(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_a8f8, a_slogin_mc_create_step, "SLoginMc_CreateStep"),
    (0x003f_ae50, a_slogin_mc_delete_step, "SLoginMc_DeleteStep"),
    (
        0x003f_b278,
        a_slogin_mc_is_available,
        "SLoginMc_IsAvailable",
    ),
    (
        0x003f_b280,
        a_slogin_mc_calc_save_size_impl,
        "SLoginMc_CalcSaveSizeImpl",
    ),
    (
        0x003f_b2c8,
        a_slogin_mc_get_checksum_iface_impl,
        "SLoginMc_GetChecksumIfaceImpl",
    ),
    (0x003f_b2f8, a_slogin_mc_set_busy, "SLoginMc_SetBusy"),
    (
        0x003f_b300,
        a_slogin_mc_get_data_offset_impl,
        "SLoginMc_GetDataOffsetImpl",
    ),
    (
        0x003f_b308,
        a_slogin_mc_validate_icon_sys,
        "SLoginMc_ValidateIconSys",
    ),
    (0x003f_b318, a_crc32_table_entry, "Crc32_TableEntry"),
    (0x003f_b358, a_crc32_build_table, "Crc32_BuildTable"),
    (0x003f_b3a0, a_crc32_init, "Crc32_Init"),
    (0x003f_b430, a_crc32_shutdown, "Crc32_Shutdown"),
    (0x003f_b5e8, a_crc32_get_interface, "Crc32_GetInterface"),
    (
        0x003f_b800,
        a_slogin_store_get_cipher_iface,
        "SLoginStore_GetCipherIface",
    ),
    (
        0x003f_b810,
        a_slogin_store_map_mc_error,
        "SLoginStore_MapMcError",
    ),
    (
        0x003f_b828,
        a_slogin_store_map_cipher_error,
        "SLoginStore_MapCipherError",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, fill};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `slogin_6`).
    const GATE: u32 = DATA + 0x28e0;
    const MAGIC: u32 = 0x5e21_001f;

    // Fixture data: DATA + 0x10000 .. 0x40000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10040;
    const JOURNAL: u32 = DATA + 0x30000;
    const ICON: u32 = DATA + 0x20000;
    const TABLE: u32 = DATA + 0x22000;
    const OUT_BYTES: u32 = DATA + 0x24000;
    const OUT_FILES: u32 = DATA + 0x24004;
    const OUT_IFACE: u32 = DATA + 0x24400;

    const J_ALLOC: u32 = 0x00;
    const J_FREE: u32 = 0x20;
    const J_BUILD: u32 = 0x40;

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn journal_args(c: &mut Cpu, at: u32) {
        for i in 0..4u32 {
            c.bus.write64(JOURNAL + at + 8 * i, c.g[A0 + i as usize][0]);
        }
    }

    /// The allocator fake: records `a0`..`a3` to the journal, answers the fixture word in
    /// `CFG`, and clobbers `a1`..`a3` as a caller-saved callee may (the old body passes no
    /// further argument lanes to `Crc32_BuildTable`).
    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s07::f_00266728__generated,
            );
        }
        journal_args(c, J_ALLOC);
        let v = c.bus.read64(CFG);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        answer(c, v);
    }

    /// The free fake: records `a0`..`a3` to the journal and answers 0.
    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s07::f_00266760__generated);
        }
        journal_args(c, J_FREE);
        answer(c, 0);
    }

    /// The `Crc32_BuildTable` fake used by the `Crc32_Init` boundary: records its full `a0`
    /// (the table pointer) to the journal and answers 0.
    fn fake_build_table(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_table),
                ssx3_ee::s15::f_003fb358__generated,
            );
        }
        journal_args(c, J_BUILD);
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266728),
            fake_alloc,
            prev_cell(fake_alloc),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266760),
            fake_free,
            prev_cell(fake_free),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FB358),
            fake_build_table,
            prev_cell(fake_build_table),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn common(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ salt ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
    }

    macro_rules! pair {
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

    // --- SLoginMc_IsAvailable. -----------------------------------------------------------------
    // Branches: none (always returns 1); the fixture varies the scrambled registers.

    pair!(
        old_is_available,
        new_is_available,
        ssx3_ee::s15::f_003fb278__generated,
        a_slogin_mc_is_available
    );

    #[test]
    fn slogin_mc_is_available_boundary() {
        fakes::boundary_mapped(
            old_is_available,
            new_is_available,
            8,
            &|c, seed| common(c, seed, 1, 0x003f_b278),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_CalcSaveSizeImpl. ------------------------------------------------------------
    // Branches: first payload whole KiB / with remainder / sign-bit values / wrap, and the same
    // four ways for the second payload; both output pointers written, with the high half of
    // `icon`, `bytes` and `files` varied so only the low address words are used.

    pair!(
        old_calc_save_size,
        new_calc_save_size,
        ssx3_ee::s15::f_003fb280__generated,
        a_slogin_mc_calc_save_size_impl
    );

    #[test]
    fn slogin_mc_calc_save_size_impl_boundary() {
        fakes::boundary_mapped(
            old_calc_save_size,
            new_calc_save_size,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 2 ^ 0x003f_b280u64, 0);
                c.pc = 0x003f_b280;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fill(c, &mut r, ICON, 0x400 / 4);
                let words = [
                    0u32,
                    1,
                    0x3ff,
                    0x400,
                    0x401,
                    0x800,
                    0x8000_0000,
                    0xffff_ffff,
                ];
                let first = words[(seed % 8) as usize];
                let second = words[((seed / 8) % 8) as usize];
                c.bus.write32(ICON + CALC_SAVE_SIZE_FIRST, first);
                c.bus.write32(ICON + CALC_SAVE_SIZE_SECOND, second);
                c.bus.write32(OUT_BYTES, 0xdead_beef);
                c.bus.write32(OUT_FILES, 0xdead_beef);
                let hi = if seed % 3 == 0 { 1u64 << 32 } else { 0 };
                c.g[A0][0] = sx(ICON) | hi;
                c.g[A1][0] = sx(OUT_BYTES) | hi;
                c.g[A2][0] = sx(OUT_FILES) | hi;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_GetChecksumIfaceImpl. --------------------------------------------------------
    // Branches: `out` null (no store), low pointer, high-word-plus-pointer, and high-word-only
    // nonzero (the whole 64-bit register test stores at the low address word 0); the forwarded
    // a1..a3 lanes are exercised with high words so the call log checks all four 64-bit lanes.
    // `Crc32_GetInterface` (the real generated leaf) answers the interface pointer, which is
    // both stored and returned.

    pair!(
        old_get_checksum,
        new_get_checksum,
        ssx3_ee::s15::f_003fb2c8__generated,
        a_slogin_mc_get_checksum_iface_impl
    );

    #[test]
    fn slogin_mc_get_checksum_iface_impl_boundary() {
        fakes::boundary(old_get_checksum, new_get_checksum, 40, &|c, seed| {
            common(c, seed, 3, 0x003f_b2c8);
            c.bus.write32(OUT_IFACE, 0x1111_1111);
            let (out, a1, a2, a3) = match seed % 5 {
                0 => (0u64, 0, 0, 0),
                1 => (sx(OUT_IFACE), 0, 0, 0),
                2 => ((1u64 << 32) | OUT_IFACE as u64, 0x55, 0, 0),
                3 => (
                    (0x1234u64 << 32) | OUT_IFACE as u64,
                    (0x77u64 << 32) | 1,
                    (0x88u64 << 32) | 2,
                    (0x99u64 << 32) | 3,
                ),
                _ => (1u64 << 32, 0, 0, 0),
            };
            c.g[A0][0] = out;
            c.g[A1][0] = a1;
            c.g[A2][0] = a2;
            c.g[A3][0] = a3;
        });
    }

    // --- SLoginMc_SetBusy. ---------------------------------------------------------------------
    // Branches: none (does nothing; the wrapper captures the untouched incoming v0).

    pair!(
        old_set_busy,
        new_set_busy,
        ssx3_ee::s15::f_003fb2f8__generated,
        a_slogin_mc_set_busy
    );

    #[test]
    fn slogin_mc_set_busy_boundary() {
        fakes::boundary_mapped(
            old_set_busy,
            new_set_busy,
            8,
            &|c, seed| common(c, seed, 4, 0x003f_b2f8),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_GetDataOffsetImpl. -----------------------------------------------------------
    // Branches: none (returns 0 in v0).

    pair!(
        old_get_data_offset,
        new_get_data_offset,
        ssx3_ee::s15::f_003fb300__generated,
        a_slogin_mc_get_data_offset_impl
    );

    #[test]
    fn slogin_mc_get_data_offset_impl_boundary() {
        fakes::boundary_mapped(
            old_get_data_offset,
            new_get_data_offset,
            8,
            &|c, seed| common(c, seed, 5, 0x003f_b300),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_ValidateIconSys. -------------------------------------------------------------
    // Branches: null icon pointer (returns 12) and nonzero pointers (returns 0), including
    // high-word-only and sign-bit-set registers so the whole 64-bit nonzero test is covered.

    pair!(
        old_validate_icon,
        new_validate_icon,
        ssx3_ee::s15::f_003fb308__generated,
        a_slogin_mc_validate_icon_sys
    );

    #[test]
    fn slogin_mc_validate_icon_sys_boundary() {
        fakes::boundary_mapped(
            old_validate_icon,
            new_validate_icon,
            16,
            &|c, seed| {
                common(c, seed, 6, 0x003f_b308);
                let icon = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => sx(0xffff_ffff) as u64,
                    3 => 1u64 << 32,
                    4 => 0x8000_0000u64 << 32,
                    5 => (1u64 << 32) | 0xffff_ffff,
                    6 => sx(ICON),
                    _ => (seed as u64) << 40,
                };
                c.g[A0][0] = icon;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Crc32_TableEntry. ---------------------------------------------------------------------
    // Branches: all eight loop steps with the low bit set and clear, the final exit, values
    // with high-bit/shift wrap and high-word noise (the upper register half is ignored by the
    // old body's 32-bit shifts); the event check is not reached at 60 Hz (next_event is far).

    pair!(
        old_table_entry,
        new_table_entry,
        ssx3_ee::s15::f_003fb318__generated,
        a_crc32_table_entry
    );

    #[test]
    fn crc32_table_entry_boundary() {
        fakes::boundary_mapped(
            old_table_entry,
            new_table_entry,
            32,
            &|c, seed| {
                common(c, seed, 7, 0x003f_b318);
                let low: u32 = match seed % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x0f,
                    5 => 0xff,
                    6 => 0x100,
                    7 => 0x8000_0000,
                    8 => 0xffff_ffff,
                    _ => 0x1234_5678u32.wrapping_mul(seed | 1),
                };
                let high = if seed % 3 == 0 {
                    (seed as u64) << 32
                } else {
                    0
                };
                c.g[A0][0] = high | low as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Crc32_BuildTable. ---------------------------------------------------------------------
    // Branches: the 256-entry loop, each call passing the counter in a0 (and the table pointer
    // stored through `sw`), plus the exit whose `< 0x100` comparison leaves 0 in v0. The event
    // check at the back edge is not reached at 60 Hz.

    pair!(
        old_build_table,
        new_build_table,
        ssx3_ee::s15::f_003fb358__generated,
        a_crc32_build_table
    );

    #[test]
    fn crc32_build_table_boundary() {
        fakes::boundary(old_build_table, new_build_table, 8, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 8 ^ 0x003f_b358u64, 0);
            c.pc = 0x003f_b358;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            fill(c, &mut r, TABLE, CRC32_TABLE_ENTRIES);
            let table = TABLE + 4 * (seed % 2);
            c.g[A0][0] = if seed % 2 == 0 {
                sx(table)
            } else {
                (0x1234_0000u64 << 32) | table as u64
            };
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- Crc32_Init. ---------------------------------------------------------------------------
    // Branches: already initialised (table pointer nonzero -> 5, no calls/writes), allocation
    // failure (allocator answers 0 -> state table cleared, 1), and success (table pointer and
    // heap stored, `Crc32_BuildTable` called with the full 64-bit table pointer, words +4/+8/+c
    // set, 0). The `a3` passthrough lane to the allocator and a pointer with a nonzero high
    // word are journaled. Event checks are not reached.

    pair!(
        old_crc32_init,
        new_crc32_init,
        ssx3_ee::s15::f_003fb3a0__generated,
        a_crc32_init
    );

    #[test]
    fn crc32_init_boundary() {
        fakes::boundary(old_crc32_init, new_crc32_init, 48, &|c, seed| {
            common(c, seed, 9, 0x003f_b3a0);
            arm(c);
            let class = seed % 3;
            c.bus.write32(
                CRC32_STATE + CRC32_STATE_TABLE,
                if class == 0 { 1 } else { 0 },
            );
            c.bus.write32(CRC32_STATE + CRC32_STATE_WORD_4, 0xdead_0004);
            c.bus.write32(CRC32_STATE + CRC32_STATE_WORD_8, 0xdead_0008);
            c.bus.write32(CRC32_STATE + CRC32_STATE_WORD_C, 0xdead_000c);
            c.bus.write32(CRC32_STATE + CRC32_STATE_HEAP, 0xdead_0010);
            let answer = if class == 1 {
                0
            } else if (seed / 3) % 2 == 0 {
                TABLE as u64
            } else {
                (0x1234_0000u64 << 32) | TABLE as u64
            };
            c.bus.write64(CFG, answer);
            let heap = if (seed / 3) % 2 == 0 {
                (DATA + 0x26000) as u64
            } else {
                (0x5678_0000u64 << 32) | (DATA + 0x26000) as u64
            };
            let a3 = if seed % 2 == 0 {
                0
            } else {
                (0x55u64 << 32) | 0x5a5a_5a5a
            };
            c.g[A0][0] = heap;
            c.g[A3][0] = a3;
        });
    }

    // --- Crc32_Shutdown. -----------------------------------------------------------------------
    // Branches: not initialised (table pointer 0 -> 6, no call), and initialised (allocator
    // free called with the sign-extended heap and table words and constants 0x400/4, table
    // pointer cleared, 0). Heap/table words include sign-bit values.

    pair!(
        old_crc32_shutdown,
        new_crc32_shutdown,
        ssx3_ee::s15::f_003fb430__generated,
        a_crc32_shutdown
    );

    #[test]
    fn crc32_shutdown_boundary() {
        fakes::boundary(old_crc32_shutdown, new_crc32_shutdown, 32, &|c, seed| {
            common(c, seed, 10, 0x003f_b430);
            arm(c);
            let words = [1u32, 0x8000_0000, 0xffff_ffff, 0x1234_5678];
            let running = seed % 2 == 0;
            let table = if running {
                words[((seed / 2) % 4) as usize]
            } else {
                0
            };
            let heap = words[((seed / 3 + 1) % 4) as usize];
            c.bus.write32(CRC32_STATE + CRC32_STATE_TABLE, table);
            c.bus.write32(CRC32_STATE + CRC32_STATE_WORD_4, 0xaaaa_0004);
            c.bus.write32(CRC32_STATE + CRC32_STATE_WORD_8, 0xaaaa_0008);
            c.bus.write32(CRC32_STATE + CRC32_STATE_WORD_C, 0xaaaa_000c);
            c.bus.write32(CRC32_STATE + CRC32_STATE_HEAP, heap);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- Crc32_GetInterface. -------------------------------------------------------------------
    // Branches: none (returns 0x497508 in v0).

    pair!(
        old_crc32_get_interface,
        new_crc32_get_interface,
        ssx3_ee::s15::f_003fb5e8__generated,
        a_crc32_get_interface
    );

    #[test]
    fn crc32_get_interface_boundary() {
        fakes::boundary_mapped(
            old_crc32_get_interface,
            new_crc32_get_interface,
            8,
            &|c, seed| common(c, seed, 11, 0x003f_b5e8),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginStore_GetCipherIface. -----------------------------------------------------------
    // Branches: none (returns 0x497528 in v0).

    pair!(
        old_get_cipher_iface,
        new_get_cipher_iface,
        ssx3_ee::s15::f_003fb800__generated,
        a_slogin_store_get_cipher_iface
    );

    #[test]
    fn slogin_store_get_cipher_iface_boundary() {
        fakes::boundary_mapped(
            old_get_cipher_iface,
            new_get_cipher_iface,
            8,
            &|c, seed| common(c, seed, 12, 0x003f_b800),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginStore_MapMcError. ---------------------------------------------------------------
    // Branches: zero error (0) and nonzero errors including low-word wrap past 0x7fffffff
    // (sign-extended result) and high-word-only values (the whole 64-bit register is tested).

    pair!(
        old_map_mc_error,
        new_map_mc_error,
        ssx3_ee::s15::f_003fb810__generated,
        a_slogin_store_map_mc_error
    );

    #[test]
    fn slogin_store_map_mc_error_boundary() {
        fakes::boundary_mapped(
            old_map_mc_error,
            new_map_mc_error,
            32,
            &|c, seed| {
                common(c, seed, 13, 0x003f_b810);
                let error = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => sx(0xffff_ffff) as u64,
                    3 => sx(0x8000_0000) as u64,
                    4 => 1u64 << 32,
                    5 => (1u64 << 32) | 1,
                    6 => sx(0x7fff_ffc0u32) as u64,
                    _ => (seed as u64) << 36 | (seed as u64) * 0x0101_0101,
                };
                c.g[A0][0] = error;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginStore_MapCipherError. -----------------------------------------------------------
    // Branches: same as MapMcError with base 200 (`+0xc8`).

    pair!(
        old_map_cipher_error,
        new_map_cipher_error,
        ssx3_ee::s15::f_003fb828__generated,
        a_slogin_store_map_cipher_error
    );

    #[test]
    fn slogin_store_map_cipher_error_boundary() {
        fakes::boundary_mapped(
            old_map_cipher_error,
            new_map_cipher_error,
            32,
            &|c, seed| {
                common(c, seed, 14, 0x003f_b828);
                let error = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => sx(0xffff_ffff) as u64,
                    3 => sx(0x8000_0000) as u64,
                    4 => 1u64 << 32,
                    5 => (1u64 << 32) | 1,
                    6 => sx(0x7fff_ff38u32) as u64,
                    _ => (seed as u64) << 36 | (seed as u64) * 0x0101_0101,
                };
                c.g[A0][0] = error;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }
}

#[cfg(all(test, feature = "ee-reference"))]
mod step_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::login_fakes::*;
    use crate::slogin_3::step_tests::{ANSWERS, step};
    use crate::ssx3_ee::s14;

    const NEXT: u32 = 0x003f_85c0;
    const SET_ERROR: u32 = 0x003f_86f0;
    const ABORT_AT_FLUSH: u32 = 0x003f_8720;
    const ABORT_AT_CLOSE: u32 = 0x003f_8768;
    const ABORT_AT_FINISH: u32 = 0x003f_87b0;
    const FILE_PATHS: u32 = 0x003f_a818;
    const INFO: u32 = DRIVER_CALL + GET_INFO;
    const FIND: u32 = DRIVER_CALL + FIND_DIR;
    const FREE: u32 = DRIVER_CALL + GET_FREE;
    const ENTRIES: u32 = DRIVER_CALL + GET_ENTRIES;
    const OPENS: u32 = DRIVER_CALL + OPEN;
    const CLOSES: u32 = DRIVER_CALL + CLOSE;
    const MAKES: u32 = DRIVER_CALL + MAKE_DIR;
    const DELETES: u32 = DRIVER_CALL + DELETE;
    const DELETES_DIR: u32 = DRIVER_CALL + DELETE_DIR;
    const WRITES: u32 = DRIVER_CALL + WRITE;
    const FLUSHES: u32 = DRIVER_CALL + FLUSH;
    const FINISHES: u32 = DRIVER_CALL + FINISH;
    const NAMES: u32 = DRIVER_CALL + GET_FOUND_NAME;

    /// Calls the step for `phase` in one of `modes`, or, past `PHASES`, with bad arguments.
    fn scenario(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32, modes: [u32; 2]) {
        const PHASES: u32 = 0x1d;
        let phase = seed % PHASES;
        let phase = if phase == 0x1c { 0xffff_ffff } else { phase };
        let turn = seed / PHASES;
        step(c, r, s, phase, modes[turn as usize % 2], turn / 2);
        // The space that the save needs: less than there is, just as much, more.
        let free = c.bus.read32(SPARE + 0x10);
        for limit in [0x420, 0x424] {
            let needed = [0, free, free.wrapping_add(1)][turn as usize / 2 % 3];
            c.bus.write32(DRIVER + limit, needed);
        }
        match seed {
            0 => c.g[A1][0] = 0,
            PHASES => c.g[A2][0] = 0,
            _ if phase == 0 => c.bus.write32(REQUEST, turn / 2),
            _ => {}
        }
    }

    fn create_step(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        scenario(c, r, s, seed, [1, 4]);
    }

    fn delete_step(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        scenario(c, r, s, seed, [2, 5]);
    }

    const TURNS: u32 = 4 * ANSWERS;

    #[test]
    fn slogin_mc_create_step_boundary() {
        check(Row {
            entry: 0x003f_a8f8,
            old: s14::f_003fa8f8__generated,
            table: TYPED,
            seeds: 0x1d * TURNS,
            fixture: create_step,
            exits: &[
                (&[], Some(0x12)),
                (&[], Some(0xa)),
                (&[], Some(3)),
                (&[FIND], Some(0)),
                (&[NEXT, INFO], Some(0)),
                (&[NEXT, GET_ERROR], None),
                (&[FREE], Some(0)),
                (&[SET_ERROR, FINISHES], Some(0)),
                (&[ENTRIES], Some(0)),
                (&[FILE_PATHS, MAKES], Some(0)),
                (&[OPENS], Some(0)),
                (&[WRITES], Some(0)),
                (&[FLUSHES], Some(0)),
                (&[CLOSES], Some(0)),
                (&[FINISHES], Some(0)),
                (&[SET_ERROR, ABORT_AT_FLUSH], None),
                (&[SET_ERROR, ABORT_AT_CLOSE], None),
                (&[SET_ERROR, ABORT_AT_FINISH], None),
                (&[GET_ERROR], Some(0)),
                (&[GET_ERROR, NEXT, INFO], Some(0)),
                (&[GET_ERROR, NEXT, GET_ERROR], None),
            ],
        });
    }

    #[test]
    fn slogin_mc_delete_step_boundary() {
        check(Row {
            entry: 0x003f_ae50,
            old: s14::f_003fae50__generated,
            table: TYPED,
            seeds: 0x1d * TURNS,
            fixture: delete_step,
            exits: &[
                (&[], Some(0x12)),
                (&[], Some(0xa)),
                (&[SET_ERROR], Some(3)),
                (&[SET_ERROR, FIND], Some(0)),
                (&[SET_ERROR, NEXT, INFO], Some(0)),
                (&[SET_ERROR, NEXT, GET_ERROR], None),
                (&[SET_ERROR, ABORT_AT_FINISH], None),
                (&[NAMES, DELETES], Some(0)),
                (&[DELETES], Some(0)),
                (&[GET_ERROR, SET_ERROR, DELETES], Some(0)),
                (&[GET_ERROR, DELETES], Some(0)),
                (&[GET_ERROR, SET_ERROR, ABORT_AT_FINISH], None),
                (&[GET_ERROR, ABORT_AT_FINISH], None),
                (&[GET_ERROR, SET_ERROR, DELETES_DIR], Some(0)),
                (&[GET_ERROR, SET_ERROR, FINISHES], Some(0)),
                (&[GET_ERROR, FINISHES], Some(0)),
                (&[GET_ERROR], Some(0)),
                (&[GET_ERROR, NEXT, INFO], Some(0)),
                (&[GET_ERROR, NEXT, GET_ERROR], None),
            ],
        });
    }
}
