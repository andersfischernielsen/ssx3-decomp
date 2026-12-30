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
//! `BigFile_GetFooterVersion` (0x003e2740) takes its version from `big_file_footer_value`, the owned
//! core of `BigFile_GetFooter` (no stack out-word).
//!
//! `BigFile_GetEntryOffset`, `_2`, `BigFile_GetEntryDataByIndex` and `_2` take the entry offset from
//! `ssx3_game_sys::ealib::big_find_entry_value`, the owned result of `EAFile_BigFindEntry` (no
//! stack out-word).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and the incidental `v0`/`v1`/LO/HI register
//! leftovers where the old body leaves them (the returned values are preserved explicitly).
//! Events: `BigFile_GetEntryDataList` keeps the old loop back-edge event check; native code
//! charges no cycles so the 60 Hz boundary fixture never makes an event due. Floats: none.
//! Kernel services: none.

use crate::abi::{div, mult, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_sys::ealib::big_find_entry_value;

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
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

#[inline]
fn is_ascii_upper(b: u8) -> bool {
    b.is_ascii_uppercase()
}

#[inline]
fn is_ascii_lower(b: u8) -> bool {
    b.is_ascii_lowercase()
}

#[inline]
fn is_ascii_digit(b: u8) -> bool {
    b.is_ascii_digit()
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

/// The footer `BigFile_GetFooter` recognises: the three-digit version and the big-endian tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BigFooter {
    pub version: u32,
    pub tag: u32,
}

/// `BigFile_GetFooter` as an owned result: `None` when there is no footer, else its version and
/// tag (the two words the guest function stores through its non-null out pointers).
pub fn big_file_footer_value(c: &mut Cpu, base_full: u64) -> R<Option<BigFooter>> {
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
        return Ok(None);
    }
    let d1 = c.lbu(ptr.wrapping_add(1)) as u8;
    let d2 = c.lbu(ptr.wrapping_add(2)) as u8;
    let d3 = c.lbu(ptr.wrapping_add(3)) as u8;
    if !(is_ascii_digit(d1) && is_ascii_digit(d2) && is_ascii_digit(d3)) {
        return Ok(None);
    }
    let version = (d1 as u32 - 0x30) * 100 + (d2 as u32 - 0x30) * 10 + (d3 as u32 - 0x30);
    let tptr = end.wrapping_sub(4);
    let b0 = c.lbu(tptr) as u32;
    let b1 = c.lbu(tptr.wrapping_add(1)) as u32;
    let b2 = c.lbu(tptr.wrapping_add(2)) as u32;
    let b3 = c.lbu(tptr.wrapping_add(3)) as u32;
    let tag = (b0 << 24) | (b1 << 16) | (b2 << 8) | b3;
    Ok(Some(BigFooter { version, tag }))
}

/// `int BigFile_GetFooter(void* base, int* num, int* tag)` (0x3e2610): recognise the 8-byte footer
/// before the header end: a letter and three digits at `headerEnd-8`, and a big-endian tag word
/// at `headerEnd-4`. Returns 8 and fills `num`/`tag` (whole 64-bit null checks, low word stored)
/// when present, 0 otherwise.
pub fn big_file_get_footer(c: &mut Cpu, base_full: u64, num: u64, tag: u64) -> R<u32> {
    let Some(footer) = big_file_footer_value(c, base_full)? else {
        return Ok(0);
    };
    if num != 0 {
        c.sw(num as u32, footer.version as u64);
    }
    if tag != 0 {
        c.sw(tag as u32, footer.tag as u64);
    }
    Ok(8)
}

// --- BigFile_GetFooterVersion (0x3e2740). ------------------------------------------------------

