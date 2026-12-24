//! `bxstring_2` (BX library), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-bxstring-2`): the cBXString append/char/buffer helpers, the searches, case and
//! character replacement loops, small constructors, slices/spans, formatting and the trim loops.
//!
//! `cBXString` stays a guest object whose single field at `+0` is the text pointer; its buffer
//! header sits in front of the characters (refcount at `-0xc`, length at `-8`, capacity at `-4`).
//! Those offsets, the shared empty string slot `gp + 0xda0` and the byte-class table at
//! `0x0049_9c81` stay in guest RAM at their real addresses. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! callees included), so the call logs match the generated bodies'. The `cBXString_FormatV` jump
//! tables' dispatch classes are embedded as character matches (the real tables are at `0x48d860`
//! and `0x48d900`), and its two `strtol` end-pointer slots are typed-owned scratch words in the
//! old `0xa0` frame, lent to one call and read back immediately (accepted Rule 4 bridge, like
//! `TexMan_EmitImageUpload`). `cBXString_Format` keeps the old `0x80` varargs spill frame as a
//! typed-filled buffer lent to the single `FormatV` call; `cBXString_AppendChar` and
//! `cBXString_assign_char` keep the old `0x30` frame for the one-character buffer lent to their
//! single call.
//!
//! `cBXString_ConcatInPlace` (0x00318830), `cBXString_FreeExtra` (0x00318b40) and
//! `cBXString_Mid` (0x00318f90) (n47) keep their `cBXString` temporary as a Rust text value
//! (`bx_string_ctor_copy_value`, `bx_string_alloc_copy_value`, `bx_string_dtor_value` in
//! `bxstring.rs`); the objects they rebuild (`self`) stay guest objects reached through
//! `Release`/`AllocBuffer`/`ConcatCopy` calls by address.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the typed-owned Format/FormatV buffers above), incidental void `v0` leftovers (MakeLower,
//! ReplaceChar, TrimRight, TrimLeft), stale argument registers for callees that ignore them,
//! and event back-edge delivery timing (native code charges no cycles; the 60 Hz boundary
//! fixtures never make an event due). Kernel services: none.

use crate::abi::arg64;
use crate::bxstring::{
    bx_string_alloc_copy_value, bx_string_ctor_copy_value, bx_string_dtor_value,
    bx_string_temp_into,
};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BXSTRING_ALLOC_BUFFER: u32 = 0x0031_8040;
const BXSTRING_RELEASE: u32 = 0x0031_80b8;
const BXSTRING_CONCAT_COPY: u32 = 0x0031_8540;
const BXSTRING_COPY_BEFORE_WRITE: u32 = 0x0031_8120;
const BXSTRING_ASSIGN_COPY: u32 = 0x0031_83d8;
const BXSTRING_CONCAT_IN_PLACE: u32 = 0x0031_8830;
const BXSTRING_GET_BUFFER: u32 = 0x0031_89d0;
const BXSTRING_RELEASE_BUFFER: u32 = 0x0031_8a88;
const BXSTRING_MID: u32 = 0x0031_8f90;
const BXSTRING_LEFT: u32 = 0x0031_90a8;
const BXSTRING_FORMAT_V: u32 = 0x0031_91c0;
const MEMCPY: u32 = 0x0041_605c;
const MEMSET: u32 = 0x0041_6210;
const MEMMOVE: u32 = 0x0041_610c;
const STRLEN: u32 = 0x0041_6810;
const STRTOL: u32 = 0x0041_e9e0;
const VSPRINTF: u32 = 0x0041_86c8;
const STRCHR: u32 = 0x0041_6404;
const STRPBRK: u32 = 0x0041_ac40;
const STRRCHR: u32 = 0x0041_acc0;
const STRSTR: u32 = 0x0041_ad80;
const STRSPN: u32 = 0x0041_ad10;
const STRCSPN: u32 = 0x0041_ab08;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// The `gp`-relative slot holding the shared empty string (`0x0048dcd4`).
const GP_EMPTY_STRING: u32 = 0xda0;
/// `_ctype_ + 1` (`0x4a0000 - 0x637f`): bit 1 uppercase, bit 3 whitespace.
const CTYPE_TABLE: u32 = 0x0049_9c81;
/// Buffer header words behind the text pointer.
const REFCOUNT_BACK: u32 = 0xffff_fff4;
const LENGTH_BACK: u32 = 0xffff_fff8;
const CAPACITY_BACK: u32 = 0xffff_fffc;

const APPEND_CHAR_FRAME: u32 = 0x30;
const ASSIGN_CHAR_FRAME: u32 = 0x30;
const FORMAT_FRAME: u32 = 0x80;
const FORMAT_V_FRAME: u32 = 0xa0;

const MAKE_LOWER_LOOP_HEAD: u32 = 0x0031_8dc0;
const REPLACE_CHAR_LOOP_HEAD: u32 = 0x0031_8e38;
const TRIM_RIGHT_LOOP_HEAD: u32 = 0x0031_9520;
const TRIM_LEFT_LOOP_HEAD: u32 = 0x0031_95b8;
const FORMAT_V_SCAN_HEAD: u32 = 0x0031_9210;
const FORMAT_V_FLAG_HEAD: u32 = 0x0031_9258;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn lw(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

#[inline]
fn gp_empty(c: &Cpu) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(GP_EMPTY_STRING)
}

