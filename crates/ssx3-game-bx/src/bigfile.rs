//! `bigfile` (BX library), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-bigfile-1`): the `cBigFile` / `cBlockMan` constructors, the align helper and the
//! EA BIG archive accessors.
//!
//! The `cBigFile` object (`field_0x0` handle at `+0`, `field_0x4` mounted/data word at `+4`), the
//! `cBlockMan` block size at `+0x10` (and its four cleared link words), and the gp-relative saved
//! memory class (`gp - 0x278`) stay in guest RAM at their real addresses and layouts, reached
//! through the named offsets below. Calls into code that is still register-level stay `call_full`
//! calls by address with whole 64-bit argument lanes (same-unit calls included), so the call logs
//! match the generated bodies'. Whole 64-bit comparisons (header type against 1, header size
//! signed checks, pointer null checks, mount status, unmount result) are kept at 64 bits; the
//! block-size division and multiply reproduce the PS2 `div`/`mult` hardware special cases, and
//! `BlockMan_AlignSize` returns the sign-extended low word of the signed product.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back by the body; the old register-level bodies stay in `ssx3-game`):
//!
//! - `BigFile_GetFooterVersion` (0x003e2740): its `0x20`-byte frame holds the 4-byte version
//!   out-word at `frame+0x00..frame+0x03`, zeroed then passed as `a1` to legacy
//!   `BigFile_GetFooter` (0x003e2610, returning to 0x003e2758) and read back by `lw(sp)`. Exact
//!   frontier: `frame+0x00..frame+0x03`.
//! - `BigFile_GetEntryOffset` (0x003e2d00): its `0x20`-byte frame holds the 4-byte offset
//!   out-word at `frame+0x00..frame+0x03`, zeroed then passed as `a3` to legacy
//!   `BigFile_FindEntry` (0x003e2ce0, returning to 0x003e2d20) and read back. Exact frontier:
//!   `frame+0x00..frame+0x03`.
//! - `BigFile_GetEntryOffset_2` (0x003e2d30): the same 4-byte out-word passed as `a3` to legacy
//!   `EAFile_BigFindEntry` (0x003e2768, returning to 0x003e2d50) and read back. Exact frontier:
//!   `frame+0x00..frame+0x03`.
//! - `BigFile_GetEntryDataByIndex` (0x003e2d60): its `0x30`-byte frame holds the 4-byte offset
//!   out-word at `frame+0x00..frame+0x03`, passed as `a3` to legacy `BigFile_FindEntry`
//!   (0x003e2ce0, returning to 0x003e2d84) and read back for the base addition. Exact frontier:
//!   `frame+0x00..frame+0x03`.
//! - `BigFile_GetEntryDataByIndex_2` (0x003e2da8): the same 4-byte out-word passed as `a3` to
//!   legacy `EAFile_BigFindEntry` (0x003e2768, returning to 0x003e2dcc) and read back. Exact
//!   frontier: `frame+0x00..frame+0x03`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and the incidental `v0`/`v1`/LO/HI register
//! leftovers where the old body leaves them (the returned values are preserved explicitly).
//! Events: `BigFile_GetEntryDataList` keeps the old loop back-edge event check; native code
//! charges no cycles so the 60 Hz boundary fixture never makes an event due. Floats: none.
//! Kernel services: none.

use crate::abi::{arg, arg64, div, mult, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BIG_FILE_GET_TYPE: u32 = 0x003e_2500;
const BIG_FILE_GET_HEADER_SIZE: u32 = 0x003e_2580;
const EA_FILE_BIG_FIND_ENTRY: u32 = 0x003e_2768;
const BIG_FILE_FIND_ENTRY: u32 = 0x003e_2ce0;
const BIG_FILE_GET_ENTRY_OFFSET: u32 = 0x003e_2d00;
const BIG_FILE_GET_ENTRY_OFFSET_2: u32 = 0x003e_2d30;
const BIG_FILE_GET_ENTRY_DATA: u32 = 0x003e_2df0;
const STRCHR: u32 = 0x0041_6404;
const STRCPY: u32 = 0x0041_66f4;
const BIG_FILE_MOUNT: u32 = 0x0031_6978;
const BIG_FILE_UNMOUNT: u32 = 0x0031_6930;
const DPD_DELETE: u32 = 0x0031_7e50;
const EA_FILE_MOUNT_BIG: u32 = 0x003d_ed50;
const EA_FILE_UNMOUNT_BIG: u32 = 0x003d_edc0;
const EA_FILE_EXISTS: u32 = 0x003d_ee18;

// --- Guest data, fields and constants. ---------------------------------------------------------

/// `cBigFile`: `field_0x0` handle and `field_0x4` mounted/data word.
const BIGFILE_HANDLE: u32 = 0x00;
const BIGFILE_MOUNTED: u32 = 0x04;

/// `cBlockMan`: free-list/link words cleared by the constructor and the block granularity at
/// `+0x10` (default `0x10`).
const BLOCKMAN_FREE_00: u32 = 0x00;
const BLOCKMAN_FREE_04: u32 = 0x04;
const BLOCKMAN_FREE_08: u32 = 0x08;
const BLOCKMAN_FREE_0C: u32 = 0x0c;
const BLOCKMAN_BLOCK_SIZE: u32 = 0x10;
const BLOCKMAN_DEFAULT_SIZE: u32 = 0x10;

/// `BigFile_Mount`'s saved memory class at `gp - 0x278` (`D_004A2E78`).
const GP_SAVED_MEMCLASS: u32 = 0x278;

/// Loop back-edge head of `BigFile_GetEntryDataList`'s comma walk.
const LIST_LOOP_HEAD: u32 = 0x003e_2e80;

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

#[inline]
fn is_ascii_upper(b: u8) -> bool {
    (b'A'..=b'Z').contains(&b)
}

#[inline]
fn is_ascii_lower(b: u8) -> bool {
    (b'a'..=b'z').contains(&b)
}

#[inline]
fn is_ascii_digit(b: u8) -> bool {
    (b'0'..=b'9').contains(&b)
}

// --- BigFile_ctor (0x316898). ------------------------------------------------------------------

/// `BigFile* BigFile_ctor(BigFile* self)` (0x316898): mark empty with handle and mounted word
/// both `-1`/`0`, and return the whole incoming `self`.
pub fn big_file_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(BIGFILE_MOUNTED), 0);
    c.sw(this.wrapping_add(BIGFILE_HANDLE), 0xffff_ffff);
    this_full
}

// --- BlockMan_ctor (0x316a00). -----------------------------------------------------------------

/// `BlockMan* BlockMan_ctor(BlockMan* self)` (0x316a00): clear the four link words, set the
/// block size to 16, and return the whole incoming `self`.
pub fn block_man_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(BLOCKMAN_FREE_00), 0);
    c.sw(
        this.wrapping_add(BLOCKMAN_BLOCK_SIZE),
        BLOCKMAN_DEFAULT_SIZE as u64,
    );
    c.sw(this.wrapping_add(BLOCKMAN_FREE_04), 0);
    c.sw(this.wrapping_add(BLOCKMAN_FREE_08), 0);
    c.sw(this.wrapping_add(BLOCKMAN_FREE_0C), 0);
    this_full
}

// --- BlockMan_AlignSize (0x316a20). ------------------------------------------------------------

/// `int BlockMan_AlignSize(BlockMan* self, int size)` (0x316a20): `align * ((size + align - 1) /
/// align)` with the block granularity at `+0x10`, using the PS2 signed `div`/`mult` special
/// cases and returning the sign-extended low word.
pub fn block_man_align_size(c: &mut Cpu, this: u32, size: u32) -> u32 {
    let align = c.lw(this.wrapping_add(BLOCKMAN_BLOCK_SIZE)) as u32;
    let dividend = size.wrapping_add(align).wrapping_sub(1);
    let (q, _) = div(c, dividend, align);
    mult(c, align, q)
}

// --- BigFile_GetHeaderSize (0x3e2580). ---------------------------------------------------------

/// `int BigFile_GetHeaderSize(BigFile* base)` (0x3e2580): type 1 (`0xC0FB`) headers encode the
/// size as bytes 2-3 plus 4; types 2 and 3 (`BIGF`/`BIG0`) carry a big-endian word at `+0xc`;
/// anything else (including a type word with nonzero high bits) is 0.
pub fn big_file_get_header_size(c: &mut Cpu, base_full: u64) -> R<u32> {
    let base = base_full as u32;
    let ty = call_full(c, BIG_FILE_GET_TYPE, [base_full, 0, 0, 0, 0, 0, 0, 0])?;
    if ty == 1 {
        let hi = c.lbu(base.wrapping_add(2)) as u32;
        let lo = c.lbu(base.wrapping_add(3)) as u32;
        return Ok(((hi << 8) | lo).wrapping_add(4));
    }
    if (ty as i64) <= 0 || (ty as i64) >= 4 {
        return Ok(0);
    }
    let b0 = c.lbu(base.wrapping_add(0xc)) as u32;
    let b1 = c.lbu(base.wrapping_add(0xd)) as u32;
    let b2 = c.lbu(base.wrapping_add(0xe)) as u32;
    let b3 = c.lbu(base.wrapping_add(0xf)) as u32;
    Ok((b0 << 24) | (b1 << 16) | (b2 << 8) | b3)
}