/// `int BigFile_GetFooterVersion(BigFile* base)` (0x3e2740): the footer's version number, 0 when
/// there is no footer (the old body zeroed a stack word and had `BigFile_GetFooter` fill it).
pub fn big_file_get_footer_version(c: &mut Cpu, base_full: u64) -> R<u32> {
    Ok(big_file_footer_value(c, base_full)?.map_or(0, |f| f.version))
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

    let result = if mounted != 0 {
        let handle = c.lw(this.wrapping_add(BIGFILE_HANDLE));
        let v0 = call_full(c, EA_FILE_UNMOUNT_BIG, [handle, 0x64, 0, 0, 0, 0, 0, 0])?;
        (v0 != 0) as u64
    } else {
        1
    };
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

// --- BigFile_GetEntryOffset / _2, BigFile_GetEntryDataByIndex / _2. ----------------------------

/// The entry offset of the archive at `base` named `name`, through the owned result of
/// `EAFile_BigFindEntry` (0 when not found).
fn entry_offset_by_name(c: &mut Cpu, base_full: u64, name_full: u64) -> R<u32> {
    if name_full == 0 {
        return Ok(0);
    }
    let entry = big_find_entry_value(c, base_full as u32, name_full as u32, 0)?;
    Ok(entry.offset)
}

/// `base + offset` of the entry at `index`, 0 when there is no such entry.
fn entry_data_by_index(c: &mut Cpu, base_full: u64, index_full: u64) -> R<u32> {
    let entry = big_find_entry_value(c, base_full as u32, 0, index_full as u32)?;
    if entry.name != 0 {
        Ok((base_full as u32).wrapping_add(entry.offset))
    } else {
        Ok(0)
    }
}

/// `u32 BigFile_GetEntryOffset(base, name)` (0x3e2d00): the offset of the named entry, 0 for a
/// null name or when it is not found.
pub fn big_file_get_entry_offset(c: &mut Cpu, base_full: u64, name_full: u64) -> R<u32> {
    entry_offset_by_name(c, base_full, name_full)
}

/// `u32 BigFile_GetEntryOffset_2(base, name)` (0x3e2d30): the same, the old body called
/// `EAFile_BigFindEntry` directly instead of through `BigFile_FindEntry`.
pub fn big_file_get_entry_offset_2(c: &mut Cpu, base_full: u64, name_full: u64) -> R<u32> {
    entry_offset_by_name(c, base_full, name_full)
}

/// `u32 BigFile_GetEntryDataByIndex(base, index)` (0x3e2d60): address of the entry at `index`
/// (`base + offset`), 0 when there is none.
pub fn big_file_get_entry_data_by_index(c: &mut Cpu, base_full: u64, index_full: u64) -> R<u32> {
    entry_data_by_index(c, base_full, index_full)
}

/// `u32 BigFile_GetEntryDataByIndex_2(base, index)` (0x3e2da8): the same through
/// `EAFile_BigFindEntry` directly.
pub fn big_file_get_entry_data_by_index_2(c: &mut Cpu, base_full: u64, index_full: u64) -> R<u32> {
    entry_data_by_index(c, base_full, index_full)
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
    adapt(c, e_big_file_ctor)
}

fn e_big_file_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(big_file_ctor(c, a.d(0))))
}

fn a_block_man_ctor(c: &mut Cpu) {
    adapt(c, e_block_man_ctor)
}

fn e_block_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(block_man_ctor(c, a.d(0))))
}

fn a_block_man_align_size(c: &mut Cpu) {
    adapt(c, e_block_man_align_size)
}

fn e_block_man_align_size(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(block_man_align_size(c, a.w(0), a.w(1))))
}

fn a_big_file_get_header_size(c: &mut Cpu) {
    adapt(c, e_big_file_get_header_size)
}

fn e_big_file_get_header_size(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_header_size(c, a.d(0))?))
}

fn a_big_file_get_footer(c: &mut Cpu) {
    adapt(c, e_big_file_get_footer)
}

fn e_big_file_get_footer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_footer(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_big_file_get_footer_version(c: &mut Cpu) {
    adapt(c, e_big_file_get_footer_version)
}

fn e_big_file_get_footer_version(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_footer_version(c, a.d(0))?))
}

fn a_big_file_get_entry_offset(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_offset)
}

fn e_big_file_get_entry_offset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_entry_offset(c, a.d(0), a.d(1))?))
}

fn a_big_file_get_entry_offset_2(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_offset_2)
}

fn e_big_file_get_entry_offset_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_entry_offset_2(c, a.d(0), a.d(1))?))
}