/// The low byte of `full`, sign-extended as the old `sll 24; sra 24` pair did.
#[inline]
fn signed_char(full: u64) -> u64 {
    sx((((full as u32) << 24) as i32 >> 24) as u32)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- cBXString_ConcatInPlace (0x318830). -------------------------------------------------------

/// `void cBXString_ConcatInPlace(cBXString* self, int len, const char* str)` (0x318830): append
/// `len` characters of `str`. A private buffer with room takes them in place (`memcpy` past the
/// length, new length, terminator). A shared buffer, or one without room, is rebuilt: `self`
/// is released and `ConcatCopy(self, oldLength, oldText, len, str)` allocates the sum, with the
/// old text kept alive by a value-held copy until it is dropped.
pub fn bx_string_concat_in_place(
    c: &mut Cpu,
    this_full: u64,
    len_full: u64,
    str_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let text = lw(c, this) as u32;
    let rc = lw(c, text.wrapping_add(REFCOUNT_BACK));
    let mut slow = (rc as i64) >= 2;
    if !slow {
        let length = lw(c, text.wrapping_add(LENGTH_BACK));
        let cap = lw(c, text.wrapping_add(CAPACITY_BACK));
        let need = sx((length as u32).wrapping_add(len_full as u32));
        slow = (cap as i64) < (need as i64);
    }
    if slow {
        let old = bx_string_ctor_copy_value(c, text)?;
        let old_text = lw(c, this);
        call_full(c, BXSTRING_RELEASE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let old_len = lw(c, (old_text as u32).wrapping_add(LENGTH_BACK));
        call_full(
            c,
            BXSTRING_CONCAT_COPY,
            [this_full, old_len, old_text, len_full, str_full, 0, 0, 0],
        )?;
        bx_string_dtor_value(c, old)?;
    } else {
        let length = lw(c, text.wrapping_add(LENGTH_BACK));
        let dst = sx(text.wrapping_add(length as u32));
        call_full(c, MEMCPY, [dst, str_full, len_full, 0, 0, 0, 0, 0])?;
        let t1 = lw(c, this) as u32;
        let len_now = lw(c, t1.wrapping_add(LENGTH_BACK));
        c.sw(
            t1.wrapping_add(LENGTH_BACK),
            sx((len_now as u32).wrapping_add(len_full as u32)),
        );
        let t2 = lw(c, this) as u32;
        let len_new = lw(c, t2.wrapping_add(LENGTH_BACK));
        c.sb(t2.wrapping_add(len_new as u32), 0);
    }
    Ok(())
}

// --- cBXString_AppendChar (0x318968). ---------------------------------------------------------

/// `cBXString* cBXString_AppendChar(cBXString* self, char ch)` (0x318968): store `ch` in a
/// one-byte stack buffer and append it in place through `ConcatInPlace`; returns the whole
/// incoming `self`.
pub fn bx_string_append_char(c: &mut Cpu, this_full: u64, ch_full: u64) -> R<u64> {
    with_stack(c, APPEND_CHAR_FRAME, |c, frame| -> R<u64> {
        c.sb(frame, ch_full);
        call_full(
            c,
            BXSTRING_CONCAT_IN_PLACE,
            [this_full, 1, sx(frame), 0, 0, 0, 0, 0],
        )?;
        Ok(this_full)
    })
}

// --- cBXString_GetBufferSetLength (0x318af8). -------------------------------------------------

/// `char* cBXString_GetBufferSetLength(cBXString* self, int len)` (0x318af8): detach the buffer
/// with `GetBuffer(self, len)`, store the low word of `len` as the header length, terminate at
/// `text + len` and return the refreshed text pointer.
pub fn bx_string_get_buffer_set_length(c: &mut Cpu, this_full: u64, len_full: u64) -> R<u64> {
    call_full(
        c,
        BXSTRING_GET_BUFFER,
        [this_full, len_full, 0, 0, 0, 0, 0, 0],
    )?;
    let text = lw(c, this_full as u32);
    c.sw((text as u32).wrapping_add(LENGTH_BACK), len_full);
    let v0 = lw(c, this_full as u32);
    let end = sx((v0 as u32).wrapping_add(len_full as u32));
    c.sb(end as u32, 0);
    Ok(lw(c, this_full as u32))
}

// --- cBXString_FreeExtra (0x318b40). -----------------------------------------------------------

/// `void cBXString_FreeExtra(cBXString* self)` (0x318b40): when the buffer has spare capacity
/// (length differs from capacity), rebuild it at exactly its length: release `self`, allocate
/// `length` characters and copy the old text (held as a value) over, then drop that copy.
pub fn bx_string_free_extra(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let text = lw(c, this) as u32;
    let cap = lw(c, text.wrapping_add(CAPACITY_BACK));
    let len = lw(c, text.wrapping_add(LENGTH_BACK));
    if len == cap {
        return Ok(());
    }
    let old = bx_string_ctor_copy_value(c, text)?;
    let old_len = lw(c, old.wrapping_add(LENGTH_BACK));
    call_full(c, BXSTRING_RELEASE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        BXSTRING_ALLOC_BUFFER,
        [this_full, old_len, 0, 0, 0, 0, 0, 0],
    )?;
    let dst = lw(c, this);
    call_full(c, MEMCPY, [dst, sx(old), old_len, 0, 0, 0, 0, 0])?;
    bx_string_dtor_value(c, old)
}

// --- cBXString_LockBuffer (0x318bc0). ---------------------------------------------------------

/// `char* cBXString_LockBuffer(cBXString* self)` (0x318bc0): detach with `GetBuffer(self, 0)`,
/// mark the buffer unshareable (refcount `-1`) and return `GetBuffer`'s text pointer.
pub fn bx_string_lock_buffer(c: &mut Cpu, this_full: u64) -> R<u64> {
    let result = call_full(c, BXSTRING_GET_BUFFER, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let text = lw(c, this_full as u32);
    c.sw((text as u32).wrapping_add(REFCOUNT_BACK), u64::MAX);
    Ok(result)
}

// --- cBXString_FindChar (0x318c18). -----------------------------------------------------------

/// `int cBXString_FindChar(cBXString* self, char ch, int start)` (0x318c18): `strchr` over
/// `self->str + start`; returns the byte offset of the found pointer or `-1`.
pub fn bx_string_find_char(c: &mut Cpu, this_full: u64, ch_full: u64, start_full: u64) -> R<u64> {
    let ch = signed_char(ch_full);
    let text = lw(c, this_full as u32);
    let at = sx((text as u32).wrapping_add(start_full as u32));
    let found = call_full(c, STRCHR, [at, ch, 0, 0, 0, 0, 0, 0])?;
    if found == 0 {
        Ok(u64::MAX)
    } else {
        let text2 = lw(c, this_full as u32);
        Ok(sx((found as u32).wrapping_sub(text2 as u32)))
    }
}

// --- cBXString_FindOneOf (0x318c60). ----------------------------------------------------------

/// `int cBXString_FindOneOf(cBXString* self, const char* set)` (0x318c60): `strpbrk` over
/// `self->str` and `set`; returns the byte offset of the found pointer or `-1`.
pub fn bx_string_find_one_of(c: &mut Cpu, this_full: u64, set_full: u64) -> R<u64> {
    let text = lw(c, this_full as u32);
    let found = call_full(c, STRPBRK, [text, set_full, 0, 0, 0, 0, 0, 0])?;
    if found == 0 {
        Ok(u64::MAX)
    } else {
        let text2 = lw(c, this_full as u32);
        Ok(sx((found as u32).wrapping_sub(text2 as u32)))
    }
}

// --- cBXString_ReverseFind (0x318ca0). --------------------------------------------------------

/// `int cBXString_ReverseFind(cBXString* self, char ch)` (0x318ca0): `strrchr` over `self->str`;
/// returns the byte offset of the last match or `-1`.
pub fn bx_string_reverse_find(c: &mut Cpu, this_full: u64, ch_full: u64) -> R<u64> {
    let ch = signed_char(ch_full);
    let text = lw(c, this_full as u32);
    let found = call_full(c, STRRCHR, [text, ch, 0, 0, 0, 0, 0, 0])?;
    if found == 0 {
        Ok(u64::MAX)
    } else {
        let text2 = lw(c, this_full as u32);
        Ok(sx((found as u32).wrapping_sub(text2 as u32)))
    }
}

// --- cBXString_FindStr (0x318ce8). ------------------------------------------------------------

/// `int cBXString_FindStr(cBXString* self, const char* needle, int start)` (0x318ce8): `strstr`
/// over `self->str + start`; returns the byte offset of the match or `-1`.
pub fn bx_string_find_str(
    c: &mut Cpu,
    this_full: u64,
    needle_full: u64,
    start_full: u64,
) -> R<u64> {
    let text = lw(c, this_full as u32);
    let at = sx((text as u32).wrapping_add(start_full as u32));
    let found = call_full(c, STRSTR, [at, needle_full, 0, 0, 0, 0, 0, 0])?;
    if found == 0 {
        Ok(u64::MAX)
    } else {
        let text2 = lw(c, this_full as u32);
        Ok(sx((found as u32).wrapping_sub(text2 as u32)))
    }
}

// --- cBXString_MakeLower (0x318d90). ----------------------------------------------------------

/// `void cBXString_MakeLower(cBXString* self)` (0x318d90): detach with `CopyBeforeWrite`, then
/// lowercase every character whose byte-class entry at `0x00499c81 + (signed char)` has bit 1.
pub fn bx_string_make_lower(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(
        c,
        BXSTRING_COPY_BEFORE_WRITE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let text = lw(c, this_full as u32);
    let len = lw(c, (text as u32).wrapping_add(LENGTH_BACK));
    let mut remaining = sx((len as u32).wrapping_sub(1));
    if (remaining as i64) >= 0 {
        let mut p = text as u32;
        loop {
            let ch = c.lb(p);
            remaining = sx((remaining as u32).wrapping_sub(1));
            let idx = sx((ch as u32).wrapping_add(CTYPE_TABLE));
            let lower = sx((ch as u32).wrapping_add(0x20));
            let class = (c.lbu(idx as u32) as u32) & 1;
            let out = if class == 0 { ch } else { lower };
            c.sb(p, out);
            let more = (remaining as i64) >= 0;
            p = sx(p.wrapping_add(1)) as u32;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, MAKE_LOWER_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- cBXString_ReplaceChar (0x318df8). --------------------------------------------------------

/// `void cBXString_ReplaceChar(cBXString* self, char from, char to)` (0x318df8): detach with
/// `CopyBeforeWrite`, then replace every `from` byte with `to` in place.
pub fn bx_string_replace_char(c: &mut Cpu, this_full: u64, from_full: u64, to_full: u64) -> R<()> {
    let from = signed_char(from_full);
    let to = signed_char(to_full);
    call_full(
        c,
        BXSTRING_COPY_BEFORE_WRITE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let text = lw(c, this_full as u32);
    let len = lw(c, (text as u32).wrapping_add(LENGTH_BACK));
    let mut remaining = sx((len as u32).wrapping_sub(1));
    if (remaining as i64) >= 0 {
        let mut p = text as u32;
        loop {
            let ch = c.lb(p);
            if ch == from {
                c.sb(p, to);
            }
            remaining = sx((remaining as u32).wrapping_sub(1));
            let more = (remaining as i64) >= 0;
            p = sx(p.wrapping_add(1)) as u32;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, REPLACE_CHAR_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- cBXString_ctor_char_count (0x318eb8). ----------------------------------------------------

/// `cBXString* cBXString_ctor_char_count(cBXString* self, char ch, int n)` (0x318eb8): point
/// `self` at the shared empty string; when the whole 64-bit `n` is positive, `AllocBuffer` on
/// `self` and `memset` its text to the low byte of `ch`. Returns the whole incoming `self`.
pub fn bx_string_ctor_char_count(c: &mut Cpu, this_full: u64, ch_full: u64, n_full: u64) -> R<u64> {
    let empty_at = gp_empty(c);
    let empty = lw(c, empty_at);
    let this = this_full as u32;
    let ch = signed_char(ch_full);
    let skip = (n_full as i64) <= 0;
    c.sw(this, empty);
    if !skip {
        call_full(
            c,
            BXSTRING_ALLOC_BUFFER,
            [this_full, n_full, 0, 0, 0, 0, 0, 0],
        )?;
        let text = lw(c, this);
        call_full(c, MEMSET, [text, ch, n_full, 0, 0, 0, 0, 0])?;
    }
    Ok(this_full)
}

// --- cBXString_assign_char (0x318f20). --------------------------------------------------------

/// `cBXString* cBXString_assign_char(cBXString* self, char ch)` (0x318f20): assign the
/// one-character stack string to `self` through `AssignCopy`; returns the whole incoming `self`.
pub fn bx_string_assign_char(c: &mut Cpu, this_full: u64, ch_full: u64) -> R<u64> {
    with_stack(c, ASSIGN_CHAR_FRAME, |c, frame| -> R<u64> {
        c.sb(frame, ch_full);
        call_full(
            c,
            BXSTRING_ASSIGN_COPY,
            [this_full, 1, sx(frame), 0, 0, 0, 0, 0],
        )?;
        Ok(this_full)
    })
}

// --- cBXString_MidFrom (0x318f58). ------------------------------------------------------------

/// `cBXString* cBXString_MidFrom(cBXString* self, cBXString* other, int start)` (0x318f58):
/// assign the substring of `other` from `start` to its end as `Mid(self, other, start,
/// len - start)`; returns the whole incoming `self`.
pub fn bx_string_mid_from(c: &mut Cpu, this_full: u64, other_full: u64, start_full: u64) -> R<u64> {
    let text = lw(c, other_full as u32);
    let len = lw(c, (text as u32).wrapping_add(LENGTH_BACK));
    let count = sx((len as u32).wrapping_sub(start_full as u32));
    call_full(
        c,
        BXSTRING_MID,
        [this_full, other_full, start_full, count, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cBXString_Mid (0x318f90). -----------------------------------------------------------------

/// `cBXString* cBXString_Mid(cBXString* self, const cBXString* other, int start, int count)`
/// (0x318f90): construct `self` as `count` characters of `other` from `start` (negative values
/// are 0; the end is clamped to the length; a start past the end gives an empty string). The
/// whole 64-bit lanes are compared signed, the end `start + count` wraps at 32 bits. Returns the
/// whole incoming `self`.
pub fn bx_string_mid(
    c: &mut Cpu,
    this_full: u64,
    other_full: u64,
    start_full: u64,
    count_full: u64,
) -> R<u64> {
    let take0 = if (count_full as i64) > -1 {
        count_full
    } else {
        0
    };
    let start = if (start_full as i64) > -1 {
        start_full
    } else {
        0
    };
    let text = lw(c, other_full as u32) as u32;
    let len = lw(c, text.wrapping_sub(8));
    let end = sx((start as u32).wrapping_add(take0 as u32));
    let mut take = take0;
    if (len as i64) < (end as i64) {
        take = sx((len as u32).wrapping_sub(start as u32));
    }
    let count = if (len as i64) < (start as i64) {
        0
    } else {
        take
    };
    let tmp = bx_string_alloc_copy_value(c, text, count, start, 0)?;
    bx_string_temp_into(c, this_full, tmp)?;
    Ok(this_full)
}

// --- cBXString_SpanIncluding (0x319120). ------------------------------------------------------

/// `cBXString* cBXString_SpanIncluding(cBXString* self, const cBXString* other, const char*
/// accept)` (0x319120): assign `Left(self, other, strspn(other->str, accept))`; returns the whole
/// incoming `self`.
pub fn bx_string_span_including(
    c: &mut Cpu,
    this_full: u64,
    other_full: u64,
    accept_full: u64,
) -> R<u64> {
    let text = lw(c, other_full as u32);
    let count = call_full(c, STRSPN, [text, accept_full, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        BXSTRING_LEFT,
        [this_full, other_full, count, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cBXString_SpanExcluding (0x319170). ------------------------------------------------------

/// `cBXString* cBXString_SpanExcluding(cBXString* self, const cBXString* other, const char*
/// reject)` (0x319170): assign `Left(self, other, strcspn(other->str, reject))`; returns the
/// whole incoming `self`.
pub fn bx_string_span_excluding(
    c: &mut Cpu,
    this_full: u64,
    other_full: u64,
    reject_full: u64,
) -> R<u64> {
    let text = lw(c, other_full as u32);
    let count = call_full(c, STRCSPN, [text, reject_full, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        BXSTRING_LEFT,
        [this_full, other_full, count, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cBXString_Format (0x3194a8). -------------------------------------------------------------

/// `int cBXString_printf(cBXString* self, const char* fmt, ...)` (0x3194a8): spill the six
/// integer varargs (`a2`..`t3` at `sp+0x50`..`sp+0x78`) and the four float varargs (`f12`, `f14`,
/// `f16`, `f18` at `sp+0x40`..`sp+0x4c`) into the old `0x80` frame and call `FormatV(self, fmt,
/// sp+0x50)`; returns `FormatV`'s `v0`.
pub fn bx_string_format(
    c: &mut Cpu,
    this_full: u64,
    fmt_full: u64,
    gpr: [u64; 6],
    fpr: [u32; 4],
) -> R<u64> {
    with_stack(c, FORMAT_FRAME, |c, frame| -> R<u64> {
        c.sd(frame.wrapping_add(0x50), gpr[0]);
        c.sd(frame.wrapping_add(0x58), gpr[1]);
        c.sd(frame.wrapping_add(0x60), gpr[2]);
        c.sd(frame.wrapping_add(0x68), gpr[3]);
        c.sd(frame.wrapping_add(0x70), gpr[4]);
        c.sd(frame.wrapping_add(0x78), gpr[5]);
        c.sw(frame.wrapping_add(0x40), fpr[0] as u64);
        c.sw(frame.wrapping_add(0x44), fpr[1] as u64);
        c.sw(frame.wrapping_add(0x48), fpr[2] as u64);
        c.sw(frame.wrapping_add(0x4c), fpr[3] as u64);
        let ap = sx(frame.wrapping_add(0x50));
        call_full(
            c,
            BXSTRING_FORMAT_V,
            [this_full, fmt_full, ap, 0, 0, 0, 0, 0],
        )
    })
}

// --- cBXString_TrimRight (0x3194f0). ----------------------------------------------------------

/// `void cBXString_TrimRight(cBXString* self)` (0x3194f0): detach with `CopyBeforeWrite`, scan
/// for the trailing whitespace run (byte-class bit 3), NUL-terminate at its start and store the
/// shortened length when there is one.
pub fn bx_string_trim_right(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(
        c,
        BXSTRING_COPY_BEFORE_WRITE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let text = lw(c, this_full as u32);
    let mut p = text as u32;
    let mut end: u32 = 0;
    let first = c.lb(p);
    let mut byte = c.lbu(p) as u32;
    if first != 0 {
        loop {
            if end == 0 {
                end = p;
            }
            let shifted = sx(byte << 24);
            let signed = ((shifted as u32) as i32 >> 24) as u32;
            let idx = sx(signed.wrapping_add(CTYPE_TABLE));
            p = sx(p.wrapping_add(1)) as u32;
            let next = c.lb(p);
            let class = (c.lbu(idx as u32) as u32) & 8;
            byte = c.lbu(p) as u32;
            if class == 0 {
                end = 0;
            }
            if next == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, TRIM_RIGHT_LOOP_HEAD);
            }
        }
    }
    if end != 0 {
        c.sb(end, 0);
        let text2 = lw(c, this_full as u32);
        let diff = sx(end.wrapping_sub(text2 as u32));
        c.sw((text2 as u32).wrapping_add(LENGTH_BACK), diff);
    }
    Ok(())
}

// --- cBXString_TrimLeft (0x319578). -----------------------------------------------------------

/// `void cBXString_TrimLeft(cBXString* self)` (0x319578): detach with `CopyBeforeWrite`, skip
/// the leading whitespace run (byte-class bit 3), slide the remainder (including the NUL) down
/// with `memmove` and store the shortened length.
pub fn bx_string_trim_left(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(
        c,
        BXSTRING_COPY_BEFORE_WRITE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let text = lw(c, this_full as u32);
    let mut p = text as u32;
    let first = c.lb(p);
    let first_idx = sx((first as u32).wrapping_add(CTYPE_TABLE));
    if ((c.lbu(first_idx as u32) as u32) & 8) != 0 {
        p = sx(p.wrapping_add(1)) as u32;
        loop {
            let ch = c.lb(p);
            let idx = sx((ch as u32).wrapping_add(CTYPE_TABLE));
            let class = (c.lbu(idx as u32) as u32) & 8;
            if class != 0 {
                p = sx(p.wrapping_add(1)) as u32;
                if event_due(c) {
                    deliver_event_here(c, TRIM_LEFT_LOOP_HEAD);
                }
            } else {
                break;
            }
        }
    }
    let text2 = lw(c, this_full as u32);
    let len = lw(c, (text2 as u32).wrapping_add(LENGTH_BACK));
    let skipped = sx(p.wrapping_sub(text2 as u32));
    let newlen = sx((len as u32).wrapping_sub(skipped as u32));
    let count = sx((newlen as u32).wrapping_add(1));
    call_full(c, MEMMOVE, [text2, sx(p), count, 0, 0, 0, 0, 0])?;
    let v1 = lw(c, this_full as u32);
    c.sw((v1 as u32).wrapping_add(LENGTH_BACK), newlen);
    Ok(())
}

// --- cBXString_FormatV (0x3191c0). ------------------------------------------------------------

/// First jump-table class (`0x48d860`, char minus `'F'`): only length modifiers skip a char.
fn format_v_table1_skip(index: u32) -> bool {
    matches!(index, 0 | 6 | 8 | 0x22 | 0x26)
}

#[derive(Clone, Copy)]
enum FormatVItem {
    Float,
    Int,
    Count,
    None,
}

/// Second jump-table class (`0x48d900`, char minus `'G'`).
fn format_v_table2_class(index: u32) -> FormatVItem {
    match index {
        0 | 30 | 31 | 32 => FormatVItem::Float,
        17 | 29 | 34 | 40 | 41 | 46 | 49 => FormatVItem::Int,
        39 => FormatVItem::Count,
        _ => FormatVItem::None,
    }
}

/// The size scan of `cBXString_FormatV`: the buffer length (`max_len`, NUL included) that
/// `fmt` with the argument list `ap` can need. `frame` is the two-word `strtol` end-pointer
/// scratch of the old frame (`frame+0`, `frame+4`).
fn format_v_scan(c: &mut Cpu, frame: u32, fmt_full: u64, ap_full: u64) -> R<u32> {
    let mut p = fmt_full as u32;
    let mut max_len: u32 = 1;
    let mut ap_cursor = ap_full as u32;
    if c.lb(p) != 0 {
        loop {
            let ch0 = c.lb(p);
            if ch0 != 0x25 {
                max_len = max_len.wrapping_add(1);
            } else {
                p = p.wrapping_add(1);
                let next = c.lb(p);
                if next == 0x25 {
                    max_len = max_len.wrapping_add(1);
                } else {
                    let mut width: i64 = 0;
                    let mut precision: i64 = 0;
                    let mut width_from_arg = false;
                    if next != 0 {
                        let mut ch = next as i64;
                        loop {
                            if ch == 0x23 {
                                max_len = max_len.wrapping_add(2);
                                p = p.wrapping_add(1);
                            } else if ch == 0x2a {
                                ap_cursor = ap_cursor.wrapping_add(8);
                                width_from_arg = true;
                                width = lw(c, ap_cursor.wrapping_sub(8)) as i64;
                                p = p.wrapping_add(1);
                            } else if ch == 0x2d || ch == 0x2b || ch == 0x30 || ch == 0x20 {
                                p = p.wrapping_add(1);
                            } else {
                                break;
                            }
                            let back = c.lb(p);
                            if back == 0 {
                                break;
                            }
                            ch = back as i64;
                            if event_due(c) {
                                deliver_event_here(c, FORMAT_V_FLAG_HEAD);
                            }
                        }
                    }
                    if !width_from_arg {
                        c.sw(frame, 0);
                        let a0 = sx(p);
                        let a1 = sx(frame);
                        let v = call_full(c, STRTOL, [a0, a1, 10, 0, 0, 0, 0, 0])?;
                        p = lw(c, frame) as u32;
                        width = ((v as u32) as i32) as i64;
                    }
                    let after_width = c.lb(p);
                    if after_width as i64 == 0x2e {
                        p = p.wrapping_add(1);
                        let star = c.lb(p);
                        if star as i64 == 0x2a {
                            ap_cursor = ap_cursor.wrapping_add(8);
                            p = p.wrapping_add(1);
                            precision = lw(c, ap_cursor.wrapping_sub(8)) as i64;
                        } else {
                            c.sw(frame.wrapping_add(4), 0);
                            let a0 = sx(p);
                            let a1 = sx(frame | 4);
                            let v = call_full(c, STRTOL, [a0, a1, 10, 0, 0, 0, 0, 0])?;
                            p = lw(c, frame.wrapping_add(4)) as u32;
                            precision = ((v as u32) as i32) as i64;
                        }
                    }
                    let spec = c.lbu(p) as u8;
                    let rel = (spec.wrapping_sub(0x46) as i8) as i64;
                    if (rel as u64) < 0x27 && format_v_table1_skip(rel as u32) {
                        p = p.wrapping_add(1);
                    }
                    let ch = c.lb(p) as i64;
                    let mut item_len: u64 = 0;
                    if ch == 0x53 || ch == 0x73 {
                        ap_cursor = ap_cursor.wrapping_add(8);
                        let arg = lw(c, ap_cursor.wrapping_sub(8));
                        let v = call_full(c, STRLEN, [arg, 0, 0, 0, 0, 0, 0, 0])?;
                        item_len = if (v as i64) > 0 { v } else { 1 };
                    } else if ch == 0x43 || ch == 0x63 {
                        item_len = 2;
                        ap_cursor = ap_cursor.wrapping_add(8);
                    }
                    if item_len != 0 {
                        if !(width < item_len as i64) {
                            item_len = width as u64;
                        }
                        if precision != 0 && !((item_len as i64) < precision) {
                            item_len = precision as u64;
                        }
                    } else {
                        let spec2 = c.lbu(p) as u8;
                        let rel2 = (spec2.wrapping_sub(0x47) as i8) as i64;
                        if (rel2 as u64) < 0x32 {
                            match format_v_table2_class(rel2 as u32) {
                                FormatVItem::Float => {
                                    let sum = sx((width as u32).wrapping_add(precision as u32));
                                    let base: i64 = 0x80;
                                    let keep = (sum as i64) < base;
                                    ap_cursor = ap_cursor.wrapping_add(8);
                                    item_len = if keep { base as u64 } else { sum };
                                }
                                FormatVItem::Int => {
                                    let sum = sx((width as u32).wrapping_add(precision as u32));
                                    let base: i64 = 0x20;
                                    let keep = (sum as i64) < base;
                                    ap_cursor = ap_cursor.wrapping_add(8);
                                    item_len = if keep { base as u64 } else { sum };
                                }
                                FormatVItem::Count => {
                                    ap_cursor = ap_cursor.wrapping_add(8);
                                }
                                FormatVItem::None => {}
                            }
                        }
                    }
                    max_len = max_len.wrapping_add(item_len as u32);
                }
            }
            p = p.wrapping_add(1);
            if c.lb(p) == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FORMAT_V_SCAN_HEAD);
            }
        }
    }
    Ok(max_len)
}

/// `cBXString_FormatV` as a value: the text `vsprintf(fmt, ap)` produces (without its NUL) as an
/// owned byte string. The size scan is the old one; the text is formatted into a buffer lent
/// from the stack for that single `vsprintf` call, so no `cBXString` is read or written.
pub fn bx_string_format_v_value(c: &mut Cpu, fmt_full: u64, ap_full: u64) -> R<Vec<u8>> {
    let max_len = with_stack(c, FORMAT_V_FRAME, |c, frame| {
        format_v_scan(c, frame, fmt_full, ap_full)
    })?;
    let bytes = (max_len.wrapping_add(15)) & !15;
    with_stack(c, bytes.max(16), |c, buf| -> R<Vec<u8>> {
        call_full(c, VSPRINTF, [sx(buf), fmt_full, ap_full, 0, 0, 0, 0, 0])?;
        let mut text = Vec::new();
        for i in 0..bytes {
            let b = c.lbu(buf.wrapping_add(i)) as u8;
            if b == 0 {
                break;
            }
            text.push(b);
        }
        Ok(text)
    })
}

/// `void cBXString_FormatV(cBXString* self, const char* fmt, va_list ap)` (0x3191c0): scan `fmt`
/// estimating the formatted size (flags, `*` and digit widths/precisions through `strtol`,
/// length-modifier table, `c/C/s/S` chain with `strlen`, and the float/int/count table), then
/// `GetBuffer(self, maxLen)`, `vsprintf(self->str, fmt, ap)` and `ReleaseBuffer(self, -1)`.
/// Returns `ReleaseBuffer`'s live `v0`.
pub fn bx_string_format_v(c: &mut Cpu, this_full: u64, fmt_full: u64, ap_full: u64) -> R<u64> {
    with_stack(c, FORMAT_V_FRAME, |c, frame| -> R<u64> {
        let max_len = format_v_scan(c, frame, fmt_full, ap_full)?;
        call_full(
            c,
            BXSTRING_GET_BUFFER,
            [this_full, sx(max_len), 0, 0, 0, 0, 0, 0],
        )?;
        let text = lw(c, this_full as u32);
        call_full(c, VSPRINTF, [text, fmt_full, ap_full, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            BXSTRING_RELEASE_BUFFER,
            [this_full, u64::MAX, 0, 0, 0, 0, 0, 0],
        )
    })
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

pub(crate) fn a_bx_string_concat_in_place(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_concat_in_place(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

pub(crate) fn a_bx_string_free_extra(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_free_extra(c, arg64(c, 0));
    done_void(c, ra, r);
}

pub(crate) fn a_bx_string_mid(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_mid(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_bx_string_append_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_append_char(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_bx_string_get_buffer_set_length(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_get_buffer_set_length(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_bx_string_lock_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_lock_buffer(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_bx_string_find_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_find_char(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_bx_string_find_one_of(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_find_one_of(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_bx_string_reverse_find(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_reverse_find(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_bx_string_find_str(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_find_str(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_bx_string_make_lower(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_make_lower(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_bx_string_replace_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_replace_char(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_bx_string_ctor_char_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_ctor_char_count(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_bx_string_assign_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_assign_char(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_bx_string_mid_from(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_mid_from(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_bx_string_span_including(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_span_including(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_bx_string_span_excluding(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_span_excluding(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_bx_string_format(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fpr = [
        c.f[12] as u32,
        c.f[14] as u32,
        c.f[16] as u32,
        c.f[18] as u32,
    ];
    let r = bx_string_format(
        c,
        arg64(c, 0),
        arg64(c, 1),
        [
            arg64(c, 2),
            arg64(c, 3),
            arg64(c, 4),
            arg64(c, 5),
            arg64(c, 6),
            arg64(c, 7),
        ],
        fpr,
    );
    done_u64(c, ra, r);
}

fn a_bx_string_trim_right(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_trim_right(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_bx_string_trim_left(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_trim_left(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_bx_string_format_v(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bx_string_format_v(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_8968, a_bx_string_append_char, "cBXString_AppendChar"),
    (
        0x0031_8af8,
        a_bx_string_get_buffer_set_length,
        "cBXString_GetBufferSetLength",
    ),
    (0x0031_8bc0, a_bx_string_lock_buffer, "cBXString_LockBuffer"),
    (0x0031_8c18, a_bx_string_find_char, "cBXString_FindChar"),
    (0x0031_8c60, a_bx_string_find_one_of, "cBXString_FindOneOf"),
    (
        0x0031_8ca0,
        a_bx_string_reverse_find,
        "cBXString_ReverseFind",
    ),
    (0x0031_8ce8, a_bx_string_find_str, "cBXString_FindStr"),
    (0x0031_8d90, a_bx_string_make_lower, "cBXString_MakeLower"),
    (
        0x0031_8df8,
        a_bx_string_replace_char,
        "cBXString_ReplaceChar",
    ),
    (
        0x0031_8eb8,
        a_bx_string_ctor_char_count,
        "cBXString_ctor_char_count",
    ),
    (
        0x0031_8f20,
        a_bx_string_assign_char,
        "cBXString_assign_char",
    ),
    (0x0031_8f58, a_bx_string_mid_from, "cBXString_MidFrom"),
    (
        0x0031_9120,
        a_bx_string_span_including,
        "cBXString_SpanIncluding",
    ),
    (
        0x0031_9170,
        a_bx_string_span_excluding,
        "cBXString_SpanExcluding",
    ),
    (0x0031_94a8, a_bx_string_format, "cBXString_Format"),
    (0x0031_94f0, a_bx_string_trim_right, "cBXString_TrimRight"),
    (0x0031_9578, a_bx_string_trim_left, "cBXString_TrimLeft"),
    (0x0031_91c0, a_bx_string_format_v, "cBXString_FormatV"),
    (
        0x0031_8830,
        a_bx_string_concat_in_place,
        "cBXString_ConcatInPlace",
    ),
    (0x0031_8b40, a_bx_string_free_extra, "cBXString_FreeExtra"),
    (0x0031_8f90, a_bx_string_mid, "cBXString_Mid"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `bxstring_2`).
    const GATE: u32 = DATA + 0x41a0;
    const MAGIC: u32 = 0x5e29_0006;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_GETBUF: u32 = CFG;
    const CFG_ALLOC: u32 = CFG + 0x04;
    const CFG_FMTV_RET: u32 = CFG + 0x08;
    const CFG_JOURNAL: u32 = CFG + 0x20;
    const CFG_COPY_FMT: u32 = CFG + 0x30;
    const SELF: u32 = FIX + 0x1000;
    const OTHER: u32 = FIX + 0x1100;
    const BUF: u32 = FIX + 0x2000;
    const BUF2: u32 = FIX + 0x3000;
    const STRSRC: u32 = FIX + 0x5000;
    const FMT: u32 = FIX + 0x6000;
    const ARGS: u32 = FIX + 0x6400;
    const ACCEPT: u32 = FIX + 0x6800;
    const EMPTY_STRING: u32 = 0x0048_dcd4;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put_bytes(c: &mut Cpu, a: u32, bs: &[u8]) {
        for (i, b) in bs.iter().enumerate() {
            c.bus.write8(a + i as u32, *b);
        }
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), 0);
        }
    }

    fn string_obj(c: &mut Cpu, obj: u32, buf: u32, refcount: u32, len: u32, cap: u32) {
        put32(c, obj, buf);
        put32(c, buf.wrapping_sub(0xc), refcount);
        put32(c, buf.wrapping_sub(8), len);
        put32(c, buf.wrapping_sub(4), cap);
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

    macro_rules! gated {
        ($c:ident, $name:ident, $gen:path) => {
            if $c.bus.read32(GATE) != MAGIC {
                return fall_back($c, prev_cell($name), $gen);
            }
        };
    }

    #[inline]
    fn ret(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    fn cstr_len(c: &mut Cpu, ptr: u32) -> u32 {
        let mut n = 0u32;
        while n < 0x200 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
            n += 1;
        }
        n
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_get_buffer(c: &mut Cpu) {
        gated!(c, fake_get_buffer, ssx3_ee::s10::f_003189d0__generated);
        let this = c.g[A0][0] as u32;
        let buf = c.bus.read32(CFG_GETBUF);
        c.sw(this, buf as u64);
        c.g[V0][0] = buf as u64;
        ret(c);
    }

    fn fake_concat_in_place(c: &mut Cpu) {
        gated!(c, fake_concat_in_place, ssx3_ee::s10::f_00318830__generated);
        let ptr = c.g[A2][0] as u32;
        let b = c.bus.read8(ptr) as u32;
        c.bus.write32(CFG_JOURNAL, b);
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_copy_before_write(c: &mut Cpu) {
        gated!(
            c,
            fake_copy_before_write,
            ssx3_ee::s10::f_00318120__generated
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_alloc_buffer(c: &mut Cpu) {
        gated!(c, fake_alloc_buffer, ssx3_ee::s10::f_00318040__generated);
        let this = c.g[A0][0] as u32;
        let buf = c.bus.read32(CFG_ALLOC);
        c.bus.write32(this, buf);
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_assign_copy(c: &mut Cpu) {
        gated!(c, fake_assign_copy, ssx3_ee::s10::f_003183d8__generated);
        let ptr = c.g[A2][0] as u32;
        let b = c.bus.read8(ptr) as u32;
        c.bus.write32(CFG_JOURNAL, b);
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_mid(c: &mut Cpu) {
        gated!(c, fake_mid, ssx3_ee::s10::f_00318f90__generated);
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_left(c: &mut Cpu) {
        gated!(c, fake_left, ssx3_ee::s10::f_003190a8__generated);
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_format_v(c: &mut Cpu) {
        gated!(c, fake_format_v, ssx3_ee::s10::f_003191c0__generated);
        let ap = c.g[A2][0] as u32;
        let mut h: u64 = 0;
        for i in 0..6u32 {
            let w = c.bus.read64(ap.wrapping_add(8 * i));
            h = h.wrapping_mul(0x100_0000_01b3).wrapping_add(w);
        }
        for i in 0..4u32 {
            let w = c.bus.read32(ap.wrapping_sub(0x10).wrapping_add(4 * i)) as u64;
            h = h.wrapping_mul(0x100_0000_01b3).wrapping_add(w);
        }
        c.bus.write64(CFG_JOURNAL, h);
        c.g[V0][0] = c.bus.read32(CFG_FMTV_RET) as u64;
        ret(c);
    }

    fn fake_release_buffer(c: &mut Cpu) {
        gated!(c, fake_release_buffer, ssx3_ee::s10::f_00318a88__generated);
        c.g[V0][0] = c.bus.read32(CFG_FMTV_RET) as u64;
        ret(c);
    }

    fn fake_memset(c: &mut Cpu) {
        gated!(c, fake_memset, ssx3_ee::s15::f_00416210__generated);
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let n = u32::min(c.g[A2][0] as u32, 0x400);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        c.g[V0][0] = dst as u64;
        ret(c);
    }

    fn fake_memmove(c: &mut Cpu) {
        gated!(c, fake_memmove, ssx3_ee::s15::f_0041610c__generated);
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x800);
        let tmp: Vec<u8> = (0..n).map(|i| c.bus.read8(src.wrapping_add(i))).collect();
        for (i, b) in tmp.into_iter().enumerate() {
            c.bus.write8(dst.wrapping_add(i as u32), b);
        }
        c.g[V0][0] = dst as u64;
        ret(c);
    }

    fn fake_strlen(c: &mut Cpu) {
        gated!(c, fake_strlen, ssx3_ee::s15::f_00416810__generated);
        let ptr = c.g[A0][0] as u32;
        let n = cstr_len(c, ptr);
        c.g[V0][0] = n as u64;
        ret(c);
    }

    fn fake_strtol(c: &mut Cpu) {
        gated!(c, fake_strtol, ssx3_ee::s15::f_0041e9e0__generated);
        let start = c.g[A0][0] as u32;
        let endp = c.g[A1][0] as u32;
        let mut p = start;
        let mut guard = 0u32;
        while guard < 8 && matches!(c.bus.read8(p), b' ' | b'\t') {
            p = p.wrapping_add(1);
            guard += 1;
        }
        let mut neg = false;
        match c.bus.read8(p) {
            b'-' => {
                neg = true;
                p = p.wrapping_add(1);
            }
            b'+' => p = p.wrapping_add(1),
            _ => {}
        }
        let mut val: u64 = 0;
        let mut digits = 0u32;
        while digits < 8 {
            let b = c.bus.read8(p);
            if !b.is_ascii_digit() {
                break;
            }
            val = val.wrapping_mul(10).wrapping_add((b - b'0') as u64);
            p = p.wrapping_add(1);
            digits += 1;
        }
        let end = if digits == 0 { start } else { p };
        if endp != 0 {
            c.bus.write32(endp, end);
        }
        let v = if neg {
            (val as i64).wrapping_neg() as u64
        } else {
            val
        };
        c.g[V0][0] = v;
        ret(c);
    }

    fn fake_vsprintf(c: &mut Cpu) {
        gated!(c, fake_vsprintf, ssx3_ee::s15::f_004186c8__generated);
        if c.bus.read32(CFG_COPY_FMT) != 0 {
            let (dst, src) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let mut i = 0;
            loop {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
                i += 1;
            }
        }
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_strchr(c: &mut Cpu) {
        gated!(c, fake_strchr, ssx3_ee::s15::f_00416404__generated);
        let ptr = c.g[A0][0] as u32;
        let ch = c.g[A1][0] as u8;
        let mut p = ptr;
        let mut res = 0u32;
        let mut guard = 0u32;
        loop {
            let b = c.bus.read8(p);
            if b == ch {
                res = p;
                break;
            }
            if b == 0 || guard >= 0x200 {
                break;
            }
            p = p.wrapping_add(1);
            guard += 1;
        }
        c.g[V0][0] = res as u64;
        ret(c);
    }

    fn fake_strpbrk(c: &mut Cpu) {
        gated!(c, fake_strpbrk, ssx3_ee::s15::f_0041ac40__generated);
        let text = c.g[A0][0] as u32;
        let set = c.g[A1][0] as u32;
        let mut p = text;
        let mut res = 0u32;
        let mut guard = 0u32;
        loop {
            let b = c.bus.read8(p);
            if b == 0 || guard >= 0x200 {
                break;
            }
            let mut q = set;
            let mut qguard = 0u32;
            loop {
                let s = c.bus.read8(q);
                if s == 0 || qguard >= 0x100 {
                    break;
                }
                if s == b {
                    res = p;
                    break;
                }
                q = q.wrapping_add(1);
                qguard += 1;
            }
            if res != 0 {
                break;
            }
            p = p.wrapping_add(1);
            guard += 1;
        }
        c.g[V0][0] = res as u64;
        ret(c);
    }

    fn fake_strrchr(c: &mut Cpu) {
        gated!(c, fake_strrchr, ssx3_ee::s15::f_0041acc0__generated);
        let ptr = c.g[A0][0] as u32;
        let ch = c.g[A1][0] as u8;
        let mut p = ptr;
        let mut res = 0u32;
        let mut guard = 0u32;
        loop {
            let b = c.bus.read8(p);
            if b == ch {
                res = p;
            }
            if b == 0 || guard >= 0x200 {
                break;
            }
            p = p.wrapping_add(1);
            guard += 1;
        }
        c.g[V0][0] = res as u64;
        ret(c);
    }

    fn fake_strstr(c: &mut Cpu) {
        gated!(c, fake_strstr, ssx3_ee::s15::f_0041ad80__generated);
        let hay = c.g[A0][0] as u32;
        let needle = c.g[A1][0] as u32;
        let mut res = 0u32;
        let nlen = cstr_len(c, needle);
        let mut p = hay;
        let mut guard = 0u32;
        loop {
            if guard >= 0x200 {
                break;
            }
            let mut i = 0u32;
            let mut ok = true;
            while i < nlen {
                if c.bus.read8(p.wrapping_add(i)) != c.bus.read8(needle.wrapping_add(i)) {
                    ok = false;
                    break;
                }
                i += 1;
            }
            if ok {
                res = p;
                break;
            }
            if c.bus.read8(p) == 0 {
                break;
            }
            p = p.wrapping_add(1);
            guard += 1;
        }
        c.g[V0][0] = res as u64;
        ret(c);
    }

    fn fake_strspn(c: &mut Cpu) {
        gated!(c, fake_strspn, ssx3_ee::s15::f_0041ad10__generated);
        let text = c.g[A0][0] as u32;
        let accept = c.g[A1][0] as u32;
        let mut n = 0u32;
        while n < 0x200 {
            let b = c.bus.read8(text.wrapping_add(n));
            if b == 0 {
                break;
            }
            let mut q = accept;
            let mut found = false;
            let mut guard = 0u32;
            loop {
                let s = c.bus.read8(q);
                if s == 0 || guard >= 0x100 {
                    break;
                }
                if s == b {
                    found = true;
                    break;
                }
                q = q.wrapping_add(1);
                guard += 1;
            }
            if !found {
                break;
            }
            n += 1;
        }
        c.g[V0][0] = n as u64;
        ret(c);
    }

    fn fake_strcspn(c: &mut Cpu) {
        gated!(c, fake_strcspn, ssx3_ee::s15::f_0041ab08__generated);
        let text = c.g[A0][0] as u32;
        let reject = c.g[A1][0] as u32;
        let mut n = 0u32;
        while n < 0x200 {
            let b = c.bus.read8(text.wrapping_add(n));
            if b == 0 {
                break;
            }
            let mut q = reject;
            let mut found = false;
            let mut guard = 0u32;
            loop {
                let s = c.bus.read8(q);
                if s == 0 || guard >= 0x100 {
                    break;
                }
                if s == b {
                    found = true;
                    break;
                }
                q = q.wrapping_add(1);
                guard += 1;
            }
            if found {
                break;
            }
            n += 1;
        }
        c.g[V0][0] = n as u64;
        ret(c);
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        macro_rules! hook_one {
            ($module:ident, $slot:ident, $fake:ident) => {
                hook(
                    addr_of_mut!(ssx3_ee::$module::$slot),
                    $fake,
                    prev_cell($fake),
                );
            };
        }
        hook_one!(s10, OVERRIDE_003189D0, fake_get_buffer);
        hook_one!(s10, OVERRIDE_00318830, fake_concat_in_place);
        hook_one!(s10, OVERRIDE_00318120, fake_copy_before_write);
        hook_one!(s10, OVERRIDE_00318040, fake_alloc_buffer);
        hook_one!(s10, OVERRIDE_003183D8, fake_assign_copy);
        hook_one!(s10, OVERRIDE_00318F90, fake_mid);
        hook_one!(s10, OVERRIDE_003190A8, fake_left);
        hook_one!(s10, OVERRIDE_003191C0, fake_format_v);
        hook_one!(s10, OVERRIDE_00318A88, fake_release_buffer);
        hook_one!(s15, OVERRIDE_00416210, fake_memset);
        hook_one!(s15, OVERRIDE_0041610C, fake_memmove);
        hook_one!(s15, OVERRIDE_00416810, fake_strlen);
        hook_one!(s15, OVERRIDE_0041E9E0, fake_strtol);
        hook_one!(s15, OVERRIDE_004186C8, fake_vsprintf);
        hook_one!(s15, OVERRIDE_00416404, fake_strchr);
        hook_one!(s15, OVERRIDE_0041AC40, fake_strpbrk);
        hook_one!(s15, OVERRIDE_0041ACC0, fake_strrchr);
        hook_one!(s15, OVERRIDE_0041AD80, fake_strstr);
        hook_one!(s15, OVERRIDE_0041AD10, fake_strspn);
        hook_one!(s15, OVERRIDE_0041AB08, fake_strcspn);
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        clear(c, CFG, 0x10);
        put32(c, CFG_GETBUF, BUF);
        put32(c, CFG_ALLOC, BUF2);
        put32(c, CFG_FMTV_RET, 0x1234);
        clear(c, CFG_JOURNAL, 8);
        put32(c, GAME_GP.wrapping_add(GP_EMPTY_STRING), EMPTY_STRING);
        arm(c);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- cBXString_AppendChar. -----------------------------------------------------------------
    // Branches: none (one ConcatInPlace call, self, len 1, stack char buffer). The fake journals
    // the char byte read through a2; whole 64-bit self and char lanes with high bits vary.

    pair!(
        old_append_char,
        new_append_char,
        ssx3_ee::s10::f_00318968__generated,
        a_bx_string_append_char
    );

    #[test]
    fn bx_string_append_char_boundary() {
        fakes::boundary(old_append_char, new_append_char, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8968);
            let ch = [0x51u8, 0, 0x7f, 0xff][seed as usize % 4] as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ch;
        });
    }

    // --- cBXString_GetBufferSetLength. ---------------------------------------------------------
    // Branches: none (GetBuffer then length header store, NUL store, reloaded text return). The
    // length keeps varied high 64-bit bits while its low word stays 0..7.

    pair!(
        old_get_buffer_set_length,
        new_get_buffer_set_length,
        ssx3_ee::s10::f_00318af8__generated,
        a_bx_string_get_buffer_set_length
    );

    #[test]
    fn bx_string_get_buffer_set_length_boundary() {
        fakes::boundary(
            old_get_buffer_set_length,
            new_get_buffer_set_length,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_8af8);
                clear(c, SELF, 4);
                clear(c, BUF.wrapping_sub(0x10), 0x40);
                let len = high_bits(&mut r, seed) | (seed % 8) as u64;
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = len;
            },
        );
    }

    // --- cBXString_LockBuffer. -----------------------------------------------------------------
    // Branches: none (GetBuffer(self, 0), refcount -1 store, GetBuffer's v0 returned).

    pair!(
        old_lock_buffer,
        new_lock_buffer,
        ssx3_ee::s10::f_00318bc0__generated,
        a_bx_string_lock_buffer
    );

    #[test]
    fn bx_string_lock_buffer_boundary() {
        fakes::boundary(old_lock_buffer, new_lock_buffer, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8bc0);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- cBXString_FindChar. -------------------------------------------------------------------
    // Branches: found (offset from text) and missing (-1), including the terminator byte, the
    // byte at start, and the two high bytes that only match through the sign-extended char.

    pair!(
        old_find_char,
        new_find_char,
        ssx3_ee::s10::f_00318c18__generated,
        a_bx_string_find_char
    );

    #[test]
    fn bx_string_find_char_boundary() {
        fakes::boundary(old_find_char, new_find_char, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8c18);
            let start = (seed / 6 % 12) as u32;
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            string_obj(c, SELF, BUF, 1, 11, 0x20);
            put_bytes(c, BUF, b"he\x80lo w\xe9rld\0");
            let ch = match seed % 6 {
                0 => b'l',
                1 => b'z',
                2 => 0,
                3 => c.bus.read8(BUF.wrapping_add(start)),
                4 => 0x80,
                _ => 0xe9,
            } as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ch;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | start as u64;
        });
    }

    // --- cBXString_FindOneOf. ------------------------------------------------------------------
    // Branches: found and missing (strpbrk), including empty sets and sets whose first hit is a
    // high byte.

    pair!(
        old_find_one_of,
        new_find_one_of,
        ssx3_ee::s10::f_00318c60__generated,
        a_bx_string_find_one_of
    );

    #[test]
    fn bx_string_find_one_of_boundary() {
        fakes::boundary(old_find_one_of, new_find_one_of, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8c60);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            clear(c, ACCEPT, 0x10);
            string_obj(c, SELF, BUF, 1, 11, 0x20);
            put_bytes(c, BUF, b"he\x80lo w\xe9rld\0");
            let sets: [&[u8]; 4] = [b"aeiou", b"xyz", b"", b"\xe9\x80"];
            put_bytes(c, ACCEPT, sets[seed as usize % 4]);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ACCEPT as u64;
        });
    }

    // --- cBXString_ReverseFind. ----------------------------------------------------------------
    // Branches: found (last match offset) and missing (-1), including terminator and high bytes.

    pair!(
        old_reverse_find,
        new_reverse_find,
        ssx3_ee::s10::f_00318ca0__generated,
        a_bx_string_reverse_find
    );

    #[test]
    fn bx_string_reverse_find_boundary() {
        fakes::boundary(old_reverse_find, new_reverse_find, 30, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8ca0);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            string_obj(c, SELF, BUF, 1, 11, 0x20);
            put_bytes(c, BUF, b"he\x80lo w\xe9rld\0");
            let ch = [b'l', b'z', 0, 0x80, 0xe9][seed as usize % 5] as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ch;
        });
    }

    // --- cBXString_FindStr. --------------------------------------------------------------------
    // Branches: found and missing (strstr), present/missing/empty/overlapping needles, high-byte
    // needles and starts 0..11 (including starts past the match).

    pair!(
        old_find_str,
        new_find_str,
        ssx3_ee::s10::f_00318ce8__generated,
        a_bx_string_find_str
    );

    #[test]
    fn bx_string_find_str_boundary() {
        fakes::boundary(old_find_str, new_find_str, 30, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8ce8);
            let start = (seed / 5 % 9) as u32;
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            clear(c, ACCEPT, 0x10);
            string_obj(c, SELF, BUF, 1, 11, 0x20);
            put_bytes(c, BUF, b"he\x80lo w\xe9rld\0");
            let needles: [&[u8]; 5] = [b"w\xe9rld", b"xyz", b"", b"o w", b"\x80l"];
            put_bytes(c, ACCEPT, needles[seed as usize % 5]);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ACCEPT as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | start as u64;
        });
    }

    // --- cBXString_MakeLower. ------------------------------------------------------------------
    // Branches: length 0 skips the loop; lengths 1..12 run it; lowercase/uppercase/digit/space and
    // high bytes whose sign-extended class entries have or lack bit 1. Event delivery is not
    // scheduled (60 Hz boundary; native code charges no cycles).

    pair_void!(
        old_make_lower,
        new_make_lower,
        ssx3_ee::s10::f_00318d90__generated,
        a_bx_string_make_lower
    );

    #[test]
    fn bx_string_make_lower_boundary() {
        fakes::boundary(old_make_lower, new_make_lower, 26, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8d90);
            let len = seed % 13;
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            string_obj(c, SELF, BUF, 1, len, 0x20);
            let pat = b"aB \x80Zq9!\x87\x88\xffMx";
            for i in 0..len {
                put8(c, BUF + i, pat[(seed / 13 + i) as usize % pat.len()]);
            }
            for &ch in pat.iter() {
                let idx = CTYPE_TABLE.wrapping_add(ch as i8 as i32 as u32);
                let bits = if ch.is_ascii_uppercase() || ch == 0x80 || ch == 0x87 {
                    1
                } else {
                    0
                };
                put8(c, idx, bits);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- cBXString_ReplaceChar. ----------------------------------------------------------------
    // Branches: length 0 skips the loop; lengths 1..12 run it; matching and non-matching `from`,
    // including high bytes that match only as sign-extended bytes and extra register bits.

    pair_void!(
        old_replace_char,
        new_replace_char,
        ssx3_ee::s10::f_00318df8__generated,
        a_bx_string_replace_char
    );

    #[test]
    fn bx_string_replace_char_boundary() {
        fakes::boundary(old_replace_char, new_replace_char, 52, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8df8);
            let len = seed % 13;
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            string_obj(c, SELF, BUF, 1, len, 0x20);
            let base = b"hel\x80o w\xe9rl\x80d";
            for i in 0..len {
                put8(c, BUF + i, base[i as usize]);
            }
            let from = [b'l', b'z', 0x80, 0xe9][seed as usize / 13 % 4] as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | from;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | 0xd8;
        });
    }

    // --- cBXString_ctor_char_count. ------------------------------------------------------------
    // Branches: whole 64-bit n <= 0 (zero, canonical negative, high-word negative with positive
    // low word) skips AllocBuffer/memset; positive n runs them, including a high-word-only count
    // whose low 32 bits are zero.

    pair!(
        old_ctor_char_count,
        new_ctor_char_count,
        ssx3_ee::s10::f_00318eb8__generated,
        a_bx_string_ctor_char_count
    );

    #[test]
    fn bx_string_ctor_char_count_boundary() {
        fakes::boundary(old_ctor_char_count, new_ctor_char_count, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8eb8);
            clear(c, SELF, 4);
            clear(c, BUF2.wrapping_sub(0x10), 0x40);
            let ch = [b'A', 0x7f, 0, 0xff][seed as usize % 4] as u64;
            let n = match seed % 6 {
                0 => 0u64,
                1 => 0xffff_ffff_ffff_fffbu64,
                2 => 0xffff_ffff_0000_0005u64,
                3 => 1 + (seed / 6) as u64,
                4 => 2 + (seed / 6 % 6) as u64,
                _ => 0x1_0000_0000u64,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ch;
            c.g[A2][0] = n;
        });
    }

    // --- cBXString_assign_char. ----------------------------------------------------------------
    // Branches: none (AssignCopy with self, 1 and the stack char buffer). The fake journals the
    // byte read through a2.

    pair!(
        old_assign_char,
        new_assign_char,
        ssx3_ee::s10::f_00318f20__generated,
        a_bx_string_assign_char
    );

    #[test]
    fn bx_string_assign_char_boundary() {
        fakes::boundary(old_assign_char, new_assign_char, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8f20);
            let ch = [b'k', 0, 0x80, 0xfe][seed as usize / 3 % 4] as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ch;
        });
    }

    // --- cBXString_MidFrom. --------------------------------------------------------------------
    // Branches: none (Mid called with the 32-bit sign-extended length - start count and the whole
    // incoming self/other/start lanes).

    pair!(
        old_mid_from,
        new_mid_from,
        ssx3_ee::s10::f_00318f58__generated,
        a_bx_string_mid_from
    );

    #[test]
    fn bx_string_mid_from_boundary() {
        fakes::boundary(old_mid_from, new_mid_from, 20, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8f58);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            let len = [0u32, 5, 11, 0xffff_ffff, 0x8000_000b][seed as usize % 5];
            string_obj(c, OTHER, BUF, 1, len, 0x20);
            let start =
                [0u64, 2, 11, 0xffff_ffff_ffff_fffdu64, 0x1_0000_0002u64][seed as usize / 4 % 5];
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | OTHER as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | start;
        });
    }

    // --- cBXString_SpanIncluding. --------------------------------------------------------------
    // Branches: none (strspn then Left, forwarding the whole 64-bit count).

    pair!(
        old_span_including,
        new_span_including,
        ssx3_ee::s10::f_00319120__generated,
        a_bx_string_span_including
    );

    #[test]
    fn bx_string_span_including_boundary() {
        fakes::boundary(old_span_including, new_span_including, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9120);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            clear(c, ACCEPT, 0x10);
            let srcs: [&[u8]; 4] = [b"aa\x80abb", b"\x80\x80b", b"", b"ab\xe9abc"];
            let src = srcs[seed as usize % 4];
            string_obj(c, OTHER, BUF, 1, src.len() as u32, 0x20);
            put_bytes(c, BUF, src);
            let sets: [&[u8]; 6] = [b"a", b"ab", b"z", b"", b"a\x80", b"\xe9ab"];
            put_bytes(c, ACCEPT, sets[seed as usize / 4 % 6]);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | OTHER as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | ACCEPT as u64;
        });
    }

    // --- cBXString_SpanExcluding. --------------------------------------------------------------
    // Branches: none (strcspn then Left, forwarding the whole 64-bit count).

    pair!(
        old_span_excluding,
        new_span_excluding,
        ssx3_ee::s10::f_00319170__generated,
        a_bx_string_span_excluding
    );

    #[test]
    fn bx_string_span_excluding_boundary() {
        fakes::boundary(old_span_excluding, new_span_excluding, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9170);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            clear(c, ACCEPT, 0x10);
            let srcs: [&[u8]; 4] = [b"aa\x80abb", b"\x80\x80b", b"", b"ab\xe9abc"];
            let src = srcs[seed as usize % 4];
            string_obj(c, OTHER, BUF, 1, src.len() as u32, 0x20);
            put_bytes(c, BUF, src);
            let sets: [&[u8]; 6] = [b"a", b"z", b"", b"ab", b"\x80", b"\xe9z"];
            put_bytes(c, ACCEPT, sets[seed as usize / 4 % 6]);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | OTHER as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | ACCEPT as u64;
        });
    }

    // --- cBXString_Format. ---------------------------------------------------------------------
    // Branches: none (straight spill of six integer and four float varargs, then FormatV). The
    // fake FormatV hashes all ten spilled words into CFG_JOURNAL so RAM comparison checks the
    // whole layout.

    pair!(
        old_format,
        new_format,
        ssx3_ee::s10::f_003194a8__generated,
        a_bx_string_format
    );

    #[test]
    fn bx_string_format_boundary() {
        fakes::boundary(old_format, new_format, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_94a8);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | FMT as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            c.f[14] = r.next_u32();
            c.f[16] = r.next_u32();
            c.f[18] = r.next_u32();
        });
    }

    // --- cBXString_TrimRight. ------------------------------------------------------------------
    // Branches: empty string skips the scan; non-empty scans with end candidate kept/cleared by
    // class bit 8; end != 0 truncates and stores the new length, end == 0 leaves the string
    // alone. Event delivery is not scheduled (60 Hz boundary).

    pair_void!(
        old_trim_right,
        new_trim_right,
        ssx3_ee::s10::f_003194f0__generated,
        a_bx_string_trim_right
    );

    #[test]
    fn bx_string_trim_right_boundary() {
        fakes::boundary(old_trim_right, new_trim_right, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_94f0);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            let bodies: [&[u8]; 8] = [
                b"",
                b"abc",
                b"ab  \t",
                b"   ",
                b"a\x80",
                b"\x81b\x80 \x80",
                b"x\x89 y",
                b" \n\x81",
            ];
            let body = bodies[seed as usize % 8];
            string_obj(c, SELF, BUF, 1, body.len() as u32, 0x20);
            put_bytes(c, BUF, body);
            put8(c, BUF + body.len() as u32, 0);
            for b in [0u8, b' ', b'\t', b'\n', 0x80, 0x81, 0x87, 0x89, 0x8a] {
                let idx = CTYPE_TABLE.wrapping_add(b as i8 as i32 as u32);
                let bits =
                    if b == b' ' || b == b'\t' || b == b'\n' || b == 0x80 || b == 0x89 || b == 0x8a
                    {
                        8
                    } else {
                        0
                    };
                put8(c, idx, bits);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- cBXString_TrimLeft. -------------------------------------------------------------------
    // Branches: first byte non-whitespace skips the loop; leading whitespace runs of several
    // lengths (including full-string and empty body); byte-class bit 8 through sign-extended
    // high bytes; memmove slides the remainder and stores the new length.

    pair_void!(
        old_trim_left,
        new_trim_left,
        ssx3_ee::s10::f_00319578__generated,
        a_bx_string_trim_left
    );

    #[test]
    fn bx_string_trim_left_boundary() {
        fakes::boundary(old_trim_left, new_trim_left, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9578);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            let bodies: [&[u8]; 8] = [
                b"",
                b"abc",
                b"  \tabc",
                b"   ",
                b"\x80\x80x",
                b"\x81abc",
                b" \x80 \x87z",
                b"\n\x89\x8a",
            ];
            let body = bodies[seed as usize % 8];
            string_obj(c, SELF, BUF, 1, body.len() as u32, 0x20);
            put_bytes(c, BUF, body);
            put8(c, BUF + body.len() as u32, 0);
            for b in [0u8, b' ', b'\t', b'\n', 0x80, 0x81, 0x87, 0x89, 0x8a] {
                let idx = CTYPE_TABLE.wrapping_add(b as i8 as i32 as u32);
                let bits =
                    if b == b' ' || b == b'\t' || b == b'\n' || b == 0x80 || b == 0x89 || b == 0x8a
                    {
                        8
                    } else {
                        0
                    };
                put8(c, idx, bits);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- cBXString_FormatV. --------------------------------------------------------------------
    // Formats cover every jump-table class: ints (d,i,u,x,X,o,p), floats (e,f,g,G), chars (c,C),
    // strings (s,S), count (n), unknown/table-boundary (q,m,T,y), all length modifiers (F,L,N,h,l),
    // digit and '*' widths/precisions (including negative '*'), flags (-,+,space,#,0), escaped
    // %%, mixed forms, plain text, trailing bare % (scans past NUL), and the empty format. Rounds
    // vary the string length (0, 11, 3) and the '*' argument (5, -1) so strlen's zero branch and
    // both clamp directions are reached. Not reached: event back-edge delivery (60 Hz boundary).

    const FV_FMTS: [&[u8]; 52] = [
        b"%d",
        b"%x",
        b"%o",
        b"%u",
        b"%i",
        b"%p",
        b"%c",
        b"%C",
        b"%s",
        b"%S",
        b"%e",
        b"%f",
        b"%g",
        b"%G",
        b"%X",
        b"%d%n",
        b"%q",
        b"%ld",
        b"%hd",
        b"%Fd",
        b"%Nd",
        b"%Ld",
        b"%5d",
        b"%.3d",
        b"%8.3d",
        b"%.2s",
        b"%8.2s",
        b"%3s",
        b"%.0s",
        b"%*d",
        b"%.*d",
        b"%-d",
        b"%+d",
        b"% d",
        b"%#x",
        b"%05d",
        b"v=%d s=%s!",
        b"x%d%s",
        b"%d%s",
        b"%d-%d",
        b"100%%",
        b"plain",
        b"%d%",
        b"a%db",
        b"%#d",
        b"",
        b"%m",
        b"%T",
        b"%y",
        b"%40d",
        b"%200e",
        b"%5c",
    ];

    pair!(
        old_format_v,
        new_format_v,
        ssx3_ee::s10::f_003191c0__generated,
        a_bx_string_format_v
    );

    #[test]
    fn bx_string_format_v_boundary() {
        let seeds = (FV_FMTS.len() * 3) as u32;
        fakes::boundary(old_format_v, new_format_v, seeds, &|c, seed| {
            let which = seed as usize % FV_FMTS.len();
            let round = seed as usize / FV_FMTS.len();
            let mut r = prepare(c, seed, 0x0031_91c0);
            for i in 0..39u32 {
                let target = if matches!(i, 0 | 6 | 8 | 0x22 | 0x26) {
                    0x0031_9354
                } else {
                    0x0031_9358
                };
                put32(c, 0x0048_d860 + 4 * i, target);
            }
            for i in 0..50u32 {
                let target = match i {
                    0 | 30 | 31 | 32 => 0x0031_9414,
                    17 | 29 | 34 | 40 | 41 | 46 | 49 => 0x0031_9424,
                    39 => 0x0031_943c,
                    _ => 0x0031_9440,
                };
                put32(c, 0x0048_d900 + 4 * i, target);
            }
            clear(c, FMT, 0x20);
            clear(c, ARGS, 0x20);
            clear(c, STRSRC, 0x10);
            let fmt = FV_FMTS[which];
            put_bytes(c, FMT, fmt);
            put8(c, FMT + fmt.len() as u32, 0);
            let str_body: &[u8] = match round % 3 {
                0 => b"",
                1 => b"hello world",
                _ => b"abc",
            };
            put_bytes(c, STRSRC, str_body);
            put8(c, STRSRC + str_body.len() as u32, 0);
            let star_val: i64 = if round % 2 == 0 { 5 } else { -1 };
            let slot = if fmt.contains(&b'*') {
                star_val as u64
            } else {
                STRSRC as u64
            };
            for i in 0..16u32 {
                put64(c, ARGS + 8 * i, slot);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | FMT as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | ARGS as u64;
        });
    }

    // `bx_string_format_v_value` returns what `vsprintf` wrote: the gated `vsprintf` copies the
    // format text when `CFG_COPY_FMT` is set, so the value is the format itself; the size scan is
    // the one `bx_string_format_v_boundary` covers against the old body.
    #[test]
    fn bx_string_format_v_value_returns_formatted_text() {
        for (seed, fmt) in FV_FMTS.iter().enumerate() {
            let mut c = crate::difftest::fresh();
            let _ = prepare(&mut c, seed as u32, 0x0031_91c0);
            for i in 0..39u32 {
                let target = if matches!(i, 0 | 6 | 8 | 0x22 | 0x26) {
                    0x0031_9354
                } else {
                    0x0031_9358
                };
                put32(&mut c, 0x0048_d860 + 4 * i, target);
            }
            for i in 0..50u32 {
                let target = match i {
                    0 | 30 | 31 | 32 => 0x0031_9414,
                    17 | 29 | 34 | 40 | 41 | 46 | 49 => 0x0031_9424,
                    39 => 0x0031_943c,
                    _ => 0x0031_9440,
                };
                put32(&mut c, 0x0048_d900 + 4 * i, target);
            }
            put32(&mut c, CFG_COPY_FMT, 1);
            clear(&mut c, ARGS, 0x80);
            put_bytes(&mut c, FMT, fmt);
            put8(&mut c, FMT + fmt.len() as u32, 0);
            let got = bx_string_format_v_value(&mut *c, FMT as u64, ARGS as u64).unwrap();
            assert_eq!(got, fmt.to_vec(), "{:?}", String::from_utf8_lossy(fmt));
        }
    }
}