// --- BigFile_GetFooter (0x3e2610). -------------------------------------------------------------

/// `int BigFile_GetFooter(void* base, int* num, int* tag)` (0x3e2610): recognise the 8-byte footer
/// before the header end: a letter and three digits at `headerEnd-8`, and a big-endian tag word
/// at `headerEnd-4`. Returns 8 and fills `num`/`tag` (whole 64-bit null checks, low word stored)
/// when present, 0 otherwise.
pub fn big_file_get_footer(c: &mut Cpu, base_full: u64, num: u64, tag: u64) -> R<u32> {
    let base = base_full as u32;
    let header_size = call_full(
        c,
        BIG_FILE_GET_HEADER_SIZE,
        [base_full, 0, 0, 0, 0, 0, 0, 0],
    )? as u32;
    let end = base.wrapping_add(header_size);
    let ptr = end.wrapping_sub(8);
    let first = c.lbu(ptr) as u8;
    if !(is_ascii_upper(first) || is_ascii_lower(first)) {
        return Ok(0);
    }
    let d1 = c.lbu(ptr.wrapping_add(1)) as u8;
    let d2 = c.lbu(ptr.wrapping_add(2)) as u8;
    let d3 = c.lbu(ptr.wrapping_add(3)) as u8;
    if !(is_ascii_digit(d1) && is_ascii_digit(d2) && is_ascii_digit(d3)) {
        return Ok(0);
    }
    if num != 0 {
        let version = (d1 as u32 - 0x30) * 100 + (d2 as u32 - 0x30) * 10 + (d3 as u32 - 0x30);
        c.sw(num as u32, version as u64);
    }
    if tag != 0 {
        let tptr = end.wrapping_sub(4);
        let b0 = c.lbu(tptr) as u32;
        let b1 = c.lbu(tptr.wrapping_add(1)) as u32;
        let b2 = c.lbu(tptr.wrapping_add(2)) as u32;
        let b3 = c.lbu(tptr.wrapping_add(3)) as u32;
        let word = (b0 << 24) | (b1 << 16) | (b2 << 8) | b3;
        c.sw(tag as u32, word as u64);
    }
    Ok(8)
}

// --- BigFile_FindEntry (0x3e2ce0). -------------------------------------------------------------

/// `char* BigFile_FindEntry(big, name, index, out_offset, out_size)` (0x3e2ce0): forward all
/// five whole argument lanes to `EAFile_BigFindEntry` and return its whole `v0`.
pub fn big_file_find_entry(
    c: &mut Cpu,
    base_full: u64,
    name_full: u64,
    index_full: u64,
    out1_full: u64,
    out2_full: u64,
) -> R<u64> {
    call_full(
        c,
        EA_FILE_BIG_FIND_ENTRY,
        [
            base_full, name_full, index_full, out1_full, out2_full, 0, 0, 0,
        ],
    )
}

// --- BigFile_GetEntryData (0x3e2df0). ----------------------------------------------------------

/// `u32 BigFile_GetEntryData(header, name)` (0x3e2df0): entry address through the offset helper,
/// or 0 when the whole 64-bit offset result is zero.
pub fn big_file_get_entry_data(c: &mut Cpu, base_full: u64, name_full: u64) -> R<u32> {
    let base = base_full as u32;
    let offset = call_full(
        c,
        BIG_FILE_GET_ENTRY_OFFSET,
        [base_full, name_full, 0, 0, 0, 0, 0, 0],
    )?;
    if offset == 0 {
        return Ok(0);
    }
    Ok(base.wrapping_add(offset as u32))
}

// --- BigFile_GetEntryData_2 (0x3e2e20). --------------------------------------------------------

/// `u32 BigFile_GetEntryData_2(header, name)` (0x3e2e20): the same through the second offset
/// helper.
pub fn big_file_get_entry_data_2(c: &mut Cpu, base_full: u64, name_full: u64) -> R<u32> {
    let base = base_full as u32;
    let offset = call_full(
        c,
        BIG_FILE_GET_ENTRY_OFFSET_2,
        [base_full, name_full, 0, 0, 0, 0, 0, 0],
    )?;
    if offset == 0 {
        return Ok(0);
    }
    Ok(base.wrapping_add(offset as u32))
}

// --- BigFile_GetEntryDataList (0x3e2e50). ------------------------------------------------------