fn a_big_file_get_entry_data_by_index(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_data_by_index)
}

fn e_big_file_get_entry_data_by_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_entry_data_by_index(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_big_file_get_entry_data_by_index_2(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_data_by_index_2)
}

fn e_big_file_get_entry_data_by_index_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_entry_data_by_index_2(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_big_file_find_entry(c: &mut Cpu) {
    adapt(c, e_big_file_find_entry)
}

fn e_big_file_find_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(big_file_find_entry(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_big_file_get_entry_data(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_data)
}

fn e_big_file_get_entry_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_entry_data(c, a.d(0), a.d(1))?))
}

fn a_big_file_get_entry_data_2(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_data_2)
}

fn e_big_file_get_entry_data_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_entry_data_2(c, a.d(0), a.d(1))?))
}

fn a_big_file_get_entry_data_list(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_data_list)
}

fn e_big_file_get_entry_data_list(c: &mut Cpu, a: &Args) -> Done {
    big_file_get_entry_data_list(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_big_file_get_entry_count(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_count)
}

fn e_big_file_get_entry_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_get_entry_count(c, a.d(0))?))
}

fn a_big_file_get_entry_name(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_name)
}

fn e_big_file_get_entry_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(big_file_get_entry_name(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_big_file_get_entry_name_2(c: &mut Cpu) {
    adapt(c, e_big_file_get_entry_name_2)
}

fn e_big_file_get_entry_name_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(big_file_get_entry_name_2(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_big_file_ctor_2(c: &mut Cpu) {
    adapt(c, e_big_file_ctor_2)
}

fn e_big_file_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(big_file_ctor_2(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_big_file_dtor(c: &mut Cpu) {
    adapt(c, e_big_file_dtor)
}

fn e_big_file_dtor(c: &mut Cpu, a: &Args) -> Done {
    big_file_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_big_file_unmount(c: &mut Cpu) {
    adapt(c, e_big_file_unmount)
}

fn e_big_file_unmount(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(big_file_unmount(c, a.w(0))?))
}

fn a_big_file_mount(c: &mut Cpu) {
    adapt(c, e_big_file_mount)
}

fn e_big_file_mount(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(big_file_mount(c, a.d(0), a.d(1), a.d(2))?))
}

/// The replacements of this unit: (address, adapter, name).
/// BigFile_ctor_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_big_file_ctor_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003168b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_big_file_ctor_2)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = big_file_ctor_2(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BigFile_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_big_file_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003168e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_big_file_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = big_file_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BigFile_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_big_file_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00316898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_big_file_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = big_file_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, Ok(v));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BigFile_Mount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_big_file_mount(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00316978;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_big_file_mount)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = big_file_mount(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BigFile_GetHeaderSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_big_file_get_header_size(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e2580;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_big_file_get_header_size)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = big_file_get_header_size(c, ssx3_ee_rt::cpu::sx(x0));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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
    (
        0x003e_2740,
        a_big_file_get_footer_version,
        "BigFile_GetFooterVersion",
    ),
    (0x003e_2ce0, a_big_file_find_entry, "BigFile_FindEntry"),
    (
        0x003e_2d00,
        a_big_file_get_entry_offset,
        "BigFile_GetEntryOffset",
    ),
    (
        0x003e_2d30,
        a_big_file_get_entry_offset_2,
        "BigFile_GetEntryOffset_2",
    ),
    (
        0x003e_2d60,
        a_big_file_get_entry_data_by_index,
        "BigFile_GetEntryDataByIndex",
    ),
    (
        0x003e_2da8,
        a_big_file_get_entry_data_by_index_2,
        "BigFile_GetEntryDataByIndex_2",
    ),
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

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, fall_back_from, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP};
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
    const CFG_REAL_FOOTER: u32 = CFG + 0x94;
    const CFG_REAL_FIND: u32 = CFG + 0x98;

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

    /// The archive pointer a leaf callee of the owned `EAFile_BigFindEntry` core receives: the
    /// core (`big_find_entry_value`) takes a 32-bit `big`, so under `CFG_REAL_FIND` only the low
    /// lane of the old side's pointer is compared (the callees read it as a 32-bit address).
    fn jv_big(c: &mut Cpu) -> u64 {
        let a0 = c.g[A0][0];
        if c.bus.read32(CFG_REAL_FIND) != 0 {
            jv(c, a0 as u32 as u64)
        } else {
            jv(c, a0)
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
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_type s14 OVERRIDE_003E2500 f_003e2500__generated |c| {
            let a0 = jv_big(c);
            note(c, J_TYPE, &[a0]);
            c.g[V0][0] = c.bus.read64(CFG_GET_TYPE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_header_size s14 OVERRIDE_003E2580 f_003e2580__generated |c| {
            let a0 = jv_big(c);
            note(c, J_HEADER_SIZE, &[a0]);
            c.g[V0][0] = c.bus.read64(CFG_HEADER_SIZE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_footer s14 OVERRIDE_003E2610 f_003e2610__generated |c| {
            if c.bus.read32(CFG_REAL_FOOTER) != 0 {
                return fall_back_from(c, fake_footer);
            }
            let (a1, a2) = (c.g[A1][0], c.g[A2][0]);
            let ja0 = jv_big(c);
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
            if c.bus.read32(CFG_REAL_FIND) != 0 {
                return fall_back_from(c, fake_find);
            }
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
            if c.bus.read32(CFG_REAL_FIND) != 0 {
                return fall_back_from(c, fake_ea_find);
            }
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
        fake_icmp s14 OVERRIDE_003E2490 f_003e2490__generated |c| {
            let (mut p, mut q) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let mut d = 0i32;
            for _ in 0..0x100 {
                let (x, y) = (
                    c.bus.read8(p).to_ascii_lowercase(),
                    c.bus.read8(q).to_ascii_lowercase(),
                );
                d = x as i32 - y as i32;
                if d != 0 || x == 0 {
                    break;
                }
                p = p.wrapping_add(1);
                q = q.wrapping_add(1);
            }
            c.g[V0][0] = sx(d as u32);
            c.pc = c.g[RA][0] as u32;
        };
        fake_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            let p = c.g[A0][0] as u32;
            let mut n = 0u32;
            while n < 0x100 && c.bus.read8(p.wrapping_add(n)) != 0 {
                n += 1;
            }
            c.g[V0][0] = n as u64;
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
        ($new:ident, $adm:expr) => {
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

    pair!(new_ctor, a_big_file_ctor);

    #[test]
    fn big_file_ctor_boundary() {
        fakes::boundary_mapped(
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

    pair!(new_block_ctor, a_block_man_ctor);

    #[test]
    fn block_man_ctor_boundary() {
        fakes::boundary_mapped(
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

    pair!(new_align, a_block_man_align_size);

    #[test]
    fn block_man_align_size_boundary() {
        fakes::boundary_mapped(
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

    pair!(new_header_size, a_big_file_get_header_size);

    #[test]
    fn big_file_get_header_size_boundary() {
        fakes::boundary(new_header_size, 144, &|c, seed| {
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

    pair!(new_footer, a_big_file_get_footer);

    #[test]
    fn big_file_get_footer_boundary() {
        fakes::boundary(new_footer, 270, &|c, seed| {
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

    // --- BigFile_GetFooterVersion. -------------------------------------------------------------
    // The old body runs the real `BigFile_GetFooter` (its entry is dropped by the map; the
    // typed side folds it into `big_file_footer_value`); only `BigFile_GetHeaderSize` answers
    // from the fixture, so both sides call it with the same lane. Branches: footer letter valid
    // (upper and lower case) and invalid, each digit invalid and all valid (returns the three
    // digits), header size with high garbage in the callee answer.

    fn footer_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003e_2610 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    pair!(new_footer_version, a_big_file_get_footer_version);

    #[test]
    fn big_file_get_footer_version_boundary() {
        fakes::boundary_mapped(
            new_footer_version,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FOOTER_VERSION);
                put32(c, CFG_REAL_FOOTER, 1);
                let sizes = [8u32, 0x10, 0x20, 0x30];
                let size = sizes[(seed % 4) as usize];
                let hi = if (seed / 4) % 2 == 1 {
                    0x0000_0002_0000_0000u64
                } else {
                    0
                };
                put64(c, CFG_HEADER_SIZE_RET, hi | size as u64);
                let q = BASE + size - 8;
                let letters = [b'A', b'z', b'0', b'@', b'`', 0xff];
                c.bus.write8(q, letters[((seed / 8) % 6) as usize]);
                let digit_cases: [&[u8; 3]; 5] = [b"359", b"3/9", b"3:9", b"35/", b"000"];
                let digits = digit_cases[((seed / 48) % 5) as usize];
                for i in 0..3u32 {
                    c.bus.write8(q + 1 + i, digits[i as usize]);
                }
                put32(c, q + 4, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
            },
            footer_map,
            &[],
        );
    }

    // --- BigFile_FindEntry. --------------------------------------------------------------------
    // Branches: none. All five whole argument lanes (including `t0`) are forwarded to
    // EAFile_BigFindEntry and journaled; the whole 64-bit callee return (zero, low pointer, high
    // bits, negative) is returned and compared.

    pair!(new_find_entry, a_big_file_find_entry);

    #[test]
    fn big_file_find_entry_boundary() {
        fakes::boundary(new_find_entry, 48, &|c, seed| {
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

    // --- BigFile_GetEntryOffset / _2, BigFile_GetEntryDataByIndex / _2. -------------------------
    // The old bodies run the real `BigFile_FindEntry` and `EAFile_BigFindEntry` (`CFG_REAL_FIND`;
    // their entries are dropped by the map, the typed side folds them into
    // `big_find_entry_value`) over a four-entry archive; the leaves (`GetType`, `GetHeaderSize`,
    // `GetFooter`, `strlen`, `stricmp`) answer from the fixture on both sides. Branches: archive
    // types BIGF (4/4), C0FB (3/3) and `BIG5` (5/4); with and without a footer; no entries; by name
    // (found at 1, found at 3, not found) with a null name skipping the lookup; by index inside
    // and past the end; high lane bits on the base pointer.

    fn find_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003e_2ce0 | 0x003e_2768 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn setup_archive(c: &mut Cpu, seed: u32, entry_pc: u32) -> Rng {
        let mut r = prepare(c, seed, entry_pc);
        put32(c, CFG_REAL_FIND, 1);
        let kinds: [(u32, u8, u32, u32, u32); 3] = [
            (2, b'x', 4, 4, 0x10),
            (1, b'x', 3, 3, 6),
            (3, b'5', 5, 4, 0x10),
        ];
        let (kind, digit, w_off, w_size, start) = kinds[(seed % 3) as usize];
        let footer = if (seed / 3) % 2 == 0 { 0 } else { 8 };
        let n = if (seed / 6) % 5 == 4 { 0 } else { 4u32 };
        for i in 0..8u32 {
            put32(c, BASE + 4 * i, r.next_u32());
        }
        c.bus.write8(BASE + 3, digit);
        let name_len = 3u32;
        let entry = w_off + w_size + name_len + 1;
        for i in 0..n {
            let at = BASE + start + i * entry;
            for b in 0..w_off + w_size {
                c.bus.write8(at + b, r.next_u32() as u8);
            }
            for b in 0..name_len {
                c.bus.write8(at + w_off + w_size + b, b'a' + (i + b) as u8);
            }
            c.bus.write8(at + w_off + w_size + name_len, 0);
        }
        put64(c, CFG_GET_TYPE_RET, kind as u64);
        put64(c, CFG_HEADER_SIZE_RET, (start + n * entry + footer) as u64);
        put64(c, CFG_FOOTER_RET, footer as u64);
        let names: [&str; 4] = ["bcd", "BCD", "def", "zzz"];
        put_ascii(c, NAME, names[((seed / 6) % 4) as usize]);
        r
    }

    fn name_lane(r: &mut Rng, seed: u32) -> u64 {
        match (seed / 24) % 3 {
            0 => 0,
            _ => high_bits(r, seed / 2) | NAME as u64,
        }
    }

    pair!(new_offset, a_big_file_get_entry_offset);

    #[test]
    fn big_file_get_entry_offset_boundary() {
        fakes::boundary_mapped(
            new_offset,
            144,
            &|c, seed| {
                let mut r = setup_archive(c, seed, ENTRY_OFFSET);
                c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
                c.g[A1][0] = name_lane(&mut r, seed);
            },
            find_map,
            &[],
        );
    }

    pair!(new_offset_2, a_big_file_get_entry_offset_2);

    #[test]
    fn big_file_get_entry_offset_2_boundary() {
        fakes::boundary_mapped(
            new_offset_2,
            144,
            &|c, seed| {
                let mut r = setup_archive(c, seed, ENTRY_OFFSET_2);
                c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
                c.g[A1][0] = name_lane(&mut r, seed);
            },
            find_map,
            &[],
        );
    }

    pair!(new_by_index, a_big_file_get_entry_data_by_index);

    #[test]
    fn big_file_get_entry_data_by_index_boundary() {
        fakes::boundary_mapped(
            new_by_index,
            120,
            &|c, seed| {
                let mut r = setup_archive(c, seed, ENTRY_BY_INDEX);
                c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
                c.g[A1][0] = (seed / 6 % 6) as u64;
            },
            find_map,
            &[],
        );
    }

    pair!(new_by_index_2, a_big_file_get_entry_data_by_index_2);

    #[test]
    fn big_file_get_entry_data_by_index_2_boundary() {
        fakes::boundary_mapped(
            new_by_index_2,
            120,
            &|c, seed| {
                let mut r = setup_archive(c, seed, ENTRY_BY_INDEX_2);
                c.g[A0][0] = high_bits(&mut r, seed) | BASE as u64;
                c.g[A1][0] = (seed / 6 % 6) as u64;
            },
            find_map,
            &[],
        );
    }

    // --- BigFile_GetEntryData. -----------------------------------------------------------------
    // Branches: whole 64-bit offset result zero (return 0) vs nonzero (low pointer, negative
    // sign-extended, high-only nonzero, random) added to the base low word with wrapping and
    // sign-extended; whole base/name lanes are forwarded to the offset fake.

    pair!(new_entry_data, a_big_file_get_entry_data);

    #[test]
    fn big_file_get_entry_data_boundary() {
        fakes::boundary(new_entry_data, 60, &|c, seed| {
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

    pair!(new_entry_data_2, a_big_file_get_entry_data_2);

    #[test]
    fn big_file_get_entry_data_2_boundary() {
        fakes::boundary(new_entry_data_2, 60, &|c, seed| {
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

    pair!(new_list, a_big_file_get_entry_data_list);

    #[test]
    fn big_file_get_entry_data_list_boundary() {
        fakes::boundary(new_list, 36, &|c, seed| {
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

    pair!(new_entry_count, a_big_file_get_entry_count);

    #[test]
    fn big_file_get_entry_count_boundary() {
        fakes::boundary(new_entry_count, 144, &|c, seed| {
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

    pair!(new_entry_name, a_big_file_get_entry_name);

    #[test]
    fn big_file_get_entry_name_boundary() {
        fakes::boundary(new_entry_name, 48, &|c, seed| {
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

    pair!(new_entry_name_2, a_big_file_get_entry_name_2);

    #[test]
    fn big_file_get_entry_name_2_boundary() {
        fakes::boundary(new_entry_name_2, 48, &|c, seed| {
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

    pair!(new_ctor_2, a_big_file_ctor_2);

    #[test]
    fn big_file_ctor_2_boundary() {
        fakes::boundary(new_ctor_2, 48, &|c, seed| {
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

    pair!(new_dtor, a_big_file_dtor);

    #[test]
    fn big_file_dtor_boundary() {
        fakes::boundary(new_dtor, 72, &|c, seed| {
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

    pair!(new_unmount, a_big_file_unmount);

    #[test]
    fn big_file_unmount_boundary() {
        fakes::boundary(new_unmount, 60, &|c, seed| {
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

    pair!(new_mount, a_big_file_mount);

    #[test]
    fn big_file_mount_boundary() {
        fakes::boundary(new_mount, 96, &|c, seed| {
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
