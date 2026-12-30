//! `bxstring` (BX library), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-bxstring-1`): the cBXString refcounting, allocation, construction, assignment
//! and concatenation helpers.
//!
//! `cBXString` stays a guest object whose single field at `+0` is the text pointer; its buffer
//! header sits in front of the characters (refcount at `-0xc`, length at `-8`, capacity at `-4`).
//! Those offsets, the shared empty string `D_0048DCD4` (`gp + 0xda0` holds it), and the byte-class
//! table at `0x0049_9c81` stay in guest RAM at their real addresses. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! callees included), so the call logs match the generated bodies'. Not reproduced on purpose:
//! cycle charges, guest stack frames and saved registers, incidental void `v0` leftovers, and
//! stale argument registers for callees that ignore them. Kernel services: none.
//!
//! Owned text values (n45): typed code that holds a `cBXString` keeps its text pointer as a `u32`
//! (`bx_string_*_value`: a fresh buffer with refcount 1, or the shared empty string) instead of a
//! 4-byte guest cell. `cBXString_OpPlusStrCStr` (0x00318630) and `cBXString_OpPlusCStrStr`
//! (0x003186d0) are typed on top of them: the `ConcatCopy` temporary is a Rust value, the net of
//! `ctor_copy(self, &tmp)` + `dtor(&tmp, 2)` is inlined (the temporary's count goes up and down
//! again; only the shared-empty result takes the `AssignCStr` call, as `ctor_copy` does), and the
//! allocation, `memcpy`, `strlen` and free calls stay the same guest calls in the same order.
//!
//! `cBXString_OpPlusStrStr` (0x003185c8), `cBXString_OpPlusStrChar` (0x00318760),
//! `cBXString_OpPlusCharStr` (0x003187c8), `cBXString_GetBuffer` (0x003189d0),
//! `cBXString_Right` (0x00319028) and `cBXString_Left` (0x003190a8) are typed the same way (n47):
//! their `cBXString` temporary is a Rust text value (`bx_string_ctor_copy_value`,
//! `bx_string_alloc_copy_value`, `bx_string_dtor_value`), and the one-character buffer of the
//! two `OpPlus` char forms is a byte lent to the single `ConcatCopy` `memcpy`.
//!
//! Append on values (n47): `bx_string_assign_cstr_value` (`AssignCStr`, 0x3184e8),
//! `bx_string_concat_in_place_value` (`ConcatInPlace`, 0x318830) and
//! `bx_string_append_cstr_value` (`AppendCStr`, 0x318910) and
//! `bx_string_append_str_value` (`AppendStr`, 0x3189a0) answer the text a string has afterwards;
//! typed callers (the front-end states) keep their private `cBXString` temporaries as `u32` text
//! values with them. The pointer forms `bx_string_append_cstr` and `bx_string_concat_in_place`
//! (in `bxstring_2`) stay as they are: they keep the by-address `ConcatInPlace` call their own
//! boundary tests compare, so they are not thin wrappers of the cores.
//!

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BXSTRING_ALLOC_BUFFER: u32 = 0x0031_8040;
const BXSTRING_RELEASE: u32 = 0x0031_80b8;
const BXSTRING_COPY_BEFORE_WRITE: u32 = 0x0031_8120;
const BXSTRING_ALLOC_BEFORE_WRITE: u32 = 0x0031_8188;
const BXSTRING_ASSIGN_COPY: u32 = 0x0031_83d8;
const BXSTRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
const BXSTRING_CONCAT_IN_PLACE: u32 = 0x0031_8830;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEMCPY: u32 = 0x0041_605c;
const STRLEN: u32 = 0x0041_6810;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_0048DCD4`: the shared empty string (`0x490000 - 0x232c`).
const EMPTY_STRING: u32 = 0x0048_dcd4;
/// The `gp`-relative slot holding the shared empty string.
const GP_EMPTY_STRING: u32 = 0xda0;
/// `_ctype_ + 1` (`0x4a0000 - 0x637f`): bit 1 lowercase, bit 3 whitespace.
const CTYPE_TABLE: u32 = 0x0049_9c81;

/// Buffer header words in front of the characters (`text - 0xc`, `text - 8`, `text - 4`).
const REFCOUNT_BACK: u32 = 0xffff_fff4;
const LENGTH_BACK: u32 = 0xffff_fff8;
const CAPACITY_BACK: u32 = 0xffff_fffc;

/// Loop back-edge head of `cBXString_MakeUpper`'s character loop.
const MAKE_UPPER_LOOP_HEAD: u32 = 0x0031_8d58;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn lw(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

#[inline]
fn gp_empty(c: &Cpu) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(GP_EMPTY_STRING)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- cBXString_ctor_copy (0x317fe8). ----------------------------------------------------------

/// `cBXString* cBXString_ctor_copy(cBXString* self, const cBXString* other)` (0x317fe8): when
/// `other`'s buffer has a negative reference count, point `self` at the shared empty string and
/// assign `other`'s text into it; otherwise share `other`'s buffer and increment its reference
/// count. Returns the whole incoming `self`.
pub fn bx_string_ctor_copy(c: &mut Cpu, this_full: u64, other_full: u64) -> R<u64> {
    let this = this_full as u32;
    let other = other_full as u32;
    let text = lw(c, other);
    let rc = lw(c, (text as u32).wrapping_add(REFCOUNT_BACK));
    if (rc as i64) < 0 {
        let empty = lw(c, gp_empty(c));
        c.sw(this, empty);
        let other_text = lw(c, other);
        call_full(
            c,
            BXSTRING_ASSIGN_CSTR,
            [this_full, other_text, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        c.sw(this, text);
        let rc2 = lw(c, (text as u32).wrapping_add(REFCOUNT_BACK));
        let next = sx((rc2 as u32).wrapping_add(1));
        c.sw((text as u32).wrapping_add(REFCOUNT_BACK), next);
    }
    Ok(this_full)
}

// --- cBXString_AllocBuffer (0x318040). --------------------------------------------------------

/// `void cBXString_AllocBuffer(cBXString* self, int size)` (0x318040): a zero size points the
/// string at the shared empty string; otherwise allocate `size + 0xd` bytes with
/// `operator_new_named(size + 0xd, 0x48d850, 0x20000000, 0)`, write the header (refcount 1,
/// length `size`, capacity `size`), point `self` past the header and terminate the characters.
pub fn bx_string_alloc_buffer(c: &mut Cpu, this_full: u64, size_full: u64) -> R<()> {
    let this = this_full as u32;
    if size_full == 0 {
        let empty = lw(c, gp_empty(c));
        c.sw(this, empty);
    } else {
        let size = size_full as u32;
        let alloc_size = sx(size.wrapping_add(0xd));
        let p = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [alloc_size, 0x0048_d850, 0x2000_0000, 0, 0, 0, 0, 0],
        )?;
        let p_low = p as u32;
        c.sw(p_low, 1);
        let text = p_low.wrapping_add(0xc);
        c.sw(this, text as u64);
        let end = sx(text.wrapping_add(size));
        c.sb(end as u32, 0);
        c.sw(p_low.wrapping_add(8), size_full);
        c.sw(p_low.wrapping_add(4), size_full);
    }
    Ok(())
}

// --- cBXString_Release (0x3180b8). ------------------------------------------------------------

/// `void cBXString_Release(cBXString* self)` (0x3180b8): drop the buffer's reference count and
/// free its block (buffer - 0xc) at zero; a released string becomes the shared empty string. A
/// string already on the shared empty string is left alone.
pub fn bx_string_release(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let text = lw(c, this);
    if text != sx(EMPTY_STRING) {
        let rc = lw(c, (text as u32).wrapping_add(REFCOUNT_BACK));
        let next = sx((rc as u32).wrapping_sub(1));
        let live = next != 0;
        c.sw((text as u32).wrapping_add(REFCOUNT_BACK), next);
        if !live {
            let cur = lw(c, this);
            let block = sx((cur as u32).wrapping_sub(0xc));
            if block != 0 {
                call_full(c, EA_MEM_FREE, [block, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
        let empty = lw(c, gp_empty(c));
        c.sw(this, empty);
    }
    Ok(())
}

// --- cBXString_CopyBeforeWrite (0x318120). ----------------------------------------------------

/// `void cBXString_CopyBeforeWrite(cBXString* self)` (0x318120): when the buffer's reference count
/// is not below 2 (shared), release it, allocate a private buffer of the old length, and copy the
/// old length + 1 bytes (including the terminator) into it.
pub fn bx_string_copy_before_write(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let buf = lw(c, this);
    let rc = lw(c, (buf as u32).wrapping_add(REFCOUNT_BACK));
    if (rc as i64) < 2 {
        return Ok(());
    }
    call_full(c, BXSTRING_RELEASE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let len = lw(c, (buf as u32).wrapping_add(LENGTH_BACK));
    call_full(c, BXSTRING_ALLOC_BUFFER, [this_full, len, 0, 0, 0, 0, 0, 0])?;
    let len2 = lw(c, (buf as u32).wrapping_add(LENGTH_BACK));
    let count = sx((len2 as u32).wrapping_add(1));
    let dst = lw(c, this);
    call_full(c, MEMCPY, [dst, buf, count, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cBXString_AllocBeforeWrite (0x318188). ---------------------------------------------------

/// `void cBXString_AllocBeforeWrite(cBXString* self, int needed)` (0x318188): rebuild the buffer
/// (release, then allocate `needed`) when it is shared (`refcount >= 2`) or, for a unique buffer
/// (`refcount < 2`), when its capacity is below the whole 64-bit `needed`.
pub fn bx_string_alloc_before_write(c: &mut Cpu, this_full: u64, needed_full: u64) -> R<()> {
    let this = this_full as u32;
    let buf = lw(c, this);
    let rc = lw(c, (buf as u32).wrapping_add(REFCOUNT_BACK));
    let unique = (rc as i64) < 2;
    let rebuild = if !unique {
        true
    } else {
        let cap = lw(c, (buf as u32).wrapping_add(CAPACITY_BACK));
        (cap as i64) < (needed_full as i64)
    };
    if rebuild {
        call_full(c, BXSTRING_RELEASE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            BXSTRING_ALLOC_BUFFER,
            [this_full, needed_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- cBXString_AllocCopy (0x3181e8). ----------------------------------------------------------

/// `void cBXString_AllocCopy(src, dst, count, start, extra)` (0x3181e8): allocate `count + extra`
/// characters on `dst` and copy `count` characters from `src`'s text at `start`; a zero 32-bit sum
/// points `dst` at the shared empty string.
pub fn bx_string_alloc_copy(
    c: &mut Cpu,
    src_full: u64,
    dst_full: u64,
    count_full: u64,
    start_full: u64,
    extra_full: u64,
) -> R<()> {
    let total = sx((count_full as u32).wrapping_add(extra_full as u32));
    if total != 0 {
        call_full(
            c,
            BXSTRING_ALLOC_BUFFER,
            [dst_full, total, 0, 0, 0, 0, 0, 0],
        )?;
        let src = lw(c, src_full as u32);
        let dst = lw(c, dst_full as u32);
        let src_off = sx((src as u32).wrapping_add(start_full as u32));
        call_full(c, MEMCPY, [dst, src_off, count_full, 0, 0, 0, 0, 0])?;
    } else {
        let empty = lw(c, gp_empty(c));
        c.sw(dst_full as u32, empty);
    }
    Ok(())
}

// --- cBXString_dtor (0x318260). ---------------------------------------------------------------

/// `void cBXString_dtor(cBXString* self, int flags)` (0x318260): drop the character buffer's
/// reference count, free its block at zero (unless on the shared empty string) and delete the
/// object when `flags & 1` is set.
pub fn bx_string_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let text = lw(c, this);
    if text != sx(EMPTY_STRING) {
        let rc = lw(c, (text as u32).wrapping_add(REFCOUNT_BACK));
        let next = sx((rc as u32).wrapping_sub(1));
        let alive = (next as i64) > 0;
        c.sw((text as u32).wrapping_add(REFCOUNT_BACK), next);
        if !alive {
            let cur = lw(c, this);
            let block = sx((cur as u32).wrapping_sub(0xc));
            if block != 0 {
                call_full(c, EA_MEM_FREE, [block, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
    }
    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cBXString_ctor_cstr (0x3182d8). ----------------------------------------------------------

/// `cBXString* cBXString_ctor_cstr(cBXString* self, const char* str)` (0x3182d8): point `self` at
/// the shared empty string, then when `str` is non-null and `strlen(str)` is nonzero allocate that
/// many characters and copy `str` into them. Returns the whole incoming `self`.
pub fn bx_string_ctor_cstr(c: &mut Cpu, this_full: u64, str_full: u64) -> R<u64> {
    let this = this_full as u32;
    let empty = lw(c, gp_empty(c));
    c.sw(this, empty);
    let len = if str_full == 0 {
        0
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?
    };
    if len != 0 {
        call_full(c, BXSTRING_ALLOC_BUFFER, [this_full, len, 0, 0, 0, 0, 0, 0])?;
        let dst = lw(c, this);
        call_full(c, MEMCPY, [dst, str_full, len, 0, 0, 0, 0, 0])?;
    }
    Ok(this_full)
}

// --- cBXString_ctor_cstr_n (0x318350). --------------------------------------------------------

/// `cBXString* cBXString_ctor_cstr_n(cBXString* self, const char* str, int n)` (0x318350): point
/// `self` at the shared empty string; if the unsigned 64-bit `n` is below `strlen(str)` copy `n`
/// characters, otherwise call `strlen` again and copy that length. Returns the whole incoming
/// `self`.
pub fn bx_string_ctor_cstr_n(c: &mut Cpu, this_full: u64, str_full: u64, n_full: u64) -> R<u64> {
    let this = this_full as u32;
    let empty = lw(c, gp_empty(c));
    c.sw(this, empty);
    let len1 = call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?;
    let len = if n_full < len1 {
        n_full
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?
    };
    if len != 0 {
        call_full(c, BXSTRING_ALLOC_BUFFER, [this_full, len, 0, 0, 0, 0, 0, 0])?;
        let dst = lw(c, this);
        call_full(c, MEMCPY, [dst, str_full, len, 0, 0, 0, 0, 0])?;
    }
    Ok(this_full)
}

// --- cBXString_AssignCopy (0x3183d8). ---------------------------------------------------------

/// `void cBXString_AssignCopy(cBXString* self, int len, const char* str)` (0x3183d8): make room
/// with `AllocBeforeWrite`, then unless `self` is on the shared empty buffer copy `len` bytes from
/// `str`, store `len` as the buffer length and terminate.
pub fn bx_string_assign_copy(c: &mut Cpu, this_full: u64, len_full: u64, str_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(
        c,
        BXSTRING_ALLOC_BEFORE_WRITE,
        [this_full, len_full, 0, 0, 0, 0, 0, 0],
    )?;
    let text = lw(c, this);
    if text != sx(EMPTY_STRING) {
        call_full(c, MEMCPY, [text, str_full, len_full, 0, 0, 0, 0, 0])?;
        let v1 = lw(c, this);
        c.sw((v1 as u32).wrapping_add(LENGTH_BACK), len_full);
        let v0 = lw(c, this);
        let end = sx((v0 as u32).wrapping_add(len_full as u32));
        c.sb(end as u32, 0);
    }
    Ok(())
}

// --- cBXString_assign (0x318448). -------------------------------------------------------------

/// `cBXString& cBXString::operator=(const cBXString& other)` (0x318448): identical buffers return
/// `self`; otherwise share `other`'s buffer (release, point at it, increment its refcount) when
/// both headers are writable or when `self` is on the shared empty string and `other` is writable,
/// and copy through `AssignCopy` otherwise. Returns the whole incoming `self`.
pub fn bx_string_assign(c: &mut Cpu, this_full: u64, other_full: u64) -> R<u64> {
    let this = this_full as u32;
    let other = other_full as u32;
    let lhs = lw(c, this);
    let rhs = lw(c, other);
    if lhs == rhs {
        return Ok(this_full);
    }
    let lhs_rc = lw(c, (lhs as u32).wrapping_add(REFCOUNT_BACK));

    let copy = if (lhs_rc as i64) >= 0 {
        let rhs_rc = lw(c, (rhs as u32).wrapping_add(REFCOUNT_BACK));
        (rhs_rc as i64) < 0
    } else if lhs != sx(EMPTY_STRING) {
        true
    } else {
        let rhs_rc = lw(c, (rhs as u32).wrapping_add(REFCOUNT_BACK));
        (rhs_rc as i64) < 0
    };
    if copy {
        let rhs_text = lw(c, other);
        let len = lw(c, (rhs_text as u32).wrapping_add(LENGTH_BACK));
        call_full(
            c,
            BXSTRING_ASSIGN_COPY,
            [this_full, len, rhs_text, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(c, BXSTRING_RELEASE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let rhs_text = lw(c, other);
        c.sw(this, rhs_text);
        let rc = lw(c, (rhs_text as u32).wrapping_add(REFCOUNT_BACK));
        let next = sx((rc as u32).wrapping_add(1));
        c.sw((rhs_text as u32).wrapping_add(REFCOUNT_BACK), next);
    }
    Ok(this_full)
}

// --- cBXString_ConcatCopy (0x318540). ---------------------------------------------------------

/// `void cBXString_ConcatCopy(self, len1, s1, len2, s2)` (0x318540): allocate `len1 + len2`
/// (32-bit) characters on `self` and copy the two pieces; a zero 32-bit sum allocates nothing.
pub fn bx_string_concat_copy(
    c: &mut Cpu,
    this_full: u64,
    len1_full: u64,
    s1_full: u64,
    len2_full: u64,
    s2_full: u64,
) -> R<()> {
    let total = sx((len1_full as u32).wrapping_add(len2_full as u32));
    if total != 0 {
        call_full(
            c,
            BXSTRING_ALLOC_BUFFER,
            [this_full, total, 0, 0, 0, 0, 0, 0],
        )?;
        let base = lw(c, this_full as u32);
        call_full(c, MEMCPY, [base, s1_full, len1_full, 0, 0, 0, 0, 0])?;
        let base2 = lw(c, this_full as u32);
        let dst2 = sx((base2 as u32).wrapping_add(len1_full as u32));
        call_full(c, MEMCPY, [dst2, s2_full, len2_full, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cBXString_AppendCStr (0x318910). ---------------------------------------------------------

/// `cBXString* cBXString_AppendCStr(cBXString* self, const char* str)` (0x318910): append `str`
/// in place (length 0 when `str` is null, otherwise `strlen(str)`) and return the whole incoming
/// `self`.
pub fn bx_string_append_cstr(c: &mut Cpu, this_full: u64, str_full: u64) -> R<u64> {
    let len = if str_full == 0 {
        0
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?
    };
    call_full(
        c,
        BXSTRING_CONCAT_IN_PLACE,
        [this_full, len, str_full, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cBXString_AppendStr (0x3189a0). ----------------------------------------------------------

/// `cBXString* cBXString_AppendStr(cBXString* self, cBXString** str)` (0x3189a0): append `*str`'s
/// characters, taking its length from the header at `*str - 8`, and return the whole incoming
/// `self`.
pub fn bx_string_append_str(c: &mut Cpu, this_full: u64, holder_full: u64) -> R<u64> {
    let text = lw(c, holder_full as u32);
    let len = lw(c, (text as u32).wrapping_add(LENGTH_BACK));
    call_full(
        c,
        BXSTRING_CONCAT_IN_PLACE,
        [this_full, len, text, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cBXString_ReleaseBuffer (0x318a88). ------------------------------------------------------

/// `void cBXString_ReleaseBuffer(cBXString* self, int len)` (0x318a88): detach the buffer with
/// `CopyBeforeWrite`, use `strlen` when `len` is the whole 64-bit -1, and unless on the shared
/// empty string store `len` as the buffer length and terminate there.
pub fn bx_string_release_buffer(c: &mut Cpu, this_full: u64, len_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(
        c,
        BXSTRING_COPY_BEFORE_WRITE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let mut len = len_full;
    if len_full == u64::MAX {
        let text = lw(c, this);
        len = call_full(c, STRLEN, [text, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let text = lw(c, this);
    if text != sx(EMPTY_STRING) {
        c.sw((text as u32).wrapping_add(LENGTH_BACK), len);
        let v0 = lw(c, this);
        let end = sx((v0 as u32).wrapping_add(len as u32));
        c.sb(end as u32, 0);
    }
    Ok(())
}

// --- cBXString_MakeUpper (0x318d28). ----------------------------------------------------------

/// `void cBXString_MakeUpper(cBXString* self)` (0x318d28): detach with `CopyBeforeWrite`, then
/// uppercase every character whose byte-class entry at `0x0049_9c81 + (signed char)` has bit 1,
/// checking for an event at each loop back edge.
pub fn bx_string_make_upper(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(
        c,
        BXSTRING_COPY_BEFORE_WRITE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let text = lw(c, this);
    let lenword = lw(c, (text as u32).wrapping_add(LENGTH_BACK));
    let mut remaining = sx((lenword as u32).wrapping_sub(1));
    if (remaining as i64) >= 0 {
        let mut p = text as u32;
        loop {
            let ch = c.lb(p) as u32;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let idx = sx(ch.wrapping_add(CTYPE_TABLE));
            let out = sx(ch.wrapping_sub(0x20));
            let class = (c.lbu(idx as u32) as u32) & 2;
            let res = if class == 0 { ch } else { out as u32 };
            c.sb(p, res as u64);
            let more = (remaining as i64) >= 0;
            p = p.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, MAKE_UPPER_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- cBXString_SetAt (0x318e68). --------------------------------------------------------------

/// `void cBXString_SetAt(cBXString* self, int idx, char ch)` (0x318e68): detach the buffer with
/// `CopyBeforeWrite`, then store the low byte of `ch` at `text + idx` (32-bit index).
pub fn bx_string_set_at(c: &mut Cpu, this_full: u64, idx: u32, ch: u8) -> R<()> {
    let this = this_full as u32;
    call_full(
        c,
        BXSTRING_COPY_BEFORE_WRITE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let text = lw(c, this);
    let at = sx((text as u32).wrapping_add(idx));
    c.sb(at as u32, ch as u64);
    Ok(())
}

// --- Owned text values (n45). ------------------------------------------------------------------
//
// A `cBXString` that only typed code holds is its text pointer. The functions below are the
// guest-object operations above on that value: the same guest calls (`operator_new_named`,
// `memcpy`, `strlen`, `EA_MemFree`) in the same order, the same buffer header writes, no object
// cell for a legacy callee to fill and typed code to read back.

/// `cBXString_AllocBuffer` on a value: the text of a new buffer of `size` characters (refcount 1,
/// length and capacity `size`, terminated), or the shared empty string for a zero (64-bit) size.
pub fn bx_string_alloc_buffer_value(c: &mut Cpu, size_full: u64) -> R<u32> {
    if size_full == 0 {
        return Ok(lw(c, gp_empty(c)) as u32);
    }
    let size = size_full as u32;
    let alloc_size = sx(size.wrapping_add(0xd));
    let p = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [alloc_size, 0x0048_d850, 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let p_low = p as u32;
    c.sw(p_low, 1);
    let text = p_low.wrapping_add(0xc);
    let end = sx(text.wrapping_add(size));
    c.sb(end as u32, 0);
    c.sw(p_low.wrapping_add(8), size_full);
    c.sw(p_low.wrapping_add(4), size_full);
    Ok(text)
}

/// `cBXString_ctor_cstr` on a value: the shared empty string for a null or empty `str`, else a
/// new buffer holding a copy of it.
pub fn bx_string_ctor_cstr_value(c: &mut Cpu, str_full: u64) -> R<u32> {
    let empty = lw(c, gp_empty(c)) as u32;
    let len = if str_full == 0 {
        0
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?
    };
    if len == 0 {
        return Ok(empty);
    }
    let text = bx_string_alloc_buffer_value(c, len)?;
    call_full(c, MEMCPY, [sx(text), str_full, len, 0, 0, 0, 0, 0])?;
    Ok(text)
}

/// `cBXString_ConcatCopy` on a value: `tmp0` (the temporary's initial text) when the 32-bit
/// length sum is zero, else a new buffer holding the two pieces.
pub fn bx_string_concat_copy_value(
    c: &mut Cpu,
    tmp0: u32,
    len1_full: u64,
    s1_full: u64,
    len2_full: u64,
    s2_full: u64,
) -> R<u32> {
    let total = sx((len1_full as u32).wrapping_add(len2_full as u32));
    if total == 0 {
        return Ok(tmp0);
    }
    let text = bx_string_alloc_buffer_value(c, total)?;
    call_full(c, MEMCPY, [sx(text), s1_full, len1_full, 0, 0, 0, 0, 0])?;
    let dst2 = sx(text.wrapping_add(len1_full as u32));
    call_full(c, MEMCPY, [dst2, s2_full, len2_full, 0, 0, 0, 0, 0])?;
    Ok(text)
}

/// `cBXString_Release` on a value: drop the buffer's reference (free its block at zero) and
/// answer the text the string has afterwards (the shared empty string, unless it already was).
pub fn bx_string_release_value(c: &mut Cpu, text: u32) -> R<u32> {
    if text == EMPTY_STRING {
        return Ok(text);
    }
    let rc_at = text.wrapping_add(REFCOUNT_BACK);
    let rc = lw(c, rc_at);
    let next = sx((rc as u32).wrapping_sub(1));
    let live = next != 0;
    c.sw(rc_at, next);
    if !live {
        let block = text.wrapping_sub(0xc);
        if block != 0 {
            call_full(c, EA_MEM_FREE, [sx(block), 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(lw(c, gp_empty(c)) as u32)
}

/// `cBXString_CopyBeforeWrite` on a value: the text the string has afterwards: itself when its
/// buffer is not shared (reference count below 2), else a private copy of the old length (the old
/// buffer released first, the length read back from it as the original does).
pub fn bx_string_copy_before_write_value(c: &mut Cpu, text: u32) -> R<u32> {
    let rc = lw(c, text.wrapping_add(REFCOUNT_BACK));
    if (rc as i64) < 2 {
        return Ok(text);
    }
    bx_string_release_value(c, text)?;
    let len = lw(c, text.wrapping_add(LENGTH_BACK));
    let new_text = bx_string_alloc_buffer_value(c, len)?;
    let len2 = lw(c, text.wrapping_add(LENGTH_BACK));
    let count = sx((len2 as u32).wrapping_add(1));
    call_full(c, MEMCPY, [sx(new_text), sx(text), count, 0, 0, 0, 0, 0])?;
    Ok(new_text)
}

/// `cBXString_MakeUpper` on a value: detach with `CopyBeforeWrite`, uppercase every character
/// whose byte-class entry has bit 1 in place, and answer the (possibly new) text.
pub fn bx_string_make_upper_value(c: &mut Cpu, text: u32) -> R<u32> {
    let text = bx_string_copy_before_write_value(c, text)?;
    let lenword = lw(c, text.wrapping_add(LENGTH_BACK));
    let mut remaining = sx((lenword as u32).wrapping_sub(1));
    if (remaining as i64) >= 0 {
        let mut p = text;
        loop {
            let ch = c.lb(p) as u32;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let idx = sx(ch.wrapping_add(CTYPE_TABLE));
            let out = sx(ch.wrapping_sub(0x20));
            let class = (c.lbu(idx as u32) as u32) & 2;
            let res = if class == 0 { ch } else { out as u32 };
            c.sb(p, res as u64);
            let more = (remaining as i64) >= 0;
            p = p.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, MAKE_UPPER_LOOP_HEAD);
            }
        }
    }
    Ok(text)
}

/// `cBXString_dtor(&s, 2)` on a value: drop the buffer's reference and free its block when the
/// count is no longer positive (nothing for the shared empty string, never a delete).
pub fn bx_string_dtor_value(c: &mut Cpu, text: u32) -> R<()> {
    if text != EMPTY_STRING {
        let rc_at = text.wrapping_add(REFCOUNT_BACK);
        let rc = lw(c, rc_at);
        let next = sx((rc as u32).wrapping_sub(1));
        let alive = (next as i64) > 0;
        c.sw(rc_at, next);
        if !alive {
            let block = text.wrapping_sub(0xc);
            if block != 0 {
                call_full(c, EA_MEM_FREE, [sx(block), 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
    }
    Ok(())
}

/// `cBXString_AssignCopy` on a value: make room for `len` characters (`AllocBeforeWrite`: rebuild
/// when shared or too small), then unless the string is the shared empty one copy `len` bytes
/// from `str_full`, store the length and terminate. Answers the new text.
pub fn bx_string_assign_copy_value(c: &mut Cpu, text: u32, len_full: u64, str_full: u64) -> R<u32> {
    let rc = lw(c, text.wrapping_add(REFCOUNT_BACK));
    let rebuild = if (rc as i64) >= 2 {
        true
    } else {
        let cap = lw(c, text.wrapping_add(CAPACITY_BACK));
        (cap as i64) < (len_full as i64)
    };
    let mut cur = text;
    if rebuild {
        bx_string_release_value(c, text)?;
        cur = bx_string_alloc_buffer_value(c, len_full)?;
    }
    if cur != EMPTY_STRING {
        call_full(c, MEMCPY, [sx(cur), str_full, len_full, 0, 0, 0, 0, 0])?;
        c.sw(cur.wrapping_add(LENGTH_BACK), len_full);
        let end = sx(cur.wrapping_add(len_full as u32));
        c.sb(end as u32, 0);
    }
    Ok(cur)
}

/// `cBXString::operator=` on values: the text `dst` has after being assigned `src` (share the
/// buffer and count it, or copy through `AssignCopy` when a header is not writable).
pub fn bx_string_assign_value(c: &mut Cpu, dst: u32, src: u32) -> R<u32> {
    if dst == src {
        return Ok(dst);
    }
    let lhs_rc = lw(c, dst.wrapping_add(REFCOUNT_BACK));

    let copy = if (lhs_rc as i64) >= 0 {
        let rhs_rc = lw(c, src.wrapping_add(REFCOUNT_BACK));
        (rhs_rc as i64) < 0
    } else if dst != EMPTY_STRING {
        true
    } else {
        let rhs_rc = lw(c, src.wrapping_add(REFCOUNT_BACK));
        (rhs_rc as i64) < 0
    };
    if copy {
        let len = lw(c, src.wrapping_add(LENGTH_BACK));
        bx_string_assign_copy_value(c, dst, len, sx(src))
    } else {
        bx_string_release_value(c, dst)?;
        let rc = lw(c, src.wrapping_add(REFCOUNT_BACK));
        let next = sx((rc as u32).wrapping_add(1));
        c.sw(src.wrapping_add(REFCOUNT_BACK), next);
        Ok(src)
    }
}

/// `cBXString_ctor_copy(&new, &other)` on a value: the text the new string gets from `other`'s
/// text. A buffer with a non-negative count is shared (count up); a negative count (the shared
/// empty string) goes through `AssignCStr` on a one-call cell, as `ctor_copy` does.
pub fn bx_string_ctor_copy_value(c: &mut Cpu, text: u32) -> R<u32> {
    let rc = lw(c, text.wrapping_add(REFCOUNT_BACK));
    if (rc as i64) < 0 {
        let empty = lw(c, gp_empty(c)) as u32;
        // A one-word `cBXString` cell holding the empty text, lent to `AssignCStr`, which fills it.
        lend(c, 0x10, |c, cell| {
            c.sw(cell, sx(empty));
            call_full(
                c,
                BXSTRING_ASSIGN_CSTR,
                [sx(cell), sx(text), 0, 0, 0, 0, 0, 0],
            )?;
            Ok(lw(c, cell) as u32)
        })
    } else {
        let rc2 = lw(c, text.wrapping_add(REFCOUNT_BACK));
        c.sw(
            text.wrapping_add(REFCOUNT_BACK),
            sx((rc2 as u32).wrapping_add(1)),
        );
        Ok(text)
    }
}

/// `cBXString_ctor_copy(self, &tmp)` then `cBXString_dtor(&tmp, 2)` for the temporary of an
/// `OpPlus`, on a value: the text `self` gets. A fresh buffer is shared (count up) and the
/// temporary then dropped (count down), so it stays at its count; a buffer with a negative count
/// (the shared empty string) goes through `AssignCStr` on a one-call cell, as `ctor_copy` does.
pub fn bx_string_temp_to_value(c: &mut Cpu, tmp: u32) -> R<u32> {
    let text = bx_string_ctor_copy_value(c, tmp)?;
    bx_string_dtor_value(c, tmp)?;
    Ok(text)
}

/// `cBXString_AllocCopy` on a value: the text of a new buffer of `count + extra` characters
/// (32-bit sum; the shared empty string when it is zero) holding `count` characters copied from
/// `src_text + start`.
pub fn bx_string_alloc_copy_value(
    c: &mut Cpu,
    src_text: u32,
    count_full: u64,
    start_full: u64,
    extra_full: u64,
) -> R<u32> {
    let total = sx((count_full as u32).wrapping_add(extra_full as u32));
    if total == 0 {
        return Ok(lw(c, gp_empty(c)) as u32);
    }
    let text = bx_string_alloc_buffer_value(c, total)?;
    let src_off = sx(src_text.wrapping_add(start_full as u32));
    call_full(c, MEMCPY, [sx(text), src_off, count_full, 0, 0, 0, 0, 0])?;
    Ok(text)
}

/// The same for an `OpPlus` that constructs into the guest object `this` (the register entry
/// points): `ctor_copy`'s stores go to `this`, the `AssignCStr` call gets `this`.
pub(crate) fn bx_string_temp_into(c: &mut Cpu, this_full: u64, tmp: u32) -> R<()> {
    let this = this_full as u32;
    let rc = lw(c, tmp.wrapping_add(REFCOUNT_BACK));
    if (rc as i64) < 0 {
        let empty = lw(c, gp_empty(c));
        c.sw(this, empty);
        call_full(
            c,
            BXSTRING_ASSIGN_CSTR,
            [this_full, sx(tmp), 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        c.sw(this, sx(tmp));
        let rc2 = lw(c, tmp.wrapping_add(REFCOUNT_BACK));
        c.sw(
            tmp.wrapping_add(REFCOUNT_BACK),
            sx((rc2 as u32).wrapping_add(1)),
        );
    }
    bx_string_dtor_value(c, tmp)
}

// --- cBXString_OpPlusStrCStr (0x318630). ------------------------------------------------------

/// The `ConcatCopy` temporary of `a + str`: the text of the new buffer (or the initial text,
/// `gp + 0xda0`'s shared empty string, when both parts are empty). `str` is null or a C string.
fn op_plus_str_cstr_temp(c: &mut Cpu, a_text: u32, str_full: u64) -> R<u32> {
    let tmp0 = lw(c, gp_empty(c)) as u32;
    let len2 = if str_full == 0 {
        0
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?
    };
    let len1 = lw(c, a_text.wrapping_sub(8));
    bx_string_concat_copy_value(c, tmp0, len1, sx(a_text), len2, str_full)
}

/// `a + str` on values: the text of the sum (`a_text` is the text of `a`).
pub fn bx_string_op_plus_str_cstr_value(c: &mut Cpu, a_text: u32, str_full: u64) -> R<u32> {
    let tmp = op_plus_str_cstr_temp(c, a_text, str_full)?;
    bx_string_temp_to_value(c, tmp)
}

/// `cBXString* cBXString_OpPlusStrCStr(cBXString* self, const cBXString* a, const char* str)`
/// (0x318630): construct `self` as `a + str`. Returns the whole incoming `self`.
pub fn bx_string_op_plus_str_cstr(
    c: &mut Cpu,
    this_full: u64,
    a_full: u64,
    str_full: u64,
) -> R<u64> {
    let a_text = lw(c, a_full as u32) as u32;
    let tmp = op_plus_str_cstr_temp(c, a_text, str_full)?;
    bx_string_temp_into(c, this_full, tmp)?;
    Ok(this_full)
}

// --- cBXString_OpPlusCStrStr (0x3186d0). ------------------------------------------------------

/// The `ConcatCopy` temporary of `str + b`.
fn op_plus_cstr_str_temp(c: &mut Cpu, str_full: u64, b_text: u32) -> R<u32> {
    let tmp0 = lw(c, gp_empty(c)) as u32;
    let len1 = if str_full == 0 {
        0
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?
    };
    let len2 = lw(c, b_text.wrapping_sub(8));
    bx_string_concat_copy_value(c, tmp0, len1, str_full, len2, sx(b_text))
}

/// `str + b` on values: the text of the sum (`b_text` is the text of `b`).
pub fn bx_string_op_plus_cstr_str_value(c: &mut Cpu, str_full: u64, b_text: u32) -> R<u32> {
    let tmp = op_plus_cstr_str_temp(c, str_full, b_text)?;
    bx_string_temp_to_value(c, tmp)
}

/// `cBXString* cBXString_OpPlusCStrStr(cBXString* self, const char* str, const cBXString* b)`
/// (0x3186d0): construct `self` as `str + b`. Returns the whole incoming `self`.
pub fn bx_string_op_plus_cstr_str(
    c: &mut Cpu,
    this_full: u64,
    str_full: u64,
    b_full: u64,
) -> R<u64> {
    let b_text = lw(c, b_full as u32) as u32;
    let tmp = op_plus_cstr_str_temp(c, str_full, b_text)?;
    bx_string_temp_into(c, this_full, tmp)?;
    Ok(this_full)
}

// --- cBXString_OpPlusStrStr (0x3185c8). --------------------------------------------------------

/// The `ConcatCopy` temporary of `a + b`.
fn op_plus_str_str_temp(c: &mut Cpu, a_text: u32, b_text: u32) -> R<u32> {
    let tmp0 = lw(c, gp_empty(c)) as u32;
    let len1 = lw(c, a_text.wrapping_sub(8));
    let len2 = lw(c, b_text.wrapping_sub(8));
    bx_string_concat_copy_value(c, tmp0, len1, sx(a_text), len2, sx(b_text))
}

/// `a + b` on values: the text of the sum.
pub fn bx_string_op_plus_str_str_value(c: &mut Cpu, a_text: u32, b_text: u32) -> R<u32> {
    let tmp = op_plus_str_str_temp(c, a_text, b_text)?;
    bx_string_temp_to_value(c, tmp)
}

/// `cBXString* cBXString_OpPlusStrStr(cBXString* self, cBXString* a, cBXString* b)` (0x3185c8):
/// construct `self` as `a + b`. Returns the whole incoming `self`.
pub fn bx_string_op_plus_str_str(c: &mut Cpu, this_full: u64, a_full: u64, b_full: u64) -> R<u64> {
    let a_text = lw(c, a_full as u32) as u32;
    let b_text = lw(c, b_full as u32) as u32;
    let tmp = op_plus_str_str_temp(c, a_text, b_text)?;
    bx_string_temp_into(c, this_full, tmp)?;
    Ok(this_full)
}

// --- cBXString_OpPlusStrChar (0x318760) / cBXString_OpPlusCharStr (0x3187c8). ------------------

/// `a + ch` on values: the text of the sum (`ch_full`'s low byte is the character).
pub fn bx_string_op_plus_str_char_value(c: &mut Cpu, a_text: u32, ch_full: u64) -> R<u32> {
    let tmp = op_plus_str_char_temp(c, a_text, ch_full)?;
    bx_string_temp_to_value(c, tmp)
}

fn op_plus_str_char_temp(c: &mut Cpu, a_text: u32, ch_full: u64) -> R<u32> {
    let tmp0 = lw(c, gp_empty(c)) as u32;
    // The character, lent to `ConcatCopy`'s `memcpy`.
    lend(c, 0x10, |c, buf| {
        c.sb(buf, ch_full);
        let len1 = lw(c, a_text.wrapping_sub(8));
        bx_string_concat_copy_value(c, tmp0, len1, sx(a_text), 1, sx(buf))
    })
}

/// `cBXString* cBXString_OpPlusStrChar(cBXString* self, cBXString* a, char ch)` (0x318760):
/// construct `self` as `a + ch`. Returns the whole incoming `self`.
pub fn bx_string_op_plus_str_char(
    c: &mut Cpu,
    this_full: u64,
    a_full: u64,
    ch_full: u64,
) -> R<u64> {
    let a_text = lw(c, a_full as u32) as u32;
    let tmp = op_plus_str_char_temp(c, a_text, ch_full)?;
    bx_string_temp_into(c, this_full, tmp)?;
    Ok(this_full)
}

fn op_plus_char_str_temp(c: &mut Cpu, ch_full: u64, b_text: u32) -> R<u32> {
    let tmp0 = lw(c, gp_empty(c)) as u32;
    // The character, lent to `ConcatCopy`'s `memcpy`.
    lend(c, 0x10, |c, buf| {
        c.sb(buf, ch_full);
        let len2 = lw(c, b_text.wrapping_sub(8));
        bx_string_concat_copy_value(c, tmp0, 1, sx(buf), len2, sx(b_text))
    })
}

/// `ch + b` on values: the text of the sum.
pub fn bx_string_op_plus_char_str_value(c: &mut Cpu, ch_full: u64, b_text: u32) -> R<u32> {
    let tmp = op_plus_char_str_temp(c, ch_full, b_text)?;
    bx_string_temp_to_value(c, tmp)
}

/// `cBXString* cBXString_OpPlusCharStr(cBXString* self, char ch, cBXString* b)` (0x3187c8):
/// construct `self` as `ch + b`. Returns the whole incoming `self`.
pub fn bx_string_op_plus_char_str(
    c: &mut Cpu,
    this_full: u64,
    ch_full: u64,
    b_full: u64,
) -> R<u64> {
    let b_text = lw(c, b_full as u32) as u32;
    let tmp = op_plus_char_str_temp(c, ch_full, b_text)?;
    bx_string_temp_into(c, this_full, tmp)?;
    Ok(this_full)
}

// --- cBXString_Left (0x3190a8) / cBXString_Right (0x319028). -----------------------------------

/// `cBXString* cBXString_Left(cBXString* self, const cBXString* other, int count)` (0x3190a8):
/// construct `self` as the first `count` characters of `other` (a negative count is 0, a longer
/// one is clamped to the length). Returns the whole incoming `self`.
pub fn bx_string_left(c: &mut Cpu, this_full: u64, other_full: u64, count_full: u64) -> R<u64> {
    let other = other_full as u32;
    let mut n = count_full;
    if (n as i64) >= 0 {
        let text = lw(c, other) as u32;
        let len = lw(c, text.wrapping_sub(8));
        if (len as i64) < (n as i64) {
            n = len;
        }
    } else {
        n = 0;
    }
    let text = lw(c, other) as u32;
    let tmp = bx_string_alloc_copy_value(c, text, n, 0, 0)?;
    bx_string_temp_into(c, this_full, tmp)?;
    Ok(this_full)
}

/// `cBXString* cBXString_Right(cBXString* self, const cBXString* other, int count)` (0x319028):
/// construct `self` as the last `count` characters of `other` (a negative count is 0, a longer
/// one is clamped to the length). Returns the whole incoming `self`.
pub fn bx_string_right(c: &mut Cpu, this_full: u64, other_full: u64, count_full: u64) -> R<u64> {
    let other = other_full as u32;
    let mut n = count_full;
    if (n as i64) < 0 {
        n = 0;
    } else {
        let text = lw(c, other) as u32;
        let len = lw(c, text.wrapping_sub(8));
        if (len as i64) < (n as i64) {
            n = len;
        }
    }
    let text = lw(c, other) as u32;
    let len = lw(c, text.wrapping_sub(8));
    let start = sx((len as u32).wrapping_sub(n as u32));
    let tmp = bx_string_alloc_copy_value(c, text, n, start, 0)?;
    bx_string_temp_into(c, this_full, tmp)?;
    Ok(this_full)
}

// --- cBXString_GetBuffer (0x3189d0). -----------------------------------------------------------

/// `char* cBXString_GetBuffer(cBXString* self, int size)` (0x3189d0): a writable buffer of at
/// least `size` characters. A shared buffer (count of 2 or more) or one with too little capacity
/// is replaced by a private copy of its text (`max(length, size)` capacity); the copy is made
/// against a value of the old text, which is released afterwards. Returns the (whole, sign-
/// extended) text pointer of `self`.
pub fn bx_string_get_buffer(c: &mut Cpu, this_full: u64, size_full: u64) -> R<u64> {
    let this = this_full as u32;
    let text = lw(c, this) as u32;
    let rc = lw(c, text.wrapping_add(REFCOUNT_BACK));
    let shared = (rc as i64) >= 2;
    let too_small = !shared && {
        let cap = lw(c, text.wrapping_add(CAPACITY_BACK));
        (cap as i64) < (size_full as i64)
    };
    if !(shared || too_small) {
        return Ok(lw(c, this));
    }
    let old = bx_string_ctor_copy_value(c, text)?;
    let len = lw(c, old.wrapping_add(LENGTH_BACK));
    call_full(c, BXSTRING_RELEASE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let want = if (len as i64) < (size_full as i64) {
        size_full
    } else {
        len
    };
    call_full(
        c,
        BXSTRING_ALLOC_BUFFER,
        [this_full, want, 0, 0, 0, 0, 0, 0],
    )?;
    let dst = lw(c, this);
    call_full(c, MEMCPY, [dst, sx(old), len, 0, 0, 0, 0, 0])?;
    let new_text = lw(c, this) as u32;
    c.sw(new_text.wrapping_add(LENGTH_BACK), len);
    let end_base = lw(c, this) as u32;
    let end = sx(end_base.wrapping_add(len as u32));
    c.sb(end as u32, 0);
    bx_string_dtor_value(c, old)?;
    Ok(lw(c, this))
}

// --- Append on values (n47). -------------------------------------------------------------------

/// `cBXString_AssignCStr` (0x3184e8) on a value: the text `text` has after assigning the C string
/// `str_full` (null: length 0, else `strlen`), through [`bx_string_assign_copy_value`].
pub fn bx_string_assign_cstr_value(c: &mut Cpu, text: u32, str_full: u64) -> R<u32> {
    let len = if str_full == 0 {
        0
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?
    };
    bx_string_assign_copy_value(c, text, len, str_full)
}

/// `cBXString_ConcatInPlace` (0x318830) on a value: append `len_full` characters of `str_full`
/// and answer the text the string has afterwards. A private buffer with room takes them in place
/// (`memcpy` past the length, new length, terminator; the text stays). A shared buffer, or one
/// without room, is rebuilt: the old text is kept alive by a value-held copy, the string is
/// released, `ConcatCopy` allocates the sum from the old text and the new characters, and the
/// copy is dropped (the old buffer is freed unless something else holds it).
pub fn bx_string_concat_in_place_value(
    c: &mut Cpu,
    text: u32,
    len_full: u64,
    str_full: u64,
) -> R<u32> {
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
        let released = bx_string_release_value(c, text)?;
        let old_len = lw(c, text.wrapping_add(LENGTH_BACK));
        let new_text =
            bx_string_concat_copy_value(c, released, old_len, sx(text), len_full, str_full)?;
        bx_string_dtor_value(c, old)?;
        Ok(new_text)
    } else {
        let length = lw(c, text.wrapping_add(LENGTH_BACK));
        let dst = sx(text.wrapping_add(length as u32));
        call_full(c, MEMCPY, [dst, str_full, len_full, 0, 0, 0, 0, 0])?;
        let len_now = lw(c, text.wrapping_add(LENGTH_BACK));
        c.sw(
            text.wrapping_add(LENGTH_BACK),
            sx((len_now as u32).wrapping_add(len_full as u32)),
        );
        let len_new = lw(c, text.wrapping_add(LENGTH_BACK));
        c.sb(text.wrapping_add(len_new as u32), 0);
        Ok(text)
    }
}

/// `cBXString_AppendCStr` (0x318910) on a value: append the C string `str_full` (null: nothing,
/// else `strlen` characters) and answer the text the string has afterwards.
pub fn bx_string_append_cstr_value(c: &mut Cpu, text: u32, str_full: u64) -> R<u32> {
    let len = if str_full == 0 {
        0
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?
    };
    bx_string_concat_in_place_value(c, text, len, str_full)
}

/// `cBXString_AppendStr` (0x3189a0) on values: append the characters of the string whose text is
/// `other_text` (its length from the header at `other_text - 8`, sign-extended) and answer the
/// text the string has afterwards.
pub fn bx_string_append_str_value(c: &mut Cpu, text: u32, other_text: u32) -> R<u32> {
    let len = lw(c, other_text.wrapping_add(LENGTH_BACK));
    bx_string_concat_in_place_value(c, text, len, sx(other_text))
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

fn a_bx_string_ctor_copy(c: &mut Cpu) {
    adapt(c, e_bx_string_ctor_copy)
}

fn e_bx_string_ctor_copy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_ctor_copy(c, a.d(0), a.d(1))?))
}

fn a_bx_string_alloc_buffer(c: &mut Cpu) {
    adapt(c, e_bx_string_alloc_buffer)
}

fn e_bx_string_alloc_buffer(c: &mut Cpu, a: &Args) -> Done {
    bx_string_alloc_buffer(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_bx_string_release(c: &mut Cpu) {
    adapt(c, e_bx_string_release)
}

fn e_bx_string_release(c: &mut Cpu, a: &Args) -> Done {
    bx_string_release(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_bx_string_copy_before_write(c: &mut Cpu) {
    adapt(c, e_bx_string_copy_before_write)
}

fn e_bx_string_copy_before_write(c: &mut Cpu, a: &Args) -> Done {
    bx_string_copy_before_write(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_bx_string_alloc_before_write(c: &mut Cpu) {
    adapt(c, e_bx_string_alloc_before_write)
}

fn e_bx_string_alloc_before_write(c: &mut Cpu, a: &Args) -> Done {
    bx_string_alloc_before_write(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_bx_string_alloc_copy(c: &mut Cpu) {
    adapt(c, e_bx_string_alloc_copy)
}

fn e_bx_string_alloc_copy(c: &mut Cpu, a: &Args) -> Done {
    bx_string_alloc_copy(c, a.d(0), a.d(1), a.d(2), a.d(3), a.d(4))?;
    Ok(Out::VOID)
}

fn a_bx_string_dtor(c: &mut Cpu) {
    adapt(c, e_bx_string_dtor)
}

fn e_bx_string_dtor(c: &mut Cpu, a: &Args) -> Done {
    bx_string_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_bx_string_ctor_cstr(c: &mut Cpu) {
    adapt(c, e_bx_string_ctor_cstr)
}

fn e_bx_string_ctor_cstr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_ctor_cstr(c, a.d(0), a.d(1))?))
}

fn a_bx_string_ctor_cstr_n(c: &mut Cpu) {
    adapt(c, e_bx_string_ctor_cstr_n)
}

fn e_bx_string_ctor_cstr_n(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_ctor_cstr_n(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_bx_string_assign_copy(c: &mut Cpu) {
    adapt(c, e_bx_string_assign_copy)
}

fn e_bx_string_assign_copy(c: &mut Cpu, a: &Args) -> Done {
    bx_string_assign_copy(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_bx_string_assign(c: &mut Cpu) {
    adapt(c, e_bx_string_assign)
}

fn e_bx_string_assign(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_assign(c, a.d(0), a.d(1))?))
}

fn a_bx_string_concat_copy(c: &mut Cpu) {
    adapt(c, e_bx_string_concat_copy)
}

fn e_bx_string_concat_copy(c: &mut Cpu, a: &Args) -> Done {
    bx_string_concat_copy(c, a.d(0), a.d(1), a.d(2), a.d(3), a.d(4))?;
    Ok(Out::VOID)
}

fn a_bx_string_append_cstr(c: &mut Cpu) {
    adapt(c, e_bx_string_append_cstr)
}

fn e_bx_string_append_cstr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_append_cstr(c, a.d(0), a.d(1))?))
}

fn a_bx_string_append_str(c: &mut Cpu) {
    adapt(c, e_bx_string_append_str)
}

fn e_bx_string_append_str(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_append_str(c, a.d(0), a.d(1))?))
}

fn a_bx_string_release_buffer(c: &mut Cpu) {
    adapt(c, e_bx_string_release_buffer)
}

fn e_bx_string_release_buffer(c: &mut Cpu, a: &Args) -> Done {
    bx_string_release_buffer(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_bx_string_make_upper(c: &mut Cpu) {
    adapt(c, e_bx_string_make_upper)
}

fn e_bx_string_make_upper(c: &mut Cpu, a: &Args) -> Done {
    bx_string_make_upper(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_bx_string_set_at(c: &mut Cpu) {
    adapt(c, e_bx_string_set_at)
}

fn e_bx_string_set_at(c: &mut Cpu, a: &Args) -> Done {
    bx_string_set_at(c, a.d(0), a.w(1), a.w(2) as u8)?;
    Ok(Out::VOID)
}

fn a_bx_string_op_plus_str_cstr(c: &mut Cpu) {
    adapt(c, e_bx_string_op_plus_str_cstr)
}

fn e_bx_string_op_plus_str_cstr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_op_plus_str_cstr(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_bx_string_op_plus_cstr_str(c: &mut Cpu) {
    adapt(c, e_bx_string_op_plus_cstr_str)
}

fn e_bx_string_op_plus_cstr_str(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_op_plus_cstr_str(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_bx_string_op_plus_str_str(c: &mut Cpu) {
    adapt(c, e_bx_string_op_plus_str_str)
}

fn e_bx_string_op_plus_str_str(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_op_plus_str_str(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_bx_string_op_plus_str_char(c: &mut Cpu) {
    adapt(c, e_bx_string_op_plus_str_char)
}

fn e_bx_string_op_plus_str_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_op_plus_str_char(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_bx_string_op_plus_char_str(c: &mut Cpu) {
    adapt(c, e_bx_string_op_plus_char_str)
}

fn e_bx_string_op_plus_char_str(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_op_plus_char_str(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_bx_string_left(c: &mut Cpu) {
    adapt(c, e_bx_string_left)
}

fn e_bx_string_left(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_left(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_bx_string_right(c: &mut Cpu) {
    adapt(c, e_bx_string_right)
}

fn e_bx_string_right(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_right(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_bx_string_get_buffer(c: &mut Cpu) {
    adapt(c, e_bx_string_get_buffer)
}

fn e_bx_string_get_buffer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bx_string_get_buffer(c, a.d(0), a.d(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// cBXString_Release called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bx_string_release(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003180b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bx_string_release)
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
        let r = bx_string_release(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cBXString_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bx_string_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00318260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bx_string_dtor)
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
        let r = bx_string_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cBXString_ctor_cstr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bx_string_ctor_cstr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003182d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bx_string_ctor_cstr)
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
        let r = bx_string_ctor_cstr(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cBXString_OpPlusStrCStr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bx_string_op_plus_str_cstr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00318630;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bx_string_op_plus_str_cstr)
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
        let r = bx_string_op_plus_str_cstr(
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

/// cBXString_OpPlusCStrStr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bx_string_op_plus_cstr_str(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003186d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bx_string_op_plus_cstr_str)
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
        let r = bx_string_op_plus_cstr_str(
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

/// cBXString_assign called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bx_string_assign(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00318448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bx_string_assign)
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
        let r = bx_string_assign(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_7fe8, a_bx_string_ctor_copy, "cBXString_ctor_copy"),
    (
        0x0031_8040,
        a_bx_string_alloc_buffer,
        "cBXString_AllocBuffer",
    ),
    (0x0031_80b8, a_bx_string_release, "cBXString_Release"),
    (
        0x0031_8120,
        a_bx_string_copy_before_write,
        "cBXString_CopyBeforeWrite",
    ),
    (
        0x0031_8188,
        a_bx_string_alloc_before_write,
        "cBXString_AllocBeforeWrite",
    ),
    (0x0031_81e8, a_bx_string_alloc_copy, "cBXString_AllocCopy"),
    (0x0031_8260, a_bx_string_dtor, "cBXString_dtor"),
    (0x0031_82d8, a_bx_string_ctor_cstr, "cBXString_ctor_cstr"),
    (
        0x0031_8350,
        a_bx_string_ctor_cstr_n,
        "cBXString_ctor_cstr_n",
    ),
    (0x0031_83d8, a_bx_string_assign_copy, "cBXString_AssignCopy"),
    (0x0031_8448, a_bx_string_assign, "cBXString_assign"),
    (0x0031_8540, a_bx_string_concat_copy, "cBXString_ConcatCopy"),
    (0x0031_8910, a_bx_string_append_cstr, "cBXString_AppendCStr"),
    (0x0031_89a0, a_bx_string_append_str, "cBXString_AppendStr"),
    (
        0x0031_8a88,
        a_bx_string_release_buffer,
        "cBXString_ReleaseBuffer",
    ),
    (0x0031_8d28, a_bx_string_make_upper, "cBXString_MakeUpper"),
    (0x0031_8e68, a_bx_string_set_at, "cBXString_SetAt"),
    (
        0x0031_8630,
        a_bx_string_op_plus_str_cstr,
        "cBXString_OpPlusStrCStr",
    ),
    (
        0x0031_86d0,
        a_bx_string_op_plus_cstr_str,
        "cBXString_OpPlusCStrStr",
    ),
    (
        0x0031_85c8,
        a_bx_string_op_plus_str_str,
        "cBXString_OpPlusStrStr",
    ),
    (
        0x0031_8760,
        a_bx_string_op_plus_str_char,
        "cBXString_OpPlusStrChar",
    ),
    (
        0x0031_87c8,
        a_bx_string_op_plus_char_str,
        "cBXString_OpPlusCharStr",
    ),
    (0x0031_89d0, a_bx_string_get_buffer, "cBXString_GetBuffer"),
    (0x0031_9028, a_bx_string_right, "cBXString_Right"),
    (0x0031_90a8, a_bx_string_left, "cBXString_Left"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bxstring_2::{
        a_bx_string_concat_in_place as a_bx_string_concat_in_place_t,
        a_bx_string_free_extra as a_bx_string_free_extra_t, a_bx_string_mid,
    };
    use crate::difftest::fakes::{self, Map, fall_back_from, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `bxstring`).
    const GATE: u32 = DATA + 0x4190;
    const MAGIC: u32 = 0x5e29_0005;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_NEW_RET: u32 = CFG + 0x00;
    const CFG_ALLOC_BUF: u32 = CFG + 0x04;
    const SELF: u32 = FIX + 0x1000;
    const OTHER: u32 = FIX + 0x1100;
    const SRC: u32 = FIX + 0x1200;
    const BUF: u32 = FIX + 0x2000;
    const NEWBUF: u32 = FIX + 0x3000;
    const STRSRC: u32 = FIX + 0x5000;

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
                return fall_back_from($c, $name);
            }
        };
    }

    #[inline]
    fn ret(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_operator_new_named(c: &mut Cpu) {
        gated!(
            c,
            fake_operator_new_named,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = c.bus.read32(CFG_NEW_RET) as u64;
        ret(c);
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        gated!(
            c,
            fake_builtin_delete,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_ea_mem_free(c: &mut Cpu) {
        gated!(
            c,
            fake_ea_mem_free,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_alloc_buffer(c: &mut Cpu) {
        gated!(
            c,
            fake_alloc_buffer,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let this = c.g[A0][0] as u32;
        let buf = c.bus.read32(CFG_ALLOC_BUF);
        c.bus.write32(this, buf);
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_release(c: &mut Cpu) {
        gated!(
            c,
            fake_release,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let this = c.g[A0][0] as u32;
        c.bus.write32(this, EMPTY_STRING);
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_copy_before_write(c: &mut Cpu) {
        gated!(
            c,
            fake_copy_before_write,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_alloc_before_write(c: &mut Cpu) {
        gated!(
            c,
            fake_alloc_before_write,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_assign_copy(c: &mut Cpu) {
        gated!(
            c,
            fake_assign_copy,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_assign_cstr(c: &mut Cpu) {
        gated!(
            c,
            fake_assign_cstr,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_concat_in_place(c: &mut Cpu) {
        gated!(
            c,
            fake_concat_in_place,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn fake_memcpy(c: &mut Cpu) {
        gated!(
            c,
            fake_memcpy,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x400);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
        ret(c);
    }

    fn fake_strlen(c: &mut Cpu) {
        gated!(
            c,
            fake_strlen,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let ptr = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x400 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = n as u64;
        ret(c);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_7e30, fake_operator_new_named);
        hook(0x0031_7e50, fake_builtin_delete);
        hook(0x0031_7e98, fake_ea_mem_free);
        hook(0x0031_8040, fake_alloc_buffer);
        hook(0x0031_80b8, fake_release);
        hook(0x0031_8120, fake_copy_before_write);
        hook(0x0031_8188, fake_alloc_before_write);
        hook(0x0031_83d8, fake_assign_copy);
        hook(0x0031_84e8, fake_assign_cstr);
        hook(0x0031_8830, fake_concat_in_place);
        hook(0x0041_605c, fake_memcpy);
        hook(0x0041_6810, fake_strlen);
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, GAME_GP.wrapping_add(GP_EMPTY_STRING), EMPTY_STRING);
        put32(c, CFG_NEW_RET, NEWBUF);
        put32(c, CFG_ALLOC_BUF, NEWBUF);
        arm(c);
        r
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- cBXString_ctor_copy. ------------------------------------------------------------------
    // Branches: negative refcount (-1, i32::MIN) -> shared empty + assign_cstr; nonnegative
    // refcounts 0..3 -> share buffer and increment; self == other in the shared path (the reload
    // after the empty store). Whole 64-bit pointer lanes with high bits.

    pair!(new_ctor_copy, a_bx_string_ctor_copy);

    #[test]
    fn bx_string_ctor_copy_boundary() {
        fakes::boundary(new_ctor_copy, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_7fe8);
            let alias = seed % 4 == 2;
            let this = if alias { OTHER } else { SELF };
            clear(c, SELF, 4);
            clear(c, OTHER, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x20);
            let shared = matches!(seed % 4, 0 | 2);
            let rc = if shared {
                if seed % 8 == 0 {
                    0x8000_0000
                } else {
                    0xffff_ffff
                }
            } else {
                (seed % 4) as u32
            };
            string_obj(c, OTHER, BUF, rc, 2 + (seed % 5) as u32, 0x100);
            put_bytes(c, BUF, b"hello\0");
            if !alias {
                put32(c, SELF, BUF);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | OTHER as u64;
        });
    }

    // --- cBXString_AllocBuffer. ----------------------------------------------------------------
    // Branches: zero whole size -> shared empty; small sizes -> operator_new_named + header/text;
    // high-word-only sizes (low 32 zero) -> nonzero whole but zero allocation/header size.

    pair_void!(new_alloc_buffer, a_bx_string_alloc_buffer);

    #[test]
    fn bx_string_alloc_buffer_boundary() {
        fakes::boundary(new_alloc_buffer, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8040);
            clear(c, SELF, 4);
            clear(c, NEWBUF.wrapping_sub(0x10), 0x100);
            let size = match seed % 4 {
                0 => 0u64,
                1 => 1 + (seed % 0x20) as u64,
                2 => 0x1_0000_0000u64 | (seed % 0x10) as u64,
                _ => 0x1_0000_0000u64,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = size;
        });
    }

    // --- cBXString_Release. --------------------------------------------------------------------
    // Branches: shared empty -> unchanged; live decrement -> header count dropped; refcount 1 ->
    // zero, EA_MemFree and reset to empty; refcount 0 -> -1 (nonzero) keeps the buffer. The
    // `buffer - 0xc == 0` (text 0xc) no-free branch needs low memory outside the fixture range.

    pair_void!(new_release, a_bx_string_release);

    #[test]
    fn bx_string_release_boundary() {
        fakes::boundary(new_release, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_80b8);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x20);
            match seed % 4 {
                0 => put32(c, SELF, EMPTY_STRING),
                1 => {
                    string_obj(c, SELF, BUF, 2 + (seed % 3) as u32, 2, 0x100);
                    put_bytes(c, BUF, b"hi\0");
                }
                2 => {
                    string_obj(c, SELF, BUF, 1, 2, 0x100);
                    put_bytes(c, BUF, b"hi\0");
                }
                _ => {
                    string_obj(c, SELF, BUF, 0, 2, 0x100);
                    put_bytes(c, BUF, b"hi\0");
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- cBXString_CopyBeforeWrite. ------------------------------------------------------------
    // Branches: private (refcount 0, 1, -1) -> early return; shared (refcount 2..5) -> Release,
    // AllocBuffer(old length), memcpy(old length + 1) from the captured old buffer.

    pair_void!(new_copy_before_write, a_bx_string_copy_before_write);

    #[test]
    fn bx_string_copy_before_write_boundary() {
        fakes::boundary(new_copy_before_write, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8120);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            clear(c, NEWBUF.wrapping_sub(0x10), 0x40);
            let len = 2 + (seed % 6) as u32;
            let shared = seed % 4 != 0;
            let rc = if shared {
                2 + (seed % 4) as u32
            } else if seed % 8 == 0 {
                0
            } else {
                0xffff_ffff
            };
            string_obj(c, SELF, BUF, rc, len, 0x100);
            for i in 0..=len {
                let b = if i == len { 0 } else { b'a' + (i as u8 % 26) };
                put8(c, BUF + i, b);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- cBXString_AllocBeforeWrite. -----------------------------------------------------------
    // Branches: shared refcount (2) -> rebuild; unique refcount (0, 1, -1, i32::MIN) with
    // capacity below needed -> rebuild; unique with capacity >= needed (including negative whole
    // needed and capacity == needed) -> early return; whole 64-bit needed above capacity.

    pair_void!(new_alloc_before_write, a_bx_string_alloc_before_write);

    #[test]
    fn bx_string_alloc_before_write_boundary() {
        fakes::boundary(new_alloc_before_write, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8188);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x20);
            clear(c, NEWBUF.wrapping_sub(0x10), 0x20);
            let (rc, cap, needed): (u32, u32, u64) = match seed % 8 {
                0 => (2, 0x100, 4),
                1 => (0, 4, 8),
                2 => (1, 0x100, 4),
                3 => (0xffff_ffff, 0x100, 4),
                4 => (1, 0x100, 0x1_0000_0000),
                5 => (1, 0x100, 0xffff_ffff_ffff_ffff),
                6 => (0x8000_0000, 0x10, 0x20),
                _ => (1, 8, 8),
            };
            string_obj(c, SELF, BUF, rc, 3, cap);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = needed;
        });
    }

    // --- cBXString_AllocCopy. ------------------------------------------------------------------
    // Branches: 32-bit count + extra == 0 (zero, high-word-only, 0xffffffff + 1) -> shared empty
    // on dst; nonzero -> AllocBuffer(total), memcpy from src text + start with the raw count lane
    // (including high bits) and 32-bit start.

    pair_void!(new_alloc_copy, a_bx_string_alloc_copy);

    #[test]
    fn bx_string_alloc_copy_boundary() {
        fakes::boundary(new_alloc_copy, 15, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_81e8);
            clear(c, SRC, 4);
            clear(c, OTHER, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            clear(c, NEWBUF.wrapping_sub(0x10), 0x40);
            put32(c, SRC, BUF);
            for i in 0..0x20u32 {
                put8(c, BUF + i, b'a' + ((seed as u8) + i as u8) % 26);
            }
            let (count, extra, start): (u64, u64, u64) = match seed % 5 {
                0 => (0, 0, 0),
                1 => (0x1_0000_0000, 0, 0),
                2 => (0xffff_ffff, 1, 2),
                3 => ((1 + seed % 4) as u64, (seed % 3) as u64, (seed % 5) as u64),
                _ => (0x1_0000_0000 | (2 + seed % 3) as u64, 1, 0x1_0000_0001),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | SRC as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | OTHER as u64;
            c.g[A2][0] = count;
            c.g[A3][0] = start;
            c.g[T0][0] = extra;
        });
    }

    // --- cBXString_dtor. -----------------------------------------------------------------------
    // Branches: shared empty (flags 0/1); live refcount 3 (flags 0/1 -> optional delete); dead
    // refcounts 1 and 0 -> free block plus optional delete. The `buffer - 0xc == 0` no-free branch
    // needs low memory outside the fixture range.

    pair_void!(new_dtor, a_bx_string_dtor);

    #[test]
    fn bx_string_dtor_boundary() {
        fakes::boundary(new_dtor, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8260);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x20);
            let case = seed % 8;
            if case < 2 {
                put32(c, SELF, EMPTY_STRING);
            } else {
                let rc = match case {
                    2 | 3 => 3,
                    4 | 5 => 1,
                    _ => 0,
                };
                string_obj(c, SELF, BUF, rc, 2, 0x100);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | ((seed & 1) as u64);
        });
    }

    // --- cBXString_ctor_cstr. ------------------------------------------------------------------
    // Branches: null str -> empty only; empty C string -> strlen only; nonempty strings (with and
    // without high pointer bits) -> AllocBuffer + memcpy of strlen bytes.

    pair!(new_ctor_cstr, a_bx_string_ctor_cstr);

    #[test]
    fn bx_string_ctor_cstr_boundary() {
        fakes::boundary(new_ctor_cstr, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_82d8);
            clear(c, SELF, 4);
            clear(c, NEWBUF.wrapping_sub(0x10), 0x40);
            clear(c, STRSRC.wrapping_sub(0x10), 0x40);
            let str_full: u64 = match seed % 4 {
                0 => 0,
                1 => {
                    put8(c, STRSRC, 0);
                    STRSRC as u64
                }
                2 => {
                    put_bytes(c, STRSRC, b"hello");
                    put8(c, STRSRC + 5, 0);
                    STRSRC as u64
                }
                _ => {
                    put_bytes(c, STRSRC, b"world!");
                    put8(c, STRSRC + 6, 0);
                    high_bits(&mut r, seed) | STRSRC as u64
                }
            };
            c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
            c.g[A1][0] = str_full;
        });
    }

    // --- cBXString_ctor_cstr_n. ----------------------------------------------------------------
    // Branches: n < strlen (0, 2 vs len 5) -> one strlen and copy min length; n >= strlen (5, 0x10,
    // high-word 5, unsigned -1) -> second strlen and copy full length; empty string with n 0 and 3
    // -> second strlen of 0, no allocation.

    pair!(new_ctor_cstr_n, a_bx_string_ctor_cstr_n);

    #[test]
    fn bx_string_ctor_cstr_n_boundary() {
        fakes::boundary(new_ctor_cstr_n, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8350);
            clear(c, SELF, 4);
            clear(c, NEWBUF.wrapping_sub(0x10), 0x40);
            clear(c, STRSRC.wrapping_sub(0x10), 0x40);
            let (text, n): (&[u8], u64) = match seed % 8 {
                0 => (&b"abcde"[..], 0),
                1 => (&b"abcde"[..], 2),
                2 => (&b"abcde"[..], 5),
                3 => (&b"abcde"[..], 0x10),
                4 => (&b"abcde"[..], 0x1_0000_0005),
                5 => (&b"abcde"[..], 0xffff_ffff_ffff_ffff),
                6 => (&b""[..], 0),
                _ => (&b""[..], 3),
            };
            put_bytes(c, STRSRC, text);
            put8(c, STRSRC + text.len() as u32, 0);
            let str_full = if seed % 3 == 0 {
                high_bits(&mut r, seed) | STRSRC as u64
            } else {
                STRSRC as u64
            };
            c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
            c.g[A1][0] = str_full;
            c.g[A2][0] = n;
        });
    }

    // --- cBXString_AssignCopy. -----------------------------------------------------------------
    // Branches: self on shared empty buffer (AllocBeforeWrite leaves it, copy skipped); private
    // buffer -> memcpy, length store, NUL (with high bits in len/str lanes).

    pair_void!(new_assign_copy, a_bx_string_assign_copy);

    #[test]
    fn bx_string_assign_copy_boundary() {
        fakes::boundary(new_assign_copy, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_83d8);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            clear(c, STRSRC.wrapping_sub(0x10), 0x40);
            if seed % 2 == 0 {
                put32(c, SELF, EMPTY_STRING);
            } else {
                put32(c, SELF, BUF);
            }
            let len = 3 + (seed % 5) as u32;
            let len_full = if seed % 3 == 0 {
                0x1_0000_0000u64 | len as u64
            } else {
                len as u64
            };
            let text = b"abcdefgh";
            put_bytes(c, BUF, text);
            put_bytes(c, STRSRC, text);
            put8(c, STRSRC + text.len() as u32, 0);
            let str_full = if seed % 4 == 0 {
                high_bits(&mut r, seed) | STRSRC as u64
            } else {
                STRSRC as u64
            };
            c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
            c.g[A1][0] = len_full;
            c.g[A2][0] = str_full;
        });
    }

    // --- cBXString_assign. ---------------------------------------------------------------------
    // Branches: equal text -> early return; lhs writable & rhs writable -> share; lhs writable &
    // rhs negative -> copy; lhs negative & not empty -> copy; lhs negative & empty with rhs
    // writable -> share; lhs negative & empty with rhs negative -> copy; zero/positive extremes.

    pair!(new_assign, a_bx_string_assign);

    #[test]
    fn bx_string_assign_boundary() {
        fakes::boundary(new_assign, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8448);
            clear(c, SELF, 4);
            clear(c, OTHER, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x20);
            clear(c, OTHER.wrapping_add(0x100).wrapping_sub(0x10), 0x20);
            let buf2 = OTHER.wrapping_add(0x100);
            let case = seed % 12;
            let (lhs_text, lhs_rc) = match case {
                0 => (buf2, 1),
                1 => (BUF, 1),
                2 => (BUF, 0),
                3 => (BUF, 0xffff_ffff),
                4 => (BUF, 0xffff_ffff),
                5 => (EMPTY_STRING, 0xffff_ffff),
                6 => (EMPTY_STRING, 0xffff_ffff),
                7 => (BUF, 0),
                8 => (BUF, 5),
                9 => (BUF, 0xffff_ffff),
                10 => (BUF, 0x8000_0000),
                _ => (BUF, 1),
            };
            let rhs_rc = match case {
                2 | 6 | 8 | 11 => 0xffff_ffffu32,
                4 => 0x8000_0000,
                _ => 1u32,
            };
            put32(c, buf2.wrapping_sub(0xc), rhs_rc);
            put32(c, buf2.wrapping_sub(8), 2 + (seed % 4) as u32);
            put32(c, buf2.wrapping_sub(4), 0x100);
            put_bytes(c, buf2, b"right\0");
            if lhs_text == EMPTY_STRING {
                put32(c, EMPTY_STRING.wrapping_sub(0xc), lhs_rc);
            } else {
                put32(c, BUF.wrapping_sub(0xc), lhs_rc);
                put32(c, BUF.wrapping_sub(8), 4);
                put32(c, BUF.wrapping_sub(4), 0x100);
                put_bytes(c, BUF, b"left\0");
            }
            put32(c, SELF, lhs_text);
            put32(c, OTHER, buf2);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | OTHER as u64;
        });
    }

    // --- cBXString_ConcatCopy. -----------------------------------------------------------------
    // Branches: 32-bit len1 + len2 == 0 (0+0 and 0xffffffff+1) -> no calls; small lengths
    // (including high bits in len1/len2 and pointer lanes) -> AllocBuffer and two memcpys, the
    // second at text + low(len1).

    pair_void!(new_concat_copy, a_bx_string_concat_copy);

    #[test]
    fn bx_string_concat_copy_boundary() {
        fakes::boundary(new_concat_copy, 15, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8540);
            clear(c, SELF, 4);
            clear(c, NEWBUF.wrapping_sub(0x10), 0x40);
            clear(c, STRSRC.wrapping_sub(0x10), 0x40);
            put_bytes(c, STRSRC, b"abcdefghij");
            let (len1, len2): (u64, u64) = match seed % 5 {
                0 => (0, 0),
                1 => ((2 + seed % 3) as u64, (1 + seed % 4) as u64),
                2 => (0x1_0000_0000 | (2 + seed % 3) as u64, (1 + seed % 2) as u64),
                3 => (1, 0),
                _ => (0xffff_ffff, 1),
            };
            let s1_full = if seed % 3 == 0 {
                high_bits(&mut r, seed) | (STRSRC + 1) as u64
            } else {
                (STRSRC + 1) as u64
            };
            let s2_full = if seed % 4 == 0 {
                high_bits(&mut r, seed / 2) | (STRSRC + 4) as u64
            } else {
                (STRSRC + 4) as u64
            };
            c.g[A0][0] = high_bits(&mut r, seed / 3) | SELF as u64;
            c.g[A1][0] = len1;
            c.g[A2][0] = s1_full;
            c.g[A3][0] = len2;
            c.g[T0][0] = s2_full;
        });
    }

    // --- cBXString_AppendCStr. -----------------------------------------------------------------
    // Branches: null str -> len 0 without strlen; empty string -> strlen 0; nonempty strings
    // (with and without high pointer bits) -> strlen length forwarded with raw str lane.

    pair!(new_append_cstr, a_bx_string_append_cstr);

    #[test]
    fn bx_string_append_cstr_boundary() {
        fakes::boundary(new_append_cstr, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8910);
            clear(c, SELF, 4);
            clear(c, STRSRC.wrapping_sub(0x10), 0x20);
            put32(c, SELF, BUF);
            let str_full: u64 = match seed % 4 {
                0 => 0,
                1 => {
                    put_bytes(c, STRSRC, b"hi");
                    put8(c, STRSRC + 2, 0);
                    STRSRC as u64
                }
                2 => {
                    put_bytes(c, STRSRC, b"abc");
                    put8(c, STRSRC + 3, 0);
                    high_bits(&mut r, seed) | STRSRC as u64
                }
                _ => {
                    put8(c, STRSRC, 0);
                    STRSRC as u64
                }
            };
            c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
            c.g[A1][0] = str_full;
        });
    }

    // --- cBXString_AppendStr. ------------------------------------------------------------------
    // Branches: header lengths 0, 5, 0xffffffff (signed lw) and 2..4; text pointer loaded from
    // the holder word and passed on with its sign-extended length.

    pair!(new_append_str, a_bx_string_append_str);

    #[test]
    fn bx_string_append_str_boundary() {
        fakes::boundary(new_append_str, 8, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_89a0);
            clear(c, SELF, 4);
            clear(c, OTHER, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x20);
            let len = match seed % 4 {
                0 => 0u32,
                1 => 5,
                2 => 0xffff_ffff,
                _ => 2 + (seed % 3) as u32,
            };
            put32(c, OTHER, BUF);
            put32(c, BUF.wrapping_sub(0xc), 1);
            put32(c, BUF.wrapping_sub(8), len);
            put32(c, BUF.wrapping_sub(4), 0x100);
            put_bytes(c, BUF, b"abcde\0");
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | OTHER as u64;
        });
    }

    // --- cBXString_ReleaseBuffer. --------------------------------------------------------------
    // Branches: len == whole -1 -> strlen (with text or shared empty); explicit len (2, high-word
    // 3, 7) -> no strlen; non-empty text -> length + NUL store; shared empty -> stores skipped.

    pair_void!(new_release_buffer, a_bx_string_release_buffer);

    #[test]
    fn bx_string_release_buffer_boundary() {
        fakes::boundary(new_release_buffer, 15, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8a88);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x40);
            let (text, len): (u32, u64) = match seed % 5 {
                0 => (BUF, u64::MAX),
                1 => (BUF, 2),
                2 => (BUF, 0x1_0000_0003),
                3 => (EMPTY_STRING, u64::MAX),
                _ => (EMPTY_STRING, 7),
            };
            if text == BUF {
                string_obj(c, SELF, BUF, 1, 5, 0x100);
                put_bytes(c, BUF, b"hello\0");
            } else {
                put32(c, SELF, EMPTY_STRING);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = len;
        });
    }

    // --- cBXString_MakeUpper. ------------------------------------------------------------------
    // Branches: length 0 -> empty early-out; lengths 1..7 over lowercase, uppercase, digit,
    // punctuation and byte 0x80 whose signed class entry has bit 1 -> uppercase (or -0x20) in
    // place.

    pair_void!(new_make_upper, a_bx_string_make_upper);

    #[test]
    fn bx_string_make_upper_boundary() {
        fakes::boundary(new_make_upper, 12, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8d28);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x20);
            let len = (seed % 8) as u32;
            string_obj(c, SELF, BUF, 1, len, 0x100);
            let pat: [u8; 8] = [b'a', b'Z', b'0', b'_', b'~', 0x80, b'z', b'A'];
            for i in 0..len {
                put8(c, BUF + i, pat[(i as usize + seed as usize) % pat.len()]);
            }
            for &ch in pat.iter() {
                let idx = CTYPE_TABLE.wrapping_add(ch as i8 as i32 as u32);
                let bits = if ch.is_ascii_lowercase() || ch == 0x80 {
                    2
                } else {
                    0
                };
                put8(c, idx, bits);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- cBXString_MakeUpper on a value. ------------------------------------------------------
    // Branches: a private buffer (refcount 1) and a shared one (refcount 2, copied before the
    // write), lengths 0..7 over the same character classes as above. The typed side holds the
    // text as a value and stores the answered text back into the cell.

    fn new_make_upper_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let this = c.g[A0][0] as u32;
        let text = c.lw(this) as u32;
        if let Ok(t) = bx_string_make_upper_value(c, text) {
            c.sw(this, sx(t));
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    fn make_upper_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            // `CopyBeforeWrite`, `AllocBuffer` and `Release` run for real on the old side and
            // the typed side folds them: their entries are dropped; what they wrote stays in
            // the RAM diff, and the leaves (`operator_new_named`, `EA_MemFree`, `memcpy`)
            // answer from `arm_p` on both sides.
            0x0031_8120 | 0x0031_8040 | 0x0031_80b8 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    #[test]
    fn bx_string_make_upper_value_boundary() {
        fakes::boundary_mapped(
            new_make_upper_value,
            24,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_8d28);
                let len = (seed % 8) as u32;
                let rc = if seed % 3 == 0 { 2 } else { 1 };
                string_obj(c, SELF, BUF, rc, len, 0x100);
                let pat: [u8; 8] = [b'a', b'Z', b'0', b'_', b'~', 0x80, b'z', b'A'];
                for i in 0..len {
                    put8(c, BUF + i, pat[(i as usize + seed as usize) % pat.len()]);
                }
                for &ch in pat.iter() {
                    let idx = CTYPE_TABLE.wrapping_add(ch as i8 as i32 as u32);
                    let bits = if ch.is_ascii_lowercase() || ch == 0x80 {
                        2
                    } else {
                        0
                    };
                    put8(c, idx, bits);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            make_upper_map,
            &[],
        );
    }

    // --- cBXString_SetAt. ----------------------------------------------------------------------
    // Branches: index 0..7 across a private buffer; characters 0x41, 0, 0x7f, 0x80, 0xff, 0x61,
    // 0x22, 0xaa with extra register bits (only the low byte is stored).

    pair_void!(new_set_at, a_bx_string_set_at);

    #[test]
    fn bx_string_set_at_boundary() {
        fakes::boundary(new_set_at, 8, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_8e68);
            clear(c, SELF, 4);
            clear(c, BUF.wrapping_sub(0x10), 0x20);
            string_obj(c, SELF, BUF, 1, 8, 0x100);
            for i in 0..16u32 {
                put8(c, BUF + i, b'a' + i as u8);
            }
            let ch = [0x41u8, 0, 0x7f, 0x80, 0xff, 0x61, 0x22, 0xaa][seed as usize % 8];
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = (seed % 8) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | 0xa5c3_5a3c_7e5d_3a00 | ch as u64;
        });
    }

    // --- cBXString_OpPlusStrCStr / cBXString_OpPlusCStrStr (n45). --------------------------------
    // The old bodies run for real (generated `ConcatCopy`, `AllocBuffer`, `ctor_copy`, `dtor`,
    // and for an empty sum `AssignCStr` and what it calls); only the leaves answer from here
    // under their own gate: `operator_new_named` (the next buffer, `P_NEW`), `EA_MemFree`,
    // `memcpy` and `strlen` (real answers). The typed side folds `ConcatCopy`, `AllocBuffer`,
    // `ctor_copy` and `dtor` into Rust, so the map drops their records; what they wrote stays in
    // the whole-RAM diff, and every leaf call is compared in order.

    const GATE_P: u32 = FIX + 0x20;
    const MAGIC_P: u32 = 0x5e45_0001;
    const P_NEW: u32 = FIX + 0x24;

    macro_rules! gated_p {
        ($c:ident, $name:ident, $gen:path) => {
            if $c.bus.read32(GATE_P) != MAGIC_P {
                return fall_back_from($c, $name);
            }
        };
    }

    fn p_fake_new(c: &mut Cpu) {
        gated_p!(c, p_fake_new, ssx3_game_base::difftest::fakes::deleted_body);
        c.g[V0][0] = c.bus.read32(P_NEW) as u64;
        ret(c);
    }

    fn p_fake_free(c: &mut Cpu) {
        gated_p!(
            c,
            p_fake_free,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = 0;
        ret(c);
    }

    fn p_fake_memcpy(c: &mut Cpu) {
        gated_p!(
            c,
            p_fake_memcpy,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x400);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
        ret(c);
    }

    fn p_fake_strlen(c: &mut Cpu) {
        gated_p!(
            c,
            p_fake_strlen,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let ptr = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x400 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = n as u64;
        ret(c);
    }

    fn arm_p(c: &mut Cpu) {
        hook(0x0031_7e30, p_fake_new);
        hook(0x0031_7e98, p_fake_free);
        hook(0x0041_605c, p_fake_memcpy);
        hook(0x0041_6810, p_fake_strlen);
        c.bus.write32(GATE_P, MAGIC_P);
    }

    fn plus_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            // ConcatCopy, AllocBuffer, ctor_copy, dtor.
            0x0031_8540 | 0x0031_8040 | 0x0031_7fe8 | 0x0031_8260 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    /// 24 seeds: the string object's header length 0, 2 or 5 (`seed % 3`; the bytes are "hello"),
    /// the C string null, empty, "xy" or "abc!" (`seed / 3 % 4`), high register bits on the
    /// pointer lanes or none (`seed / 12`). An empty sum (length 0 and a null or empty C string)
    /// leaves the temporary on the shared empty string (negative count in the fixture), so
    /// `ctor_copy` takes the `AssignCStr` path; the other sums share a fresh buffer and drop the
    /// temporary's extra count.
    fn setup_plus(c: &mut Cpu, seed: u32, entry: u32, str_first: bool) {
        let mut r = fakes::machine(c, seed, MAGIC_P as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, GAME_GP.wrapping_add(GP_EMPTY_STRING), EMPTY_STRING);
        put32(c, EMPTY_STRING.wrapping_sub(0xc), 0xffff_ffff);
        put32(c, EMPTY_STRING.wrapping_sub(8), 0);
        put32(c, EMPTY_STRING.wrapping_sub(4), 0);
        put8(c, EMPTY_STRING, 0);
        put32(c, P_NEW, NEWBUF);
        arm_p(c);
        clear(c, SELF, 4);
        clear(c, OTHER, 4);
        clear(c, BUF.wrapping_sub(0x10), 0x20);
        clear(c, NEWBUF.wrapping_sub(0x10), 0x40);
        clear(c, STRSRC.wrapping_sub(0x10), 0x40);
        put32(c, SELF, 0x1234_5678);
        let text_len = [0u32, 2, 5][(seed % 3) as usize];
        string_obj(c, OTHER, BUF, 1, text_len, 0x100);
        put_bytes(c, BUF, b"hello\0");
        let high = if (seed / 12) % 2 == 1 {
            high_bits(&mut r, seed)
        } else {
            0
        };
        let str_full = match (seed / 3) % 4 {
            0 => 0,
            1 => {
                put8(c, STRSRC, 0);
                high | STRSRC as u64
            }
            2 => {
                put_bytes(c, STRSRC, b"xy\0");
                high | STRSRC as u64
            }
            _ => {
                put_bytes(c, STRSRC, b"abc!\0");
                high | STRSRC as u64
            }
        };
        let this_full = high_bits(&mut r, seed / 2) | SELF as u64;
        let object_full = high_bits(&mut r, seed / 4) | OTHER as u64;
        c.g[A0][0] = this_full;
        if str_first {
            c.g[A1][0] = str_full;
            c.g[A2][0] = object_full;
        } else {
            c.g[A1][0] = object_full;
            c.g[A2][0] = str_full;
        }
    }

    pair!(new_op_plus_str_cstr, a_bx_string_op_plus_str_cstr);

    #[test]
    fn bx_string_op_plus_str_cstr_boundary() {
        fakes::boundary_mapped(
            new_op_plus_str_cstr,
            24,
            &|c, seed| setup_plus(c, seed, 0x0031_8630, false),
            plus_map,
            &[],
        );
    }

    pair!(new_op_plus_cstr_str, a_bx_string_op_plus_cstr_str);

    #[test]
    fn bx_string_op_plus_cstr_str_boundary() {
        fakes::boundary_mapped(
            new_op_plus_cstr_str,
            24,
            &|c, seed| setup_plus(c, seed, 0x0031_86d0, true),
            plus_map,
            &[],
        );
    }

    // --- n47: the temporary of `OpPlus*`, `Left`/`Right`/`Mid`, `GetBuffer`, `ConcatInPlace`,
    // `FreeExtra` as a Rust value. ---------------------------------------------------------------
    // The same fixture machinery as the n45 `OpPlus` tests: the old bodies run for real
    // (generated `ConcatCopy`, `AllocBuffer`, `AllocCopy`, `ctor_copy`, `dtor`, `Release`, and for
    // an empty result `AssignCStr` with what it calls); only the leaves answer from `arm_p`.

    const OTHER2: u32 = FIX + 0x1140;
    const BUF2: u32 = FIX + 0x6000;

    fn setup_base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC_P as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, GAME_GP.wrapping_add(GP_EMPTY_STRING), EMPTY_STRING);
        put32(c, EMPTY_STRING.wrapping_sub(0xc), 0xffff_ffff);
        put32(c, EMPTY_STRING.wrapping_sub(8), 0);
        put32(c, EMPTY_STRING.wrapping_sub(4), 0);
        put8(c, EMPTY_STRING, 0);
        put32(c, P_NEW, NEWBUF);
        arm_p(c);
        clear(c, SELF, 4);
        clear(c, OTHER, 4);
        clear(c, OTHER2, 4);
        clear(c, BUF.wrapping_sub(0x10), 0x20);
        clear(c, BUF2.wrapping_sub(0x10), 0x20);
        clear(c, NEWBUF.wrapping_sub(0x10), 0x40);
        clear(c, STRSRC.wrapping_sub(0x10), 0x40);
        put32(c, SELF, 0x1234_5678);
        put_bytes(c, BUF, b"hello\0");
        put_bytes(c, BUF2, b"world!\0");
        put_bytes(c, STRSRC, b"abc!\0");
        r
    }

    /// Calls the typed side folds into Rust for the temporary: dropped from both sides' logs.
    fn temp_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            // ConcatCopy, AllocBuffer, AllocCopy, ctor_copy, dtor.
            0x0031_8540 | 0x0031_8040 | 0x0031_81e8 | 0x0031_7fe8 | 0x0031_8260 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    /// The same for the bodies that keep calling `Release`/`AllocBuffer`/`ConcatCopy` on `self`.
    fn copy_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0031_7fe8 | 0x0031_8260 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    fn text_len(seed: u32) -> u32 {
        [0u32, 2, 5][(seed % 3) as usize]
    }

    // OpPlusStrStr. Branches: each side's length 0, 2 or 5 (both 0 is the empty sum: negative
    // count in the fixture, `ctor_copy` takes the `AssignCStr` path), high register bits on the
    // pointer lanes or none.

    pair!(new_op_plus_str_str, a_bx_string_op_plus_str_str);

    #[test]
    fn bx_string_op_plus_str_str_boundary() {
        fakes::boundary_mapped(
            new_op_plus_str_str,
            36,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_85c8);
                string_obj(c, OTHER, BUF, 1, text_len(seed), 0x100);
                string_obj(c, OTHER2, BUF2, 1, text_len(seed / 3), 0x100);
                let hi = if (seed / 9) % 2 == 1 {
                    high_bits(&mut r, seed)
                } else {
                    0
                };
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = hi | OTHER as u64;
                c.g[A2][0] = hi | OTHER2 as u64;
            },
            temp_map,
            &[],
        );
    }

    // OpPlusStrChar / OpPlusCharStr. Branches: text length 0, 2 or 5; the character's low byte
    // with garbage above it (the byte is what is copied); high bits on the pointer lanes.

    pair!(new_op_plus_str_char, a_bx_string_op_plus_str_char);

    #[test]
    fn bx_string_op_plus_str_char_boundary() {
        fakes::boundary_mapped(
            new_op_plus_str_char,
            24,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_8760);
                string_obj(c, OTHER, BUF, 1, text_len(seed), 0x100);
                let ch =
                    [0x41u64, 0x7f, 0x80, 0xff, 0x00, 0x61, 0x22, 0xaa][(seed / 3) as usize % 8];
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 4) | OTHER as u64;
                c.g[A2][0] = high_bits(&mut r, seed) | 0x5a5a_5a00 | ch;
            },
            temp_map,
            &[],
        );
    }

    pair!(new_op_plus_char_str, a_bx_string_op_plus_char_str);

    #[test]
    fn bx_string_op_plus_char_str_boundary() {
        fakes::boundary_mapped(
            new_op_plus_char_str,
            24,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_87c8);
                string_obj(c, OTHER, BUF, 1, text_len(seed), 0x100);
                let ch =
                    [0x41u64, 0x7f, 0x80, 0xff, 0x00, 0x61, 0x22, 0xaa][(seed / 3) as usize % 8];
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed) | 0x5a5a_5a00 | ch;
                c.g[A2][0] = high_bits(&mut r, seed / 4) | OTHER as u64;
            },
            temp_map,
            &[],
        );
    }

    // Left / Right. Branches: count negative (as 64-bit: -1, high-bit-set low word with the high
    // word clear is positive), zero (empty result: `AssignCStr` path), inside the length, equal
    // to it, past it (clamped); text length 0, 2 or 5.

    fn count_lane(seed: u32) -> u64 {
        [
            (-1i64) as u64,
            0,
            1,
            2,
            5,
            9,
            0x8000_0000,
            0xffff_ffff_8000_0000,
            3,
            0x1_0000_0002,
        ][(seed / 3) as usize % 10]
    }

    pair!(new_left, a_bx_string_left);

    #[test]
    fn bx_string_left_boundary() {
        fakes::boundary_mapped(
            new_left,
            60,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_90a8);
                string_obj(c, OTHER, BUF, 1, text_len(seed), 0x100);
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 4) | OTHER as u64;
                c.g[A2][0] = count_lane(seed);
            },
            temp_map,
            &[],
        );
    }

    pair!(new_right, a_bx_string_right);

    #[test]
    fn bx_string_right_boundary() {
        fakes::boundary_mapped(
            new_right,
            60,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_9028);
                string_obj(c, OTHER, BUF, 1, text_len(seed), 0x100);
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 4) | OTHER as u64;
                c.g[A2][0] = count_lane(seed);
            },
            temp_map,
            &[],
        );
    }

    // Mid. Branches: start and count negative / zero / inside / past the end (clamped end, start
    // past the length gives count 0), with 32-bit wrap of the end and high word garbage.

    pair!(new_mid, a_bx_string_mid);

    #[test]
    fn bx_string_mid_boundary() {
        fakes::boundary_mapped(
            new_mid,
            120,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_8f90);
                string_obj(c, OTHER, BUF, 1, [2u32, 5, 5][(seed % 3) as usize], 0x100);
                let starts = [(-1i64) as u64, 0, 1, 2, 5, 7, 0xffff_ffff, 0x1_0000_0001];
                let counts = [(-3i64) as u64, 0, 2, 10, 0x7fff_ffff, 0x1_0000_0002];
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 4) | OTHER as u64;
                c.g[A2][0] = starts[(seed / 3) as usize % 8];
                c.g[A3][0] = counts[(seed / 24) as usize % 6];
            },
            temp_map,
            &[],
        );
    }

    // GetBuffer. Branches: private buffer with enough capacity (returns the text), shared buffer
    // (count 2 or 3) with enough capacity, private buffer with too little capacity, the shared
    // empty string (negative count: `ctor_copy` takes `AssignCStr`), size 0 / smaller / larger
    // than the length, whole 64-bit size lane.

    pair!(new_get_buffer, a_bx_string_get_buffer);

    #[test]
    fn bx_string_get_buffer_boundary() {
        fakes::boundary_mapped(
            new_get_buffer,
            96,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_89d0);
                let (rc, cap) = [(1u32, 10u32), (2, 10), (3, 10), (1, 3), (1, 0x100), (2, 3)]
                    [(seed % 6) as usize];
                if seed % 12 == 11 {
                    put32(c, SELF, EMPTY_STRING);
                } else {
                    string_obj(c, SELF, BUF, rc, 5, cap);
                }
                let size = [0u64, 4, 5, 20, 0x1_0000_0004, (-1i64) as u64][(seed / 6) as usize % 6];
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = size;
            },
            copy_map,
            &[],
        );
    }

    // ConcatInPlace. Branches: private buffer with room (memcpy in place), shared buffer (count
    // 2), private buffer without room, the shared empty string with nothing to append (in place)
    // and with something (rebuild through `AssignCStr`), appended length 0 / 1 / 3.

    pair_void!(new_concat_in_place, a_bx_string_concat_in_place_t);

    #[test]
    fn bx_string_concat_in_place_boundary() {
        fakes::boundary_mapped(
            new_concat_in_place,
            72,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_8830);
                let (rc, cap) = [(1u32, 10u32), (2, 10), (1, 6), (3, 0x100)][(seed % 4) as usize];
                if seed % 9 == 8 {
                    put32(c, SELF, EMPTY_STRING);
                } else {
                    string_obj(c, SELF, BUF, rc, 5, cap);
                }
                let len = [0u64, 1, 3][(seed / 4) as usize % 3];
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = len;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | STRSRC as u64;
            },
            copy_map,
            &[],
        );
    }

    // FreeExtra. Branches: length equals capacity (nothing), spare capacity with a private
    // buffer (rebuild), spare capacity on a shared buffer (rebuild, the old text outlives
    // `Release`), the shared empty string (equal, nothing).

    pair_void!(new_free_extra, a_bx_string_free_extra_t);

    #[test]
    fn bx_string_free_extra_boundary() {
        fakes::boundary_mapped(
            new_free_extra,
            24,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_8b40);
                let (rc, cap) = [(1u32, 5u32), (1, 10), (2, 10), (2, 5)][(seed % 4) as usize];
                if seed % 12 == 11 {
                    put32(c, SELF, EMPTY_STRING);
                } else {
                    string_obj(c, SELF, BUF, rc, 5, cap);
                }
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
            },
            copy_map,
            &[],
        );
    }

    // --- n47: AssignCStr, ConcatInPlace and AppendCStr on values. -------------------------------
    // The same fixture machinery as the other n47 value tests (the old bodies run for real over
    // the `arm_p` leaves). The typed cores fold `Release`, `AllocBuffer`, `ConcatCopy`,
    // `AssignCopy`, `AllocBeforeWrite`, `ctor_copy`, `dtor` (and `ConcatInPlace` for the append)
    // into Rust: those register-level entries are not compared, the leaves (`strlen`, `memcpy`,
    // `new`, `free`) are.

    fn append_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0031_8830 | 0x0031_8540 | 0x0031_8040 | 0x0031_7fe8 | 0x0031_8260 | 0x0031_80b8
            | 0x0031_8188 | 0x0031_83d8 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    /// The register entry of a value core: the cell's text goes in, the answered text goes back.
    fn new_assign_cstr_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let this_full = c.g[A0][0];
        let this = this_full as u32;
        let str_full = c.g[A1][0];
        let text = c.lw(this) as u32;
        if let Ok(t) = bx_string_assign_cstr_value(c, text, str_full) {
            c.sw(this, sx(t));
            c.g[V0][0] = this_full;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    fn new_concat_in_place_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let this = c.g[A0][0] as u32;
        let (len_full, str_full) = (c.g[A1][0], c.g[A2][0]);
        let text = c.lw(this) as u32;
        if let Ok(t) = bx_string_concat_in_place_value(c, text, len_full, str_full) {
            c.sw(this, sx(t));
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    fn new_append_cstr_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let this_full = c.g[A0][0];
        let this = this_full as u32;
        let str_full = c.g[A1][0];
        let text = c.lw(this) as u32;
        if let Ok(t) = bx_string_append_cstr_value(c, text, str_full) {
            c.sw(this, sx(t));
            c.g[V0][0] = this_full;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    fn new_append_str_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let this_full = c.g[A0][0];
        let this = this_full as u32;
        let holder = c.g[A1][0] as u32;
        let text = c.lw(this) as u32;
        let other = c.lw(holder) as u32;
        if let Ok(t) = bx_string_append_str_value(c, text, other) {
            c.sw(this, sx(t));
            c.g[V0][0] = this_full;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    /// The string under test: a private buffer with room, a shared buffer (count 2), a private
    /// buffer without room, a buffer with count 3 and plenty of room, or (every ninth seed) the
    /// shared empty string.
    fn append_self(c: &mut Cpu, seed: u32) {
        let (rc, cap) = [(1u32, 10u32), (2, 10), (1, 6), (3, 0x100)][(seed % 4) as usize];
        if seed % 9 == 8 {
            put32(c, SELF, EMPTY_STRING);
        } else {
            string_obj(c, SELF, BUF, rc, 5, cap);
        }
    }

    // AssignCStr. Branches: shared buffer (rebuild), private buffer too small (rebuild), private
    // buffer with room (in place), the shared empty string with something (rebuild) and with
    // nothing (untouched); the C string null, empty or "abc!", with and without high lane bits.

    #[test]
    fn bx_string_assign_cstr_value_boundary() {
        fakes::boundary_mapped(
            new_assign_cstr_value,
            72,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_84e8);
                append_self(c, seed);
                let high = high_bits(&mut r, seed / 3);
                let str_full = match (seed / 4) % 3 {
                    0 => 0,
                    1 => high | (STRSRC + 0x20) as u64,
                    _ => high | STRSRC as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = str_full;
            },
            append_map,
            &[],
        );
    }

    // ConcatInPlace. Branches: private buffer with room (memcpy in place), shared buffer (count 2
    // or 3), private buffer without room, the shared empty string with nothing to append (in
    // place) and with something (rebuild), appended length 0 / 1 / 3.

    #[test]
    fn bx_string_concat_in_place_value_boundary() {
        fakes::boundary_mapped(
            new_concat_in_place_value,
            72,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_8830);
                append_self(c, seed);
                let len = [0u64, 1, 3][(seed / 4) as usize % 3];
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = len;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | STRSRC as u64;
            },
            append_map,
            &[],
        );
    }

    // AppendCStr. As ConcatInPlace, with the length from `strlen` (null: 0 without the call).

    // AppendStr on values. Branches: the other string's header length 0, 5, 3 (the text is
    // "abc!" or "hello" up to the length), against private/shared/no-room/shared-empty targets.
    #[test]
    fn bx_string_append_str_value_boundary() {
        fakes::boundary_mapped(
            new_append_str_value,
            72,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_89a0);
                append_self(c, seed);
                clear(c, OTHER, 4);
                let len = [0u32, 5, 3][((seed / 4) % 3) as usize];
                put32(c, OTHER, BUF2);
                put32(c, BUF2.wrapping_sub(0xc), 1);
                put32(c, BUF2.wrapping_sub(8), len);
                put32(c, BUF2.wrapping_sub(4), 0x100);
                put_bytes(c, BUF2, b"wxyzv\0");
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | OTHER as u64;
            },
            append_map,
            &[],
        );
    }

    #[test]
    fn bx_string_append_cstr_value_boundary() {
        fakes::boundary_mapped(
            new_append_cstr_value,
            72,
            &|c, seed| {
                let mut r = setup_base(c, seed, 0x0031_8910);
                append_self(c, seed);
                let high = high_bits(&mut r, seed / 3);
                let str_full = match (seed / 4) % 3 {
                    0 => 0,
                    1 => high | (STRSRC + 0x20) as u64,
                    _ => high | STRSRC as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = str_full;
            },
            append_map,
            &[],
        );
    }
}