/// `void BigFile_GetEntryDataList(header, names, out)` (0x3e2e50): walk the writable
/// comma-separated namespace, cutting each comma for the lookup and restoring it afterwards, and
/// store each whole `v0` (low word) from `BigFile_GetEntryData`. Leaves the last callee's `v0`.
pub fn big_file_get_entry_data_list(
    c: &mut Cpu,
    base_full: u64,
    names_full: u64,
    out_full: u64,
) -> R<()> {
    let mut name = names_full;
    let mut out = out_full;
    loop {
        let comma = call_full(c, STRCHR, [name, 0x2c, 0, 0, 0, 0, 0, 0])?;
        if comma != 0 {
            c.sb(comma as u32, 0);
        }
        let value = call_full(
            c,
            BIG_FILE_GET_ENTRY_DATA,
            [base_full, name, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(out as u32, value);
        let done = comma == 0;
        out = sx((out as u32).wrapping_add(4)) as u64;
        if done {
            break;
        }
        c.sb(comma as u32, 0x2c);
        name = sx((comma as u32).wrapping_add(1)) as u64;
        if name != 0 {
            if event_due(c) {
                deliver_event_here(c, LIST_LOOP_HEAD);
            }
            continue;
        }
        break;
    }
    Ok(())
}

// --- BigFile_GetEntryCount (0x3e2ee0). ---------------------------------------------------------

/// `int BigFile_GetEntryCount(header)` (0x3e2ee0): type 1 count is the big-endian halfword at
/// `+4`; types 2 and 3 use the big-endian word at `+8`; anything else is 0. The type word is
/// compared at 64 bits (== 1 then signed `<= 0` / `< 4`).
pub fn big_file_get_entry_count(c: &mut Cpu, base_full: u64) -> R<u32> {
    let base = base_full as u32;
    let ty = call_full(c, BIG_FILE_GET_TYPE, [base_full, 0, 0, 0, 0, 0, 0, 0])?;
    if ty == 1 {
        let hi = c.lbu(base.wrapping_add(4)) as u32;
        let lo = c.lbu(base.wrapping_add(5)) as u32;
        return Ok((hi << 8) | lo);
    }
    if (ty as i64) <= 0 || (ty as i64) >= 4 {
        return Ok(0);
    }
    let b0 = c.lbu(base.wrapping_add(8)) as u32;
    let b1 = c.lbu(base.wrapping_add(9)) as u32;
    let b2 = c.lbu(base.wrapping_add(10)) as u32;
    let b3 = c.lbu(base.wrapping_add(11)) as u32;
    Ok((b0 << 24) | (b1 << 16) | (b2 << 8) | b3)
}

// --- BigFile_GetEntryName (0x3e2f70). ----------------------------------------------------------

/// `char* BigFile_GetEntryName(header, index, dst)` (0x3e2f70): look up `index` through
/// `BigFile_FindEntry`; a miss clears `dst[0]` and returns 0, a hit copies the returned whole
/// entry pointer name to `dst` and returns the whole `dst` pointer.
pub fn big_file_get_entry_name(
    c: &mut Cpu,
    base_full: u64,
    index_full: u64,
    dst_full: u64,
) -> R<u64> {
    let entry = call_full(
        c,
        BIG_FILE_FIND_ENTRY,
        [base_full, 0, index_full, 0, 0, 0, 0, 0],
    )?;
    if entry == 0 {
        c.sb(dst_full as u32, 0);
        return Ok(0);
    }
    call_full(c, STRCPY, [dst_full, entry, 0, 0, 0, 0, 0, 0])?;
    Ok(dst_full)
}

// --- BigFile_GetEntryName_2 (0x3e2fc8). --------------------------------------------------------

/// `char* BigFile_GetEntryName_2(header, index, dst)` (0x3e2fc8): the same through
/// `EAFile_BigFindEntry`.
pub fn big_file_get_entry_name_2(
    c: &mut Cpu,
    base_full: u64,
    index_full: u64,
    dst_full: u64,
) -> R<u64> {
    let entry = call_full(
        c,
        EA_FILE_BIG_FIND_ENTRY,
        [base_full, 0, index_full, 0, 0, 0, 0, 0],
    )?;
    if entry == 0 {
        c.sb(dst_full as u32, 0);
        return Ok(0);
    }
    call_full(c, STRCPY, [dst_full, entry, 0, 0, 0, 0, 0, 0])?;
    Ok(dst_full)
}

// --- BigFile_ctor_2 (0x3168b0). ----------------------------------------------------------------

/// `BigFile* BigFile_ctor_2(BigFile* self)` (0x3168b0): initialize the empty file object (handle
/// `-1`, mounted word 0), call `BigFile_Mount` with the whole incoming `self`, `path` and
/// `memclass` lanes, and return the whole incoming `self`.
pub fn big_file_ctor_2(c: &mut Cpu, this_full: u64, path_full: u64, memclass_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(BIGFILE_MOUNTED), 0);
    c.sw(this.wrapping_add(BIGFILE_HANDLE), 0xffff_ffff);
    let _ = call_full(
        c,
        BIG_FILE_MOUNT,
        [this_full, path_full, memclass_full, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- BigFile_dtor (0x3168e8). ------------------------------------------------------------------

/// `void BigFile_dtor(BigFile* self, int free)` (0x3168e8): unmount with the whole incoming
/// `self`, then delete the object with the whole incoming `self` when bit 0 of the whole `free`
/// word is set. Leaves the last callee's `v0`.
pub fn big_file_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let _ = call_full(c, BIG_FILE_UNMOUNT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if (flags_full & 1) != 0 {
        let _ = call_full(c, DPD_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- BigFile_Unmount (0x316930). ---------------------------------------------------------------

/// `int BigFile_Unmount(BigFile* self)` (0x316930): when the mounted word at `+4` is nonzero call
/// `EAFile_UnmountBig(handle, 0x64)` with the sign-extended handle and report whether the whole
/// 64-bit result is nonzero; otherwise report 1. Always clears the mounted word.
pub fn big_file_unmount(c: &mut Cpu, this: u32) -> R<u64> {
    let mounted = c.lw(this.wrapping_add(BIGFILE_MOUNTED));
    let result;
    if mounted != 0 {
        let handle = c.lw(this.wrapping_add(BIGFILE_HANDLE));
        let v0 = call_full(c, EA_FILE_UNMOUNT_BIG, [handle, 0x64, 0, 0, 0, 0, 0, 0])?;
        result = (v0 != 0) as u64;
    } else {
        result = 1;
    }
    c.sw(this.wrapping_add(BIGFILE_MOUNTED), 0);
    Ok(result)
}

// --- BigFile_Mount (0x316978). -----------------------------------------------------------------

/// `int BigFile_Mount(BigFile* self, path, memclass)` (0x316978): when `EAFile_Exists(path,
/// 0x64)` returns nonzero, save the global memory class at `gp - 0x278`, store the whole low
/// word of `memclass`, call `EAFile_MountBig(path, memclass, 0x64, self)` with all four whole
/// lanes, set the mounted word when it reports nonzero, restore the saved word and return the
/// mounted word (sign-extended); a missing file returns 0 without touching either word.
pub fn big_file_mount(c: &mut Cpu, this_full: u64, path_full: u64, memclass_full: u64) -> R<u32> {
    let this = this_full as u32;
    let exists = call_full(c, EA_FILE_EXISTS, [path_full, 0x64, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    let saved = c.lw(gp.wrapping_sub(GP_SAVED_MEMCLASS));
    if exists == 0 {
        return Ok(0);
    }
    c.sw(gp.wrapping_sub(GP_SAVED_MEMCLASS), memclass_full);
    let mounted = call_full(
        c,
        EA_FILE_MOUNT_BIG,
        [path_full, memclass_full, 0x64, this_full, 0, 0, 0, 0],
    )?;
    if mounted != 0 {
        c.sw(this.wrapping_add(BIGFILE_MOUNTED), 1);
    }
    c.sw(gp.wrapping_sub(GP_SAVED_MEMCLASS), saved);
    Ok(c.lw(this.wrapping_add(BIGFILE_MOUNTED)) as u32)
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_big_file_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = big_file_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_block_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = block_man_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_block_man_align_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = block_man_align_size(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, Ok(r));
}

fn a_big_file_get_header_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_get_header_size(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_big_file_get_footer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_get_footer(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_big_file_find_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_find_entry(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_big_file_get_entry_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_get_entry_data(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_big_file_get_entry_data_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_get_entry_data_2(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_big_file_get_entry_data_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_get_entry_data_list(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_big_file_get_entry_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_get_entry_count(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_big_file_get_entry_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_get_entry_name(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_big_file_get_entry_name_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_get_entry_name_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_big_file_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_big_file_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_big_file_unmount(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_unmount(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_big_file_mount(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = big_file_mount(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `BigFile_GetFooterVersion` (0x003e_2740), `BigFile_GetEntryOffset` (0x003e_2d00),
/// `BigFile_GetEntryOffset_2` (0x003e_2d30), `BigFile_GetEntryDataByIndex` (0x003e_2d60) and
/// `BigFile_GetEntryDataByIndex_2` (0x003e_2da8) are held out under Rule 4 (legacy callee-written
/// private stack out-words read back by the body; see the module header); their old bodies stay
/// installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_6898, a_big_file_ctor, "BigFile_ctor"),
    (0x0031_6a00, a_block_man_ctor, "BlockMan_ctor"),
    (0x0031_6a20, a_block_man_align_size, "BlockMan_AlignSize"),
    (
        0x003e_2580,
        a_big_file_get_header_size,
        "BigFile_GetHeaderSize",
    ),
    (0x003e_2610, a_big_file_get_footer, "BigFile_GetFooter"),
    (0x003e_2ce0, a_big_file_find_entry, "BigFile_FindEntry"),
    (
        0x003e_2df0,
        a_big_file_get_entry_data,
        "BigFile_GetEntryData",
    ),
    (
        0x003e_2e20,
        a_big_file_get_entry_data_2,
        "BigFile_GetEntryData_2",
    ),
    (
        0x003e_2e50,
        a_big_file_get_entry_data_list,
        "BigFile_GetEntryDataList",
    ),
    (
        0x003e_2ee0,
        a_big_file_get_entry_count,
        "BigFile_GetEntryCount",
    ),
    (
        0x003e_2f70,
        a_big_file_get_entry_name,
        "BigFile_GetEntryName",
    ),
    (
        0x003e_2fc8,
        a_big_file_get_entry_name_2,
        "BigFile_GetEntryName_2",
    ),
    (0x0031_68b0, a_big_file_ctor_2, "BigFile_ctor_2"),
    (0x0031_68e8, a_big_file_dtor, "BigFile_dtor"),
    (0x0031_6930, a_big_file_unmount, "BigFile_Unmount"),
    (0x0031_6978, a_big_file_mount, "BigFile_Mount"),
];

// --- Held functions (Rule 4; implemented and tested for the frontier record). ------------------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use super::*;

    const BIG_FILE_GET_FOOTER: u32 = 0x003e_2610;

    /// Run `f` with a fresh guest stack frame of `size` bytes (the old frame base); `sp` is
    /// restored only when the body returns normally, as the generated prologue/epilogue does.
    fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
        let old = c.g[SP][0];
        let base = sx((old as u32).wrapping_sub(size));
        c.g[SP][0] = base;
        let r = f(c, base as u32);
        if r.is_ok() {
            c.g[SP][0] = old;
        }
        r
    }

    /// `int BigFile_GetFooterVersion(BigFile* base)` (0x3e2740). Held under Rule 4: the legacy
    /// `BigFile_GetFooter` writes the version into the private `0x20`-byte frame's out-word at
    /// `frame+0..frame+3`, read back after the call. Frontier: the out-word `frame+0..frame+3`.
    pub fn big_file_get_footer_version(c: &mut Cpu, base_full: u64) -> R<u32> {
        with_stack(c, 0x20, |c, frame| {
            let frame_full = sx(frame) as u64;
            c.sw(frame, 0);
            call_full(
                c,
                BIG_FILE_GET_FOOTER,
                [base_full, frame_full, 0, 0, 0, 0, 0, 0],
            )?;
            Ok(c.lw(frame) as u32)
        })
    }

    /// `u32 BigFile_GetEntryOffset(path, name)` (0x3e2d00). Held under Rule 4: the legacy
    /// `BigFile_FindEntry` writes the offset into the private `0x20`-byte frame's out-word at
    /// `frame+0..frame+3`, read back after the call. Frontier: the out-word
    /// `frame+0..frame+3`.
    pub fn big_file_get_entry_offset(c: &mut Cpu, base_full: u64, name_full: u64) -> R<u32> {
        with_stack(c, 0x20, |c, frame| {
            let frame_full = sx(frame) as u64;
            c.sw(frame, 0);
            if name_full != 0 {
                call_full(
                    c,
                    BIG_FILE_FIND_ENTRY,
                    [base_full, name_full, 0, frame_full, 0, 0, 0, 0],
                )?;
            }
            Ok(c.lw(frame) as u32)
        })
    }

    /// `u32 BigFile_GetEntryOffset_2(path, name)` (0x3e2d30). Held under Rule 4: the legacy
    /// `EAFile_BigFindEntry` writes the offset into the private `0x20`-byte frame's out-word at
    /// `frame+0..frame+3`, read back after the call. Frontier: the out-word
    /// `frame+0..frame+3`.
    pub fn big_file_get_entry_offset_2(c: &mut Cpu, base_full: u64, name_full: u64) -> R<u32> {
        with_stack(c, 0x20, |c, frame| {
            let frame_full = sx(frame) as u64;
            c.sw(frame, 0);
            if name_full != 0 {
                call_full(
                    c,
                    EA_FILE_BIG_FIND_ENTRY,
                    [base_full, name_full, 0, frame_full, 0, 0, 0, 0],
                )?;
            }
            Ok(c.lw(frame) as u32)
        })
    }

    /// `u32 BigFile_GetEntryDataByIndex(base, index)` (0x3e2d60). Held under Rule 4: the legacy
    /// `BigFile_FindEntry` writes the offset into the private `0x30`-byte frame's out-word at
    /// `frame+0..frame+3`, read back for the base addition. Frontier: the out-word
    /// `frame+0..frame+3`.
    pub fn big_file_get_entry_data_by_index(
        c: &mut Cpu,
        base_full: u64,
        index_full: u64,
    ) -> R<u32> {
        with_stack(c, 0x30, |c, frame| {
            let frame_full = sx(frame) as u64;
            let found = call_full(
                c,
                BIG_FILE_FIND_ENTRY,
                [base_full, 0, index_full, frame_full, 0, 0, 0, 0],
            )?;
            let offset = c.lw(frame) as u32;
            if found != 0 {
                Ok((base_full as u32).wrapping_add(offset))
            } else {
                Ok(0)
            }
        })
    }

    /// `u32 BigFile_GetEntryDataByIndex_2(base, index)` (0x3e2da8). Held under Rule 4: the
    /// legacy `EAFile_BigFindEntry` writes the offset into the private `0x30`-byte frame's
    /// out-word at `frame+0..frame+3`, read back for the base addition. Frontier: the out-word
    /// `frame+0..frame+3`.
    pub fn big_file_get_entry_data_by_index_2(
        c: &mut Cpu,
        base_full: u64,
        index_full: u64,
    ) -> R<u32> {
        with_stack(c, 0x30, |c, frame| {
            let frame_full = sx(frame) as u64;
            let found = call_full(
                c,
                EA_FILE_BIG_FIND_ENTRY,
                [base_full, 0, index_full, frame_full, 0, 0, 0, 0],
            )?;
            let offset = c.lw(frame) as u32;
            if found != 0 {
                Ok((base_full as u32).wrapping_add(offset))
            } else {
                Ok(0)
            }
        })
    }

    pub fn a_big_file_get_footer_version(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = big_file_get_footer_version(c, arg64(c, 0));
        super::done_u32(c, ra, r);
    }

    pub fn a_big_file_get_entry_offset(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = big_file_get_entry_offset(c, arg64(c, 0), arg64(c, 1));
        super::done_u32(c, ra, r);
    }

    pub fn a_big_file_get_entry_offset_2(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = big_file_get_entry_offset_2(c, arg64(c, 0), arg64(c, 1));
        super::done_u32(c, ra, r);
    }

    pub fn a_big_file_get_entry_data_by_index(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = big_file_get_entry_data_by_index(c, arg64(c, 0), arg64(c, 1));
        super::done_u32(c, ra, r);
    }

    pub fn a_big_file_get_entry_data_by_index_2(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = big_file_get_entry_data_by_index_2(c, arg64(c, 0), arg64(c, 1));
        super::done_u32(c, ra, r);
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `bigfile`).
    const GATE: u32 = DATA + 0x4160;
    const MAGIC: u32 = 0x5e29_0002;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F + 0x3_fff8;
    const CFG: u32 = F + 0x0000;
    const SELF: u32 = F + 0x1000;
    const BASE: u32 = F + 0x2000;
    const NAME: u32 = F + 0x3000;
    const DST: u32 = F + 0x4000;
    const OUT: u32 = F + 0x5000;
    const PATH: u32 = F + 0x6000;
    const NUM: u32 = F + 0x7000;
    const TAG: u32 = F + 0x7004;
    const JOURNAL: u32 = F + 0x1_0000;

    const CFG_GET_TYPE_RET: u32 = CFG + 0x00;
    const CFG_HEADER_SIZE_RET: u32 = CFG + 0x08;
    const CFG_EA_FIND_RET: u32 = CFG + 0x10;
    const CFG_FIND_RET: u32 = CFG + 0x18;
    const CFG_GET_OFFSET_RET: u32 = CFG + 0x20;
    const CFG_GET_OFFSET2_RET: u32 = CFG + 0x28;
    const CFG_MOUNT_RET: u32 = CFG + 0x38;
    const CFG_UNMOUNT_RET: u32 = CFG + 0x40;
    const CFG_DELETE_RET: u32 = CFG + 0x48;
    const CFG_EXISTS_RET: u32 = CFG + 0x50;
    const CFG_MOUNTBIG_RET: u32 = CFG + 0x58;
    const CFG_UNMOUNTBIG_RET: u32 = CFG + 0x60;
    const CFG_FOOTER_RET: u32 = CFG + 0x68;
    const CFG_OFFSET_WRITE: u32 = CFG + 0x78;
    const CFG_OFFSET_WRITE_FLAG: u32 = CFG + 0x7c;
    const CFG_GP_AFTER: u32 = CFG + 0x80;
    const CFG_GP_WRITE_FLAG: u32 = CFG + 0x84;
    const CFG_SELF_AFTER: u32 = CFG + 0x88;
    const CFG_SELF_WRITE_FLAG: u32 = CFG + 0x8c;
    const CFG_FOOTER_VERSION: u32 = CFG + 0x90;

    const J_TYPE: u32 = JOURNAL + 0x0000;
    const J_HEADER_SIZE: u32 = JOURNAL + 0x1000;
    const J_FOOTER: u32 = JOURNAL + 0x2000;
    const J_FIND: u32 = JOURNAL + 0x3000;
    const J_EA_FIND: u32 = JOURNAL + 0x4000;
    const J_GET_OFFSET: u32 = JOURNAL + 0x5000;
    const J_GET_OFFSET2: u32 = JOURNAL + 0x6000;
    const J_GET_DATA: u32 = JOURNAL + 0x7000;
    const J_STRCHR: u32 = JOURNAL + 0x8000;
    const J_STRCPY: u32 = JOURNAL + 0x9000;
    const J_MOUNT: u32 = JOURNAL + 0xa000;
    const J_UNMOUNT: u32 = JOURNAL + 0xb000;
    const J_DELETE: u32 = JOURNAL + 0xc000;
    const J_EXISTS: u32 = JOURNAL + 0xd000;
    const J_MOUNTBIG: u32 = JOURNAL + 0xe000;
    const J_UNMOUNTBIG: u32 = JOURNAL + 0xf000;

    const ENTRY_CTOR: u32 = 0x0031_6898;
    const ENTRY_BLOCK_CTOR: u32 = 0x0031_6a00;
    const ENTRY_ALIGN: u32 = 0x0031_6a20;
    const ENTRY_HEADER_SIZE: u32 = 0x003e_2580;
    const ENTRY_FOOTER: u32 = 0x003e_2610;
    const ENTRY_FOOTER_VERSION: u32 = 0x003e_2740;
    const ENTRY_FIND: u32 = 0x003e_2ce0;
    const ENTRY_OFFSET: u32 = 0x003e_2d00;
    const ENTRY_OFFSET_2: u32 = 0x003e_2d30;
    const ENTRY_BY_INDEX: u32 = 0x003e_2d60;
    const ENTRY_BY_INDEX_2: u32 = 0x003e_2da8;
    const ENTRY_DATA: u32 = 0x003e_2df0;
    const ENTRY_DATA_2: u32 = 0x003e_2e20;
    const ENTRY_LIST: u32 = 0x003e_2e50;
    const ENTRY_COUNT: u32 = 0x003e_2ee0;
    const ENTRY_NAME: u32 = 0x003e_2f70;
    const ENTRY_NAME_2: u32 = 0x003e_2fc8;
    const ENTRY_CTOR_2: u32 = 0x0031_68b0;
    const ENTRY_DTOR: u32 = 0x0031_68e8;
    const ENTRY_UNMOUNT: u32 = 0x0031_6930;
    const ENTRY_MOUNT: u32 = 0x0031_6978;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_ascii(c: &mut Cpu, at: u32, s: &str) {
        for (i, &b) in s.as_bytes().iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + s.len() as u32, 0);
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

    /// A journaled argument: stack-window pointers become a marker, so the journal never
    /// compares private frame addresses.
    fn jv(_c: &Cpu, v: u64) -> u64 {
        let low = v as u32;
        if low < SP && low >= SP.wrapping_sub(0x4000) {
            0x57ac_0000_0000_0001
        } else {
            v
        }
    }

    fn note(c: &mut Cpu, area: u32, vals: &[u64]) {
        let n = c.bus.read32(area);
        let at = area + 0x10 + n.wrapping_mul(0x80);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(area, n.wrapping_add(1));
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block $(;)?)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_type s14 OVERRIDE_003E2500 f_003e2500__generated |c| {
            let a0 = jv(c, c.g[A0][0]);
            note(c, J_TYPE, &[a0]);
            c.g[V0][0] = c.bus.read64(CFG_GET_TYPE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_header_size s14 OVERRIDE_003E2580 f_003e2580__generated |c| {
            let a0 = jv(c, c.g[A0][0]);
            note(c, J_HEADER_SIZE, &[a0]);
            c.g[V0][0] = c.bus.read64(CFG_HEADER_SIZE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_footer s14 OVERRIDE_003E2610 f_003e2610__generated |c| {
            let (a0, a1, a2) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
            let ja0 = jv(c, a0);
            let ja1 = jv(c, a1);
            let ja2 = jv(c, a2);
            note(c, J_FOOTER, &[ja0, ja1, ja2]);
            if a1 != 0 {
                let version = c.bus.read32(CFG_FOOTER_VERSION) as u64;
                c.sw(a1 as u32, version);
            }
            c.g[V0][0] = c.bus.read64(CFG_FOOTER_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_find s14 OVERRIDE_003E2CE0 f_003e2ce0__generated |c| {
            let (a0, a1, a2, a3, t0) =
                (c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]);
            let (ja0, ja1, ja3) = (jv(c, a0), jv(c, a1), jv(c, a3));
            note(c, J_FIND, &[ja0, ja1, a2, ja3, t0]);
            if c.bus.read32(CFG_OFFSET_WRITE_FLAG) != 0 && a3 != 0 {
                let v = c.bus.read32(CFG_OFFSET_WRITE) as u64;
                c.sw(a3 as u32, v);
            }
            c.g[V0][0] = c.bus.read64(CFG_FIND_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_ea_find s14 OVERRIDE_003E2768 f_003e2768__generated |c| {
            let (a0, a1, a2, a3, t0) =
                (c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]);
            let (ja0, ja1, ja3) = (jv(c, a0), jv(c, a1), jv(c, a3));
            note(c, J_EA_FIND, &[ja0, ja1, a2, ja3, t0]);
            if c.bus.read32(CFG_OFFSET_WRITE_FLAG) != 0 && a3 != 0 {
                let v = c.bus.read32(CFG_OFFSET_WRITE) as u64;
                c.sw(a3 as u32, v);
            }
            c.g[V0][0] = c.bus.read64(CFG_EA_FIND_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_offset s14 OVERRIDE_003E2D00 f_003e2d00__generated |c| {
            let (a0, a1) = (jv(c, c.g[A0][0]), jv(c, c.g[A1][0]));
            note(c, J_GET_OFFSET, &[a0, a1]);
            c.g[V0][0] = c.bus.read64(CFG_GET_OFFSET_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_offset2 s14 OVERRIDE_003E2D30 f_003e2d30__generated |c| {
            let (a0, a1) = (jv(c, c.g[A0][0]), jv(c, c.g[A1][0]));
            note(c, J_GET_OFFSET2, &[a0, a1]);
            c.g[V0][0] = c.bus.read64(CFG_GET_OFFSET2_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_data s14 OVERRIDE_003E2DF0 f_003e2df0__generated |c| {
            let (a0, a1) = (jv(c, c.g[A0][0]), jv(c, c.g[A1][0]));
            let n = c.bus.read32(J_GET_DATA);
            note(c, J_GET_DATA, &[a0, a1]);
            c.g[V0][0] = 0x0000_0002_0000_0000 | (0x1000 + n as u64);
            c.pc = c.g[RA][0] as u32;
        };
        fake_strchr s15 OVERRIDE_00416404 f_00416404__generated |c| {
            let (a0, a1) = (c.g[A0][0], c.g[A1][0]);
            let ja0 = jv(c, a0);
            note(c, J_STRCHR, &[ja0, a1]);
            let ch = a1 as u8;
            let mut p = a0 as u32;
            for _ in 0..0x1000 {
                let b = c.bus.read8(p);
                if b == ch {
                    c.g[V0][0] = sx(p) as u64;
                    c.pc = c.g[RA][0] as u32;
                    return;
                }
                if b == 0 {
                    break;
                }
                p = p.wrapping_add(1);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let (a0, a1) = (c.g[A0][0], c.g[A1][0]);
            let (ja0, ja1) = (jv(c, a0), jv(c, a1));
            note(c, J_STRCPY, &[ja0, ja1]);
            c.g[V0][0] = a0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mount s10 OVERRIDE_00316978 f_00316978__generated |c| {
            let (a0, a1, a2) =
                (jv(c, c.g[A0][0]), jv(c, c.g[A1][0]), jv(c, c.g[A2][0]));
            note(c, J_MOUNT, &[a0, a1, a2]);
            c.g[V0][0] = c.bus.read64(CFG_MOUNT_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_unmount s10 OVERRIDE_00316930 f_00316930__generated |c| {
            let a0 = jv(c, c.g[A0][0]);
            note(c, J_UNMOUNT, &[a0]);
            c.g[V0][0] = c.bus.read64(CFG_UNMOUNT_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let a0 = jv(c, c.g[A0][0]);
            note(c, J_DELETE, &[a0]);
            c.g[V0][0] = c.bus.read64(CFG_DELETE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_exists s14 OVERRIDE_003DEE18 f_003dee18__generated |c| {
            let (a0, a1) = (c.g[A0][0], c.g[A1][0]);
            let ja0 = jv(c, a0);
            note(c, J_EXISTS, &[ja0, a1]);
            if c.bus.read32(CFG_GP_WRITE_FLAG) != 0 {
                let gp = c.g[GP][0] as u32;
                let v = c.bus.read32(CFG_GP_AFTER) as u64;
                c.sw(gp.wrapping_sub(GP_SAVED_MEMCLASS), v);
            }
            c.g[V0][0] = c.bus.read64(CFG_EXISTS_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_mount_big s14 OVERRIDE_003DED50 f_003ded50__generated |c| {
            let (a0, a1, a2, a3) =
                (c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]);
            let (ja0, ja1, ja3) = (jv(c, a0), jv(c, a1), jv(c, a3));
            let gp = c.g[GP][0] as u32;
            let gpv = c.lw(gp.wrapping_sub(GP_SAVED_MEMCLASS));
            note(c, J_MOUNTBIG, &[ja0, ja1, a2, ja3, gpv]);
            if c.bus.read32(CFG_SELF_WRITE_FLAG) != 0 {
                let me = a3 as u32;
                let v = c.bus.read32(CFG_SELF_AFTER) as u64;
                c.sw(me.wrapping_add(BIGFILE_MOUNTED), v);
            }
            c.g[V0][0] = c.bus.read64(CFG_MOUNTBIG_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_unmount_big s14 OVERRIDE_003DEDC0 f_003dedc0__generated |c| {
            let (a0, a1) = (c.g[A0][0], c.g[A1][0]);
            let ja0 = jv(c, a0);
            note(c, J_UNMOUNTBIG, &[ja0, a1]);
            c.g[V0][0] = c.bus.read64(CFG_UNMOUNTBIG_RET);
            c.pc = c.g[RA][0] as u32;
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x100u32 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..16u32 {
            put32(c, JOURNAL + i * 0x1000, 0);
        }
        arm(c);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                ($adm)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- BigFile_ctor. -------------------------------------------------------------------------
    // Leaf. Branch: none. Both words (`+4 = 0`, `+0 = 0xffffffff`) are written; the whole
    // incoming `self` lane (nonzero high bits) is returned and compared.

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s10::f_00316898__generated,
        a_big_file_ctor
    );

    #[test]
    fn big_file_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CTOR);
                for i in 0..8u32 {
                    put32(c, SELF + 4 * i, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BlockMan_ctor. ------------------------------------------------------------------------
    // Leaf. Branch: none. The four link words (0, 4, 8, c) are cleared, the block size at +0x10 is
    // set to 16, and the whole incoming `self` lane is returned and compared.

    pair!(
        old_block_ctor,
        new_block_ctor,
        ssx3_ee::s10::f_00316a00__generated,
        a_block_man_ctor
    );

    #[test]
    fn block_man_ctor_boundary() {
        fakes::boundary_mapped(
            old_block_ctor,
            new_block_ctor,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_BLOCK_CTOR);
                for i in 0..6u32 {
                    put32(c, SELF + 4 * i, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BlockMan_AlignSize. -------------------------------------------------------------------
    // Leaf. Branches: align 0 (div special quotient), 1, 2, 8, 16, 0x1000, 0x80000000 and -1,
    // sizes 0, 1, -1, 0x80000000 and 0x80000002 (align -1 gives the MIN/-1 divide special case);
    // high bits of the size lane are ignored; result is the sign-extended product low word.

    pair!(
        old_align,
        new_align,
        ssx3_ee::s10::f_00316a20__generated,
        a_block_man_align_size
    );

    #[test]
    fn block_man_align_size_boundary() {
        fakes::boundary_mapped(
            old_align,
            new_align,
            54,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ALIGN);
                let aligns = [
                    0u32,
                    1,
                    2,
                    8,
                    16,
                    0x1000,
                    0x8000_0000,
                    0xffff_ffff,
                    r.next_u32(),
                ];
                let align = aligns[(seed % 9) as usize];
                let sizes = [0u32, 1, 0xffff_ffff, 0x8000_0000, 0x8000_0002, r.next_u32()];
                let size = sizes[((seed / 9) % 6) as usize];
                put32(c, SELF + BLOCKMAN_BLOCK_SIZE, align);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | size as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BigFile_GetHeaderSize. ----------------------------------------------------------------
    // Branches: type == 1 (bytes 2-3 + 4), type 0, negative type, type 2 and 3 (big-endian word
    // at +0xc, including a high byte >= 0x80 for sign extension), type >= 4, and high-lane
    // garbage values (type 1 with high bits, type 2 with high bits, negative high bits). The
    // whole `base` lane is forwarded to the type fake and journaled.

    pair!(
        old_header_size,
        new_header_size,
        ssx3_ee::s14::f_003e2580__generated,
        a_big_file_get_header_size
    );

    #[test]
    fn big_file_get_header_size_boundary() {
        fakes::boundary(old_header_size, new_header_size, 144, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_HEADER_SIZE);
            for i in 0..4u32 {
                put32(c, BASE + 4 * i, r.next_u32());
            }
            let types: [u64; 12] = [
                1,
                0x0000_0001_0000_0001,
                0,
                0xffff_ffff_ffff_ffff,
                2,
                3,
                4,
                0x0000_0001_0000_0002,
                0x8000_0000_0000_0002,
                0xffff_ffff_0000_0001,
                0xdead_beef_0000_0000,
                0x0000_0001_0000_0003,
            ];
            let kind = ((seed / 12) % 12) as usize;
            put64(c, CFG_GET_TYPE_RET, types[kind]);
            if kind == 0 {
                put16(c, BASE + 2, (seed as u16).wrapping_mul(0x1111));
            } else if kind == 4 || kind == 5 {
                let hi = if (seed & 1) == 0 { 0x80u8 } else { 0x01u8 };
                c.bus.write8(BASE + 0xc, hi | (r.next_u32() as u8 & 0x7f));
                for i in 1..4u32 {
                    c.bus.write8(BASE + 0xc + i, r.next_u32() as u8);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
        });
    }

    // --- BigFile_GetFooter. --------------------------------------------------------------------
    // Branches: valid upper/lower footer letters, non-letter bytes; each of the three digits
    // invalid and all valid (including '0'/'9' boundaries); num null, valid pointer and
    // high-bits-only pointer; tag null, valid pointer and high-bits-only pointer; header size
    // low-word addition with high garbage in the callee answer. Both words are poison-filled so
    // skipped or misplaced stores show in RAM.

    pair!(
        old_footer,
        new_footer,
        ssx3_ee::s14::f_003e2610__generated,
        a_big_file_get_footer
    );

    #[test]
    fn big_file_get_footer_boundary() {
        fakes::boundary(old_footer, new_footer, 270, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FOOTER);
            let sizes = [8u32, 0x10, 0x20, 0x30];
            let size = sizes[((seed / 9) % 4) as usize];
            let hi = if (seed / 36) % 2 == 1 {
                0x0000_0002_0000_0000u64
            } else {
                0
            };
            put64(c, CFG_HEADER_SIZE_RET, hi | size as u64);
            let mode = seed % 9;
            let num_mode = mode % 3;
            let tag_mode = mode / 3;
            let q = BASE + size - 8;
            let letters = [b'A', b'z', b'0', b'@', b'`', 0xff];
            let letter = letters[((seed / 9) % 6) as usize];
            c.bus.write8(q, letter);
            let digit_cases: [&[u8; 3]; 5] = [b"359", b"3/9", b"3:9", b"35/", b"000"];
            let digits = digit_cases[((seed / 54) % 5) as usize];
            for i in 0..3u32 {
                c.bus.write8(q + 1 + i, digits[i as usize]);
            }
            put32(c, q + 4, r.next_u32());
            put32(c, NUM, 0xa5a5_a5a5);
            put32(c, TAG, 0xa5a5_a5a5);
            put32(c, 0, 0x5a5a_5a5a);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = match num_mode {
                0 => 0,
                1 => high_bits(&mut r, seed / 2) | NUM as u64,
                _ => 0xdead_beef_0000_0000,
            };
            c.g[A2][0] = match tag_mode {
                0 => 0,
                1 => high_bits(&mut r, seed / 3) | TAG as u64,
                _ => 0xdead_beef_0000_0000,
            };
        });
    }

    // --- BigFile_GetFooterVersion (held). ------------------------------------------------------
    // Branches: always calls BigFile_GetFooter and returns the sign-extended lw of the out-word;
    // the fake writes 0, 1, 0x1234, -1 and 0x80000000 versions. The whole base lane is forwarded
    // and `a2 = 0`; frontier: the stack out-word frame+0..frame+3.

    pair!(
        old_footer_version,
        new_footer_version,
        ssx3_ee::s14::f_003e2740__generated,
        held::a_big_file_get_footer_version
    );

    #[test]
    fn big_file_get_footer_version_boundary() {
        fakes::boundary(old_footer_version, new_footer_version, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FOOTER_VERSION);
            let versions = [0u32, 1, 0x1234, 0xffff_ffff, 0x8000_0000];
            put32(c, CFG_FOOTER_VERSION, versions[(seed % 5) as usize]);
            put64(c, CFG_FOOTER_RET, [0u64, 8][((seed / 5) % 2) as usize]);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
        });
    }

    // --- BigFile_FindEntry. --------------------------------------------------------------------
    // Branches: none. All five whole argument lanes (including `t0`) are forwarded to
    // EAFile_BigFindEntry and journaled; the whole 64-bit callee return (zero, low pointer, high
    // bits, negative) is returned and compared.

    pair!(
        old_find_entry,
        new_find_entry,
        ssx3_ee::s14::f_003e2ce0__generated,
        a_big_file_find_entry
    );

    #[test]
    fn big_file_find_entry_boundary() {
        fakes::boundary(old_find_entry, new_find_entry, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FIND);
            let rets: [u64; 6] = [
                0,
                BASE as u64 + 0x100,
                0xdead_beef_0000_0000,
                0xffff_ffff_ffff_ffff,
                0x0000_0001_0000_0000,
                full64(&mut r),
            ];
            put64(c, CFG_EA_FIND_RET, rets[(seed % 6) as usize]);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | NAME as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = high_bits(&mut r, seed / 3) | DST as u64;
            c.g[T0][0] = full64(&mut r);
        });
    }

    // --- BigFile_GetEntryOffset (held). --------------------------------------------------------
    // Branches: null name (whole 64-bit zero) skips the lookup; nonzero name (valid pointer or
    // high-only nonzero) calls FindEntry; the fake writes or leaves the out-word (0x100, -1,
    // zero). Return is the sign-extended out-word. Frontier: the stack out-word
    // frame+0..frame+3.

    pair!(
        old_offset,
        new_offset,
        ssx3_ee::s14::f_003e2d00__generated,
        held::a_big_file_get_entry_offset
    );

    #[test]
    fn big_file_get_entry_offset_boundary() {
        fakes::boundary(old_offset, new_offset, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_OFFSET);
            let founds: [u64; 4] = [0, 1, 0xdead_beef_0000_0000, 0xffff_ffff_ffff_ffff];
            put64(c, CFG_FIND_RET, founds[((seed / 3) % 4) as usize]);
            put32(c, CFG_OFFSET_WRITE_FLAG, ((seed / 12) % 2) as u32);
            let writes = [0u32, 0x100, 0x8000_0000, 0xffff_ffff];
            put32(c, CFG_OFFSET_WRITE, writes[((seed / 24) % 4) as usize]);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = match seed % 3 {
                0 => 0,
                1 => high_bits(&mut r, seed / 2) | NAME as u64,
                _ => 0xdead_beef_0000_0000,
            };
        });
    }

    // --- BigFile_GetEntryOffset_2 (held). ------------------------------------------------------
    // The same branches through EAFile_BigFindEntry; frontier: the stack out-word
    // frame+0..frame+3.

    pair!(
        old_offset_2,
        new_offset_2,
        ssx3_ee::s14::f_003e2d30__generated,
        held::a_big_file_get_entry_offset_2
    );

    #[test]
    fn big_file_get_entry_offset_2_boundary() {
        fakes::boundary(old_offset_2, new_offset_2, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_OFFSET_2);
            let founds: [u64; 4] = [0, 1, 0xdead_beef_0000_0000, 0xffff_ffff_ffff_ffff];
            put64(c, CFG_EA_FIND_RET, founds[((seed / 3) % 4) as usize]);
            put32(c, CFG_OFFSET_WRITE_FLAG, ((seed / 12) % 2) as u32);
            let writes = [0u32, 0x100, 0x8000_0000, 0xffff_ffff];
            put32(c, CFG_OFFSET_WRITE, writes[((seed / 24) % 4) as usize]);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = match seed % 3 {
                0 => 0,
                1 => high_bits(&mut r, seed / 2) | NAME as u64,
                _ => 0xdead_beef_0000_0000,
            };
        });
    }

    // --- BigFile_GetEntryDataByIndex (held). ---------------------------------------------------
    // Branches: found (whole 64-bit nonzero return, including high-only) returns base low word +
    // sign-extended out-word (positive, overflow, negative); not found returns 0 even when the
    // fake wrote a nonzero out-word. Whole base/index lanes are forwarded and journaled, with
    // `a1 = 0` and the out-word at frame+0..frame+3.

    pair!(
        old_by_index,
        new_by_index,
        ssx3_ee::s14::f_003e2d60__generated,
        held::a_big_file_get_entry_data_by_index
    );

    #[test]
    fn big_file_get_entry_data_by_index_boundary() {
        fakes::boundary(old_by_index, new_by_index, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_BY_INDEX);
            let founds: [u64; 4] = [0, 1, 0xdead_beef_0000_0000, 0xffff_ffff_ffff_ffff];
            put64(c, CFG_FIND_RET, founds[((seed / 4) % 4) as usize]);
            put32(c, CFG_OFFSET_WRITE_FLAG, ((seed / 8) % 2) as u32);
            let writes = [0u32, 0x100, 0x8000_0000, 0xffff_ffff];
            put32(c, CFG_OFFSET_WRITE, writes[(seed % 4) as usize]);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- BigFile_GetEntryDataByIndex_2 (held). -------------------------------------------------
    // The same branches through EAFile_BigFindEntry; frontier: the stack out-word
    // frame+0..frame+3.

    pair!(
        old_by_index_2,
        new_by_index_2,
        ssx3_ee::s14::f_003e2da8__generated,
        held::a_big_file_get_entry_data_by_index_2
    );

    #[test]
    fn big_file_get_entry_data_by_index_2_boundary() {
        fakes::boundary(old_by_index_2, new_by_index_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_BY_INDEX_2);
            let founds: [u64; 4] = [0, 1, 0xdead_beef_0000_0000, 0xffff_ffff_ffff_ffff];
            put64(c, CFG_EA_FIND_RET, founds[((seed / 4) % 4) as usize]);
            put32(c, CFG_OFFSET_WRITE_FLAG, ((seed / 8) % 2) as u32);
            let writes = [0u32, 0x100, 0x8000_0000, 0xffff_ffff];
            put32(c, CFG_OFFSET_WRITE, writes[(seed % 4) as usize]);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- BigFile_GetEntryData. -----------------------------------------------------------------
    // Branches: whole 64-bit offset result zero (return 0) vs nonzero (low pointer, negative
    // sign-extended, high-only nonzero, random) added to the base low word with wrapping and
    // sign-extended; whole base/name lanes are forwarded to the offset fake.

    pair!(
        old_entry_data,
        new_entry_data,
        ssx3_ee::s14::f_003e2df0__generated,
        a_big_file_get_entry_data
    );

    #[test]
    fn big_file_get_entry_data_boundary() {
        fakes::boundary(old_entry_data, new_entry_data, 60, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DATA);
            let offsets: [u64; 6] = [
                0,
                0x100,
                0xffff_ffff,
                0x8000_0000,
                0xdead_beef_0000_0000,
                full64(&mut r),
            ];
            put64(c, CFG_GET_OFFSET_RET, offsets[(seed % 6) as usize]);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => high_bits(&mut r, seed / 2) | NAME as u64,
                2 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
        });
    }

    // --- BigFile_GetEntryData_2. ---------------------------------------------------------------
    // The same branches through the second offset fake.

    pair!(
        old_entry_data_2,
        new_entry_data_2,
        ssx3_ee::s14::f_003e2e20__generated,
        a_big_file_get_entry_data_2
    );

    #[test]
    fn big_file_get_entry_data_2_boundary() {
        fakes::boundary(old_entry_data_2, new_entry_data_2, 60, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DATA_2);
            let offsets: [u64; 6] = [
                0,
                0x100,
                0xffff_ffff,
                0x8000_0000,
                0xdead_beef_0000_0000,
                full64(&mut r),
            ];
            put64(c, CFG_GET_OFFSET2_RET, offsets[(seed % 6) as usize]);
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => high_bits(&mut r, seed / 2) | NAME as u64,
                2 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
        });
    }

    // --- BigFile_GetEntryDataList. -------------------------------------------------------------
    // Branches: one name without a comma (strchr returns 0; break), several names with commas
    // (cut, lookup, restore, advance), empty components between/trailing/leading commas, high
    // bits on the initial base/names/out lanes dropped after the advance, and the last callee's
    // whole v0. Uncovered: the back-edge event delivery (native charges no cycles, so the 60 Hz
    // fixture never makes an event due) and the S0+1 == 0 pointer-wrap exit.

    pair!(
        old_list,
        new_list,
        ssx3_ee::s14::f_003e2e50__generated,
        a_big_file_get_entry_data_list
    );

    #[test]
    fn big_file_get_entry_data_list_boundary() {
        fakes::boundary(old_list, new_list, 36, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_LIST);
            let names = [
                "alpha",
                "alpha,Beta",
                "gamma,zz,d",
                "x",
                "d,GAMMA,alpha,Beta",
                "a,",
                ",b",
                "a,,b",
                "zzzz",
            ];
            put_ascii(c, NAME, names[(seed % 9) as usize]);
            for i in 0..8u32 {
                put32(c, OUT + 4 * i, 0xa5a5_a5a5);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = if (seed / 9) % 2 == 0 {
                high_bits(&mut r, seed / 2) | NAME as u64
            } else {
                NAME as u64
            };
            c.g[A2][0] = if (seed / 18) % 2 == 0 {
                high_bits(&mut r, seed / 3) | OUT as u64
            } else {
                OUT as u64
            };
        });
    }

    // --- BigFile_GetEntryCount. ----------------------------------------------------------------
    // Branches: type == 1 (bytes 4-5), type 0, negative type, types 2 and 3 (big-endian word at
    // +8, including a high byte >= 0x80 for sign extension), type >= 4, and high-lane garbage
    // values. The whole base lane is forwarded to the type fake and journaled.

    pair!(
        old_entry_count,
        new_entry_count,
        ssx3_ee::s14::f_003e2ee0__generated,
        a_big_file_get_entry_count
    );

    #[test]
    fn big_file_get_entry_count_boundary() {
        fakes::boundary(old_entry_count, new_entry_count, 144, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_COUNT);
            for i in 0..4u32 {
                put32(c, BASE + 4 * i, r.next_u32());
            }
            let types: [u64; 12] = [
                1,
                0x0000_0001_0000_0001,
                0,
                0xffff_ffff_ffff_ffff,
                2,
                3,
                4,
                0x0000_0001_0000_0002,
                0x8000_0000_0000_0002,
                0xffff_ffff_0000_0001,
                0xdead_beef_0000_0000,
                0x0000_0001_0000_0003,
            ];
            let kind = ((seed / 12) % 12) as usize;
            put64(c, CFG_GET_TYPE_RET, types[kind]);
            if kind == 4 || kind == 5 {
                let hi = if (seed & 1) == 0 { 0x80u8 } else { 0x01u8 };
                c.bus.write8(BASE + 8, hi | (r.next_u32() as u8 & 0x7f));
                for i in 1..4u32 {
                    c.bus.write8(BASE + 8 + i, r.next_u32() as u8);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
        });
    }

    // --- BigFile_GetEntryName. -----------------------------------------------------------------
    // Branches: FindEntry returns zero (dst[0] cleared, return 0) vs nonzero (whole return
    // forwarded to strcpy as `a1`, whole dst as `a0`, return whole dst), including high-only
    // nonzero entry pointers and high bits on base/index/dst. Whole index lane forwarded as `a2`
    // with `a1 = 0`, `a3 = 0`, `t0 = 0`.

    pair!(
        old_entry_name,
        new_entry_name,
        ssx3_ee::s14::f_003e2f70__generated,
        a_big_file_get_entry_name
    );

    #[test]
    fn big_file_get_entry_name_boundary() {
        fakes::boundary(old_entry_name, new_entry_name, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_NAME);
            let entries: [u64; 5] = [
                0,
                NAME as u64,
                0xdead_beef_0000_0000,
                0xffff_ffff_ffff_ffff,
                0x0000_0001_0000_0002,
            ];
            put64(c, CFG_FIND_RET, entries[(seed % 5) as usize]);
            for i in 0..4u32 {
                put32(c, DST + 4 * i, 0xa5a5_a5a5);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 3) | DST as u64;
        });
    }

    // --- BigFile_GetEntryName_2. ---------------------------------------------------------------
    // The same branches through EAFile_BigFindEntry.

    pair!(
        old_entry_name_2,
        new_entry_name_2,
        ssx3_ee::s14::f_003e2fc8__generated,
        a_big_file_get_entry_name_2
    );

    #[test]
    fn big_file_get_entry_name_2_boundary() {
        fakes::boundary(old_entry_name_2, new_entry_name_2, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_NAME_2);
            let entries: [u64; 5] = [
                0,
                NAME as u64,
                0xdead_beef_0000_0000,
                0xffff_ffff_ffff_ffff,
                0x0000_0001_0000_0002,
            ];
            put64(c, CFG_EA_FIND_RET, entries[(seed % 5) as usize]);
            for i in 0..4u32 {
                put32(c, DST + 4 * i, 0xa5a5_a5a5);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 3) | DST as u64;
        });
    }

    // --- BigFile_ctor_2. -----------------------------------------------------------------------
    // Branches: none. The two object stores run before the Mount call; all three whole lanes
    // (`this`, `path`, `memclass`) are forwarded and journaled; the whole incoming `this` lane
    // (not the callee's return) is returned.

    pair!(
        old_ctor_2,
        new_ctor_2,
        ssx3_ee::s10::f_003168b0__generated,
        a_big_file_ctor_2
    );

    #[test]
    fn big_file_ctor_2_boundary() {
        fakes::boundary(old_ctor_2, new_ctor_2, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CTOR_2);
            for i in 0..8u32 {
                put32(c, SELF + 4 * i, r.next_u32());
            }
            put_ascii(c, PATH, "arch.big");
            put64(c, CFG_MOUNT_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | PATH as u64;
            c.g[A2][0] = full64(&mut r) | 1;
        });
    }

    // --- BigFile_dtor. -------------------------------------------------------------------------
    // Branches: bit 0 of the whole flags lane clear (only Unmount) vs set (Unmount then
    // Delete), with high flags bits and high-bit-only flags; whole `this` lane forwarded to both
    // callees; the last callee's whole v0 is left and compared.

    pair!(
        old_dtor,
        new_dtor,
        ssx3_ee::s10::f_003168e8__generated,
        a_big_file_dtor
    );

    #[test]
    fn big_file_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 72, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DTOR);
            for i in 0..8u32 {
                put32(c, SELF + 4 * i, r.next_u32());
            }
            put64(c, CFG_UNMOUNT_RET, full64(&mut r));
            put64(c, CFG_DELETE_RET, full64(&mut r));
            let flags: [u64; 9] = [
                0,
                1,
                2,
                0xffff_fffe,
                0xffff_ffff_ffff_fffe,
                0xffff_ffff_8000_0001,
                0x0000_0001_0000_0000,
                0xdead_beef_0000_0001,
                full64(&mut r),
            ];
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = flags[(seed % 9) as usize];
        });
    }

    // --- BigFile_Unmount. ----------------------------------------------------------------------
    // Branches: mounted word 0 (no call, result 1) vs nonzero (call EAFile_UnmountBig with the
    // sign-extended handle and 0x64; whole 64-bit callee result zero -> 0 vs nonzero, including
    // high-only nonzero -> 1); the mounted word is always cleared.

    pair!(
        old_unmount,
        new_unmount,
        ssx3_ee::s10::f_00316930__generated,
        a_big_file_unmount
    );

    #[test]
    fn big_file_unmount_boundary() {
        fakes::boundary(old_unmount, new_unmount, 60, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_UNMOUNT);
            let mounted = [0u32, 1, 0x11, 0xffff_ffff, 0x8000_0000, r.next_u32()];
            let handles = [0u32, 1, 0x1234, 0x8000_0000, 0xffff_ffff, r.next_u32()];
            let rets: [u64; 6] = [
                0,
                1,
                0xffff_ffff_ffff_ffff,
                0x8000_0000_0000_0000,
                0x0000_0001_0000_0000,
                full64(&mut r),
            ];
            put32(c, SELF + BIGFILE_HANDLE, handles[(seed % 6) as usize]);
            put32(
                c,
                SELF + BIGFILE_MOUNTED,
                mounted[((seed / 6) % 6) as usize],
            );
            put64(c, CFG_UNMOUNTBIG_RET, rets[((seed / 12) % 6) as usize]);
            c.g[A0][0] = SELF as u64;
        });
    }

    // --- BigFile_Mount. ------------------------------------------------------------------------
    // Branches: Exists zero (early 0, no stores, callee's gp mutation left) vs nonzero;
    // Exists mutating the saved gp word before the load (order); MountBig zero vs nonzero
    // (including high-only) setting this+4; MountBig mutating this+4 before the conditional
    // store and the final read; mounted word prior values and sign-extended return; whole path
    // and memclass lanes forwarded (including memclass high bits stored low at gp-0x278).

    pair!(
        old_mount,
        new_mount,
        ssx3_ee::s10::f_00316978__generated,
        a_big_file_mount
    );

    #[test]
    fn big_file_mount_boundary() {
        fakes::boundary(old_mount, new_mount, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_MOUNT);
            put_ascii(c, PATH, "arch.big");
            let exists: [u64; 4] = [0, 1, 0xdead_beef_0000_0000, 0xffff_ffff_ffff_ffff];
            let mount: [u64; 4] = [0, 1, 0xdead_beef_0000_0000, 0x0000_0001_0000_0000];
            put64(c, CFG_EXISTS_RET, exists[((seed / 4) % 4) as usize]);
            put64(c, CFG_MOUNTBIG_RET, mount[((seed / 16) % 4) as usize]);
            let gp_word = GAME_GP.wrapping_sub(GP_SAVED_MEMCLASS);
            let saved = [0u32, 0x1234, 0x8000_0000, r.next_u32()];
            put32(c, gp_word, saved[((seed / 24) % 4) as usize]);
            let prior = [0u32, 1, 0x8000_0000, r.next_u32()];
            put32(c, SELF + BIGFILE_MOUNTED, prior[(seed % 4) as usize]);
            put32(c, SELF + BIGFILE_HANDLE, r.next_u32());
            put32(c, CFG_GP_WRITE_FLAG, ((seed / 3) % 2) as u32);
            put32(c, CFG_GP_AFTER, r.next_u32());
            put32(c, CFG_SELF_WRITE_FLAG, ((seed / 5) % 2) as u32);
            put32(c, CFG_SELF_AFTER, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | PATH as u64;
            c.g[A2][0] = full64(&mut r) | 1;
        });
    }
}
