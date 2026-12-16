//! `tags` (dirtysock, `src/dirtysock/tags.cpp`), native (`docs/plans/single-loop.md`, cluster
//! n21, list `list-n21-dirtysock-tags-1`): the tag-field text primitives — append a field name,
//! add/replace a `name=value` term, find a field, skip whitespace in a field, delete, rename,
//! and bounded copy.
//!
//! The tag records, character-class/fold tables and the gp-relative field divider stay in guest
//! RAM at their real addresses and layouts. Calls to every other function (including the
//! same-unit tag primitives and libc) stay `gcall` by address so the call logs match the old
//! bodies'. The only stack scratch used anywhere in the typed bodies is the old outgoing-field
//! buffer in the held functions below, not here.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back or passed across calls; the old register-level bodies stay in `ssx3-game`):
//!
//! - `TagFieldFind2` (0x003eb840): its `0x130`-byte frame holds a `0x100`-byte name buffer at
//!   `sp+0`, written by legacy `strcpy` (0x004166f4), extended by legacy `strcat` (0x004162d0),
//!   and then passed to `TagFieldFind` (0x003eb6d8).
//! - `TagFieldSetNumber` (0x003ebe40): its `0x160`-byte frame holds the `0x120`-byte field buffer
//!   at `sp+0`; legacy `TagFieldCopyTag` (0x003eb198) writes `name=` into it, typed code appends
//!   the decimal digits and terminates it, and the buffer is passed to `TagFieldSetRaw`
//!   (0x003eb1e0).
//! - `TagFieldSetFlags` (0x003ebf28): its `0x160`-byte frame holds the same `0x120`-byte field
//!   buffer at `sp+0`; legacy `TagFieldCopyTag` writes the name prefix, typed code appends the
//!   flag letters, and the buffer is passed to `TagFieldSetRaw`.
//! - `TagFieldSetAddress` (0x003ebfc8): its `0x180`-byte frame holds the `0x120`-byte field
//!   buffer at `sp+0x10` (and the four octet bytes at `sp+0`); legacy `TagFieldCopyTag` writes
//!   the name prefix into `sp+0x10`, typed code appends the dotted-decimal address, and the
//!   buffer is passed to `TagFieldSetRaw`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register saves,
//! event delivery in the 60 Hz boundary fixtures (the native loops keep the old checks at the old
//! heads and charge no cycles), and stale argument registers for callees that ignore them.
//! `TagFieldRename`'s shrink-with-non-empty-tail path is the original's endless spin (it never
//! advances its pointers); the typed body halts with a message there instead of spinning.
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const LIBC_MEMCMP: u32 = 0x0041_5fc8;
const LIBC_MEMCPY: u32 = 0x0041_605c;
const LIBC_MEMMOVE: u32 = 0x0041_610c;
const LIBC_STRLEN: u32 = 0x0041_6810;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Byte-class table (`0x4964c0`): 1 = field-name delimiter (`=` or `:`), >= 2 = name character
/// key (folded so letters/digits/_ compare equal); other bytes are 0.
const TAG_CLASS_TABLE: u32 = 0x0049_64c0;
/// Case-fold table (`0x4963c0`) used by `TagFieldFind`.
const TAG_FOLD_TABLE: u32 = 0x0049_63c0;
/// `gp+0x1980`: the signed field-divider byte (`D_004A4A70`, normally `'\n'`).
const FIELD_DIVIDER_GP: u32 = 0x1980;
/// `"~~"` (`D_004A4A78`) looked up by `TagFieldFindSkipWs`.
const TAG_BLOCK_MARKER: u32 = 0x004a_4a78;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn divider_ptr(c: &Cpu) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(FIELD_DIVIDER_GP)
}

// --- TagFieldCopyTag. --------------------------------------------------------------------------

/// `char* TagFieldCopyTag(char* buf, char* dst, const char* name)` (0x3eb198): copy `name` to
/// `dst`, append `=`, and return the new end; a null `name` writes a NUL at `buf` and returns
/// `dst` unchanged. The return is the full 64-bit register the old body left.
pub fn tag_field_copy_tag(c: &mut Cpu, buf: u32, dst: u64, name: u32) -> u64 {
    if name == 0 {
        c.sb(buf, 0);
        return dst;
    }
    let mut d = dst;
    let mut n = name;
    if c.lb(n) != 0 {
        let mut ch = c.lbu(n);
        loop {
            c.sb(d as u32, ch);
            n = sx((n as u32).wrapping_add(1)) as u32;
            d = sx((d as u32).wrapping_add(1));
            if c.lb(n) == 0 {
                break;
            }
            ch = c.lbu(n);
            if event_due(c) {
                deliver_event_here(c, 0x003e_b1b0);
            }
        }
    }
    c.sb(d as u32, b'=' as u64);
    d = sx((d as u32).wrapping_add(1));
    d
}

// --- TagFieldSetRaw. ---------------------------------------------------------------------------

const SET_RAW_TILDE_WALK: u32 = 0x003e_b250;
const SET_RAW_SCAN: u32 = 0x003e_b2e0;
const SET_RAW_NAME_COMPARE: u32 = 0x003e_b338;
const SET_RAW_END_SCAN: u32 = 0x003e_b390;
const SET_RAW_SKIP_FIELD: u32 = 0x003e_b3c0;
const SET_RAW_TEMP_LEN: u32 = 0x003e_b450;
const SET_RAW_RECORD_END: u32 = 0x003e_b488;

/// `int TagFieldSetRaw(char* record, int len, const char* temp)` (0x3eb1e0): add or replace the
/// `name=value` term `temp` in `record`, returning the stored term length, 0 for an identical
/// term, or -1 when the record or term is invalid or there is no room.
pub fn tag_field_set_raw(c: &mut Cpu, record: u32, len: u32, temp: u32) -> R<u32> {
    if record == 0 {
        return Ok(0xffff_ffff);
    }
    if temp == 0 {
        return Ok(0xffff_ffff);
    }
    let first = c.lbu(temp) as u32;
    if first < 0x21 {
        return Ok(0xffff_ffff);
    }
    let signed_first = (first as u8 as i8) as i64;
    let mut s0: u32; // cursor / field start
    let mut s1: u32; // field end (after the old separator when present)
    let s4: u32; // start used by the memcpy/memmove calls
    let mut t1: u32; // temp[0] byte, saved across the search
    if signed_first == b'~' as i64 {
        s0 = record;
        if c.lbu(s0) != 0 {
            s0 = s0.wrapping_add(1);
            loop {
                if c.lbu(s0) == 0 {
                    break;
                }
                s0 = s0.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, SET_RAW_TILDE_WALK);
                }
            }
        }
        if s0 == record {
            s1 = s0;
            s4 = s0;
            t1 = c.lbu(temp) as u32;
        } else {
            let prev = c.lbu(s0.wrapping_sub(1)) as u32;
            s1 = s0;
            if prev < 0x20 {
                s4 = s0;
                t1 = c.lbu(temp) as u32;
            } else {
                let divider_byte = c.lbu(divider_ptr(c)) as u32;
                if (prev as u64) != c.lb(divider_ptr(c)) {
                    let limit = sx(record.wrapping_add(len).wrapping_sub(1));
                    if sx(s0) < limit {
                        c.sb(s0, divider_byte as u64);
                        s0 = sx((s0 as u32).wrapping_add(1)) as u32;
                        c.sb(s0, 0);
                        s1 = s0;
                    } else {
                        s1 = s0;
                    }
                }
                s4 = s0;
                t1 = c.lbu(temp) as u32;
            }
        }
    } else {
        s0 = record;
        t1 = first;
        let limit = sx(record.wrapping_add(len).wrapping_sub(1));
        loop {
            // 0x3eb3dc
            let b = c.lbu(s0) as u32;
            if b == 0 {
                // 0x3eb3e8: append at the end.
                if s0 == record {
                    t1 = c.lbu(temp) as u32;
                    s1 = s0;
                    s4 = s0;
                    break;
                }
                let prev = c.lbu(s0.wrapping_sub(1)) as u32;
                if prev < 0x20 {
                    t1 = c.lbu(temp) as u32;
                    s1 = s0;
                    s4 = s0;
                    break;
                }
                let divider_byte = c.lbu(divider_ptr(c)) as u32;
                if (prev as u64) != c.lb(divider_ptr(c)) {
                    if sx(s0) < limit {
                        c.sb(s0, divider_byte as u64);
                        s0 = sx((s0 as u32).wrapping_add(1)) as u32;
                        c.sb(s0, 0);
                    }
                }
                t1 = c.lbu(temp) as u32;
                s1 = s0;
                s4 = s0;
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SET_RAW_SCAN);
            }
            if b < 0x21 {
                s0 = sx((s0 as u32).wrapping_add(1)) as u32;
                continue;
            }
            // 0x3eb2f0: a class-1 byte is a bare delimiter field.
            let rec_class_addr = TAG_CLASS_TABLE.wrapping_add(b);
            let rec_class = c.lbu(rec_class_addr) as u32;
            if rec_class == 1 {
                s1 = s0;
                s4 = s0;
                t1 = c.lbu(temp) as u32;
                break;
            }
            // 0x3eb304: compare the field name with temp.
            let temp_class_addr = TAG_CLASS_TABLE.wrapping_add((t1 as u8 as i8) as i32 as u32);
            let temp_class = c.lbu(temp_class_addr) as u32;
            let class_sum: u32 = if rec_class != temp_class {
                rec_class.wrapping_add(temp_class)
            } else if rec_class < 2 {
                rec_class.wrapping_add(temp_class)
            } else {
                let mut s3: u32 = 1;
                let mut a3 = temp;
                loop {
                    a3 = sx((a3 as u32).wrapping_add(1)) as u32;
                    let rec_byte = c.lbu(s0.wrapping_add(s3)) as u32;
                    let temp_char = c.lb(a3) as u32;
                    let temp_i = c.lbu(TAG_CLASS_TABLE.wrapping_add(temp_char)) as u32;
                    let rec_i = c.lbu(TAG_CLASS_TABLE.wrapping_add(rec_byte)) as u32;
                    if rec_i != temp_i {
                        break rec_i.wrapping_add(temp_i);
                    }
                    if rec_i < 2 {
                        break rec_i.wrapping_add(temp_i);
                    }
                    s3 = s3.wrapping_add(1);
                    if event_due(c) {
                        deliver_event_here(c, SET_RAW_NAME_COMPARE);
                    }
                }
            };
            if class_sum != 2 {
                // 0x3eb36c: skip the rest of this field.
                s0 = sx((s0 as u32).wrapping_add(1)) as u32;
                loop {
                    let ch = c.lbu(s0) as u32;
                    if ch < 0x20 {
                        break;
                    }
                    s0 = sx((s0 as u32).wrapping_add(1)) as u32;
                    if event_due(c) {
                        deliver_event_here(c, SET_RAW_SKIP_FIELD);
                    }
                }
                continue;
            }
            // 0x3eb374: found; locate the end of the old field value.
            s4 = s0;
            s1 = s0;
            if c.lbu(s4) >= 0x20 {
                s1 = sx((s1 as u32).wrapping_add(1)) as u32;
                loop {
                    if c.lbu(s1) < 0x20 {
                        break;
                    }
                    s1 = sx((s1 as u32).wrapping_add(1)) as u32;
                    if event_due(c) {
                        deliver_event_here(c, SET_RAW_END_SCAN);
                    }
                }
            }
            if c.lbu(s1) != 0 {
                s1 = sx((s1 as u32).wrapping_add(1)) as u32;
            }
            t1 = c.lbu(temp) as u32;
            break;
        }
    }
    // 0x3eb434: count the temp term length.
    let old_len = sx((s1.wrapping_sub(s0)) as u32) as i64;
    let first_signed = (t1 as u8 as i8) as i64;
    let mut n: u32 = 0;
    if first_signed >= 32 {
        n = 1;
        loop {
            let ch = c.lb(temp.wrapping_add(n)) as i64;
            if ch < 32 {
                break;
            }
            n = n.wrapping_add(1);
            if event_due(c) {
                deliver_event_here(c, SET_RAW_TEMP_LEN);
            }
        }
    }
    // 0x3eb46c
    let mut cur = s1;
    let term_len = n.wrapping_add(1);
    let size_delta = term_len.wrapping_sub(old_len as u32) as i32;
    if c.lbu(cur) != 0 {
        cur = sx((cur as u32).wrapping_add(1)) as u32;
        loop {
            if c.lbu(cur) == 0 {
                break;
            }
            cur = sx((cur as u32).wrapping_add(1)) as u32;
            if event_due(c) {
                deliver_event_here(c, SET_RAW_RECORD_END);
            }
        }
    }
    // 0x3eb4a4
    cur = cur.wrapping_add(1);
    if size_delta > 0 {
        let avail = sx(record.wrapping_add(len).wrapping_sub(cur)) as i64;
        if avail < (size_delta as i64) {
            return Ok(0xffff_ffff);
        }
    }
    // 0x3eb4c8
    if size_delta == 0 {
        gcall(c, LIBC_MEMCMP, [s4, temp, term_len])?;
        if c.g[V0][0] == 0 {
            return Ok(0);
        }
    }
    // 0x3eb4e4
    if size_delta > 0 {
        let dst = sx(s1.wrapping_add(size_delta as u32)) as u32;
        let count = sx(cur.wrapping_sub(s1)) as u32;
        gcall(c, LIBC_MEMMOVE, [dst, s1, count])?;
    }
    // 0x3eb4f8
    if size_delta < 0 {
        let a1 = sx(s4.wrapping_sub(size_delta as u32)) as u32;
        let a2 = sx(cur.wrapping_sub(a1)) as u32;
        gcall(c, LIBC_MEMMOVE, [s4, a1, a2])?;
    }
    // 0x3eb510
    gcall(c, LIBC_MEMCPY, [s4, temp, term_len])?;
    let at = sx(s4.wrapping_add(term_len)) as u32;
    if c.lbu(at) != 0 {
        let divider_byte = c.lbu(divider_ptr(c));
        c.sb(at.wrapping_sub(1), divider_byte);
    } else {
        let divider_signed = c.lb(divider_ptr(c));
        if divider_signed == 0x0a {
            c.sb(at.wrapping_sub(1), 0x0a);
        } else {
            c.sb(at.wrapping_sub(1), 0);
        }
    }
    // 0x3eb54c
    Ok(term_len.wrapping_sub(1))
}

// --- TagFieldFind. -----------------------------------------------------------------------------

const FIND_NAME_END: u32 = 0x003e_b718;
const FIND_SCAN: u32 = 0x003e_b7ec;
const FIND_BACK: u32 = 0x003e_b798;

/// `char* TagFieldFind(char* record, const char* name)` (0x3eb6d8): find `name` (compared
/// case-insensitively through the fold table) before `=` or `:`, returning the value pointer
/// (after one skipped space) or 0 when missing.
pub fn tag_field_find(c: &mut Cpu, record: u32, name: u32) -> u32 {
    if record == 0 || c.lbu(record) == 0 {
        return 0;
    }
    if name == 0 || c.lbu(name) == 0 {
        return 0;
    }
    // 0x3eb70c: walk to the end of `name`.
    let mut term = name.wrapping_add(1);
    loop {
        if c.lbu(term) == 0 {
            break;
        }
        term = sx((term as u32).wrapping_add(1)) as u32;
        if event_due(c) {
            deliver_event_here(c, FIND_NAME_END);
        }
    }
    let name_end = term.wrapping_sub(1);
    let mut p = record;
    loop {
        // 0x3eb7ec
        let b = c.lbu(p) as u32;
        if b == 0 {
            return 0;
        }
        let sep_byte: u32;
        if b == b'=' as u32 {
            sep_byte = c.lbu(p.wrapping_add(1)) as u32;
        } else if b == b':' as u32 {
            sep_byte = c.lbu(p.wrapping_add(1)) as u32;
        } else {
            p = sx((p as u32).wrapping_add(1)) as u32;
            if event_due(c) {
                deliver_event_here(c, FIND_SCAN);
            }
            continue;
        }
        // 0x3eb80c
        let a2 = p.wrapping_sub(1);
        let proceed = if sep_byte >= 0x20 {
            true
        } else {
            c.lbu(p.wrapping_sub(1)) >= 0x21
        };
        if !proceed {
            return 0;
        }
        // 0x3eb758: match attempt, then walk back over the name.
        let mut a2 = a2;
        let mut a3 = name_end;
        let matched = 'match_attempt: {
            if a2 < record {
                break 'match_attempt None;
            }
            // 0x3eb764
            let rec_byte = c.lbu(p.wrapping_sub(1)) as u32;
            let nam_byte = c.lbu(a3) as u32;
            let rec_class = c.lbu(TAG_FOLD_TABLE.wrapping_add(rec_byte)) as u32;
            let nam_class = c.lbu(TAG_FOLD_TABLE.wrapping_add(nam_byte)) as u32;
            let t3 = p.wrapping_add(1);
            if rec_class != nam_class {
                break 'match_attempt None;
            }
            // 0x3eb784
            let ch = sep_byte & 0xff;
            let t1 = if (ch ^ 0x20) != 0 {
                t3
            } else {
                p.wrapping_add(2)
            };
            // 0x3eb798
            loop {
                if a3 != name {
                    a2 = a2.wrapping_sub(1);
                } else if a2 == record || c.lbu(a2.wrapping_sub(1)) < 0x21 {
                    break 'match_attempt Some(t1);
                } else {
                    a2 = a2.wrapping_sub(1);
                }
                // 0x3eb7bc
                let before = a2 < record;
                a3 = a3.wrapping_sub(1);
                if before {
                    break 'match_attempt None;
                }
                let v1 = c.lbu(a2) as u32;
                let a0 = c.lbu(a3) as u32;
                let rec_c = c.lbu(TAG_FOLD_TABLE.wrapping_add(v1)) as u32;
                let nam_c = c.lbu(TAG_FOLD_TABLE.wrapping_add(a0)) as u32;
                if rec_c == nam_c {
                    if event_due(c) {
                        deliver_event_here(c, FIND_BACK);
                    }
                } else {
                    break 'match_attempt None;
                }
            }
        };
        if let Some(v) = matched {
            return v;
        }
        // 0x3eb7e8
        p = sx((p as u32).wrapping_add(1)) as u32;
    }
}

// --- TagFieldFindSkipWs. -----------------------------------------------------------------------

/// `char* TagFieldFindSkipWs(char* record)` (0x3eb8b8): look up `"~~"`, then skip bytes 1..0x20;
/// returns the block pointer, or 0 when the field is missing or the block is empty.
pub fn tag_field_find_skip_ws(c: &mut Cpu, record: u32) -> R<u64> {
    let _ = gcall(c, TAG_FIELD_FIND, [record, TAG_BLOCK_MARKER])?;
    let mut v1 = c.g[V0][0];
    if v1 == 0 {
        return Ok(v1);
    }
    let mut v0 = c.lbu(v1 as u32) as u32;
    loop {
        if !(sx(v0.wrapping_sub(1)) < 0x20) {
            break;
        }
        v1 = sx((v1 as u32).wrapping_add(1));
        if event_due(c) {
            deliver_event_here(c, 0x003e_b8e0);
        }
        v0 = c.lbu(v1 as u32) as u32;
    }
    let last = c.lbu(v1 as u32);
    if last == 0 {
        v1 = 0;
    }
    Ok(v1)
}

// --- TagFieldDelete. ---------------------------------------------------------------------------

const DELETE_WALK: u32 = 0x003e_b940;
const DELETE_VALUE_SCAN: u32 = 0x003e_b960;
const DELETE_CTRL_SCAN: u32 = 0x003e_b988;
const DELETE_COPY: u32 = 0x003e_b9b0;

/// `int TagFieldDelete(char* record, const char* name)` (0x3eb918): remove the named field from
/// the record; returns 0 on success or -1 when the field is missing.
pub fn tag_field_delete(c: &mut Cpu, record: u32, name: u32) -> R<u32> {
    let _ = gcall(c, TAG_FIELD_FIND, [record, name])?;
    let field = c.g[V0][0];
    if field == 0 {
        return Ok(0xffff_ffff);
    }
    let s0 = sx(record);
    let mut a0 = field;
    let mut v1 = field;
    // 0x3eb940: walk back over the field name to its start or previous separator.
    loop {
        if a0 == s0 {
            break;
        }
        let prev = c.lbu((a0 as u32).wrapping_sub(1)) as u32;
        if prev < 0x21 {
            break;
        }
        a0 = sx((a0 as u32).wrapping_sub(1));
        if event_due(c) {
            deliver_event_here(c, DELETE_WALK);
        }
    }
    // 0x3eb964: skip the old value (bytes >= 0x20).
    let mut v0 = c.lbu(v1 as u32) as u32;
    while v0 >= 0x20 {
        v1 = sx((v1 as u32).wrapping_add(1));
        if event_due(c) {
            deliver_event_here(c, DELETE_VALUE_SCAN);
        }
        v0 = c.lbu(v1 as u32) as u32;
    }
    // 0x3eb97c/0x3eb98c: skip control characters 1..0x1f after the value.
    v0 = c.lbu(v1 as u32) as u32;
    while sx(v0.wrapping_sub(1)) < 0x1f {
        v1 = sx((v1 as u32).wrapping_add(1));
        if event_due(c) {
            deliver_event_here(c, DELETE_CTRL_SCAN);
        }
        v0 = c.lbu(v1 as u32) as u32;
    }
    // 0x3eb9a4: copy the tail down over the deleted field.
    let first = c.lbu(v1 as u32);
    if first == 0 {
        c.sb(a0 as u32, 0);
    } else {
        let mut ch = first;
        loop {
            c.sb(a0 as u32, ch);
            v1 = sx((v1 as u32).wrapping_add(1));
            ch = c.lbu(v1 as u32);
            let more = ch != 0;
            a0 = sx((a0 as u32).wrapping_add(1));
            if more {
                if event_due(c) {
                    deliver_event_here(c, DELETE_COPY);
                }
            } else {
                c.sb(a0 as u32, 0);
                break;
            }
        }
    }
    Ok(0)
}

// --- TagFieldRename. ---------------------------------------------------------------------------

const RENAME_WALK: u32 = 0x003e_ba40;
const RENAME_RECORD_END: u32 = 0x003e_bac0;
const RENAME_SHIFT: u32 = 0x003e_baf8;
const RENAME_COPY: u32 = 0x003e_bb20;

/// `int TagFieldRename(char* record, int len, const char* name, const char* value)` (0x3eb9e8):
/// rename the `name` field to `value`, shifting the tail when the name grows; returns 0, or -1
/// when the field is missing or the (inverted) room check trips. The original's shrink branch
/// with a non-empty tail spins forever; here it halts with a message.
pub fn tag_field_rename(c: &mut Cpu, record: u32, len: u32, name: u32, value: u32) -> R<u32> {
    let _ = gcall(c, TAG_FIELD_FIND, [record, name])?;
    let found = c.g[V0][0];
    if found == 0 {
        return Ok(0xffff_ffff);
    }
    let mut s0 = found as u32;
    // 0x3eba24: back over one space before the value, then the name start.
    let v1 = s0.wrapping_sub(1);
    let prev = c.lbu(v1) as u32;
    if (prev ^ 0x20) == 0 {
        s0 = v1;
    }
    let mut s1 = s0.wrapping_sub(1);
    s0 = s1;
    loop {
        if s1 == record {
            break;
        }
        let b = c.lbu(s1.wrapping_sub(1)) as u32;
        if b >= 0x21 {
            s1 = s1.wrapping_sub(1);
            if event_due(c) {
                deliver_event_here(c, RENAME_WALK);
            }
        } else {
            break;
        }
    }
    // 0x3eba58: strlen(value) and the length delta.
    let _ = gcall(c, LIBC_STRLEN, [value])?;
    let value_len = c.g[V0][0] as u32;
    let old_len = s0.wrapping_sub(s1);
    let delta = value_len.wrapping_sub(old_len) as i32;
    if delta < 0 {
        // 0x3eba70: the name shrinks.
        let ch = c.lbu(s0);
        if ch == 0 {
            c.sb(s0, 0);
        } else {
            let v1 = sx(s0.wrapping_add(delta as u32)) as u32;
            c.sb(v1, ch as u64);
            // The original loops here forever: neither S0 nor V1 advances.
            (c.hooks.fatal)(c, 0x003e_ba88, "TagFieldRename shrink with non-empty tail");
            return Ok(0);
        }
    }
    // 0x3ebaa8: grow path / inverted room check.
    let room_limit = len.wrapping_sub(delta as u32) as i32;
    if delta > 0 {
        let mut a2 = s0;
        if c.lbu(s0) != 0 {
            a2 = s0.wrapping_add(1);
            loop {
                if c.lbu(a2) == 0 {
                    break;
                }
                a2 = a2.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, RENAME_RECORD_END);
                }
            }
        }
        let tail_len = a2.wrapping_sub(record) as i32;
        if (tail_len as i64) < (room_limit as i64) {
            return Ok(0xffff_ffff);
        }
        if a2 != s0 {
            loop {
                let ch = c.lbu(a2) as u64;
                let dst = a2.wrapping_add(delta as u32);
                a2 = a2.wrapping_sub(1);
                let more = a2 != s0;
                c.sb(dst, ch);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, RENAME_SHIFT);
                }
            }
        }
    }
    // 0x3ebb18: copy the new name over the old one.
    let first = c.lb(value);
    if first != 0 {
        let mut src = value;
        let mut dstp = s1;
        let mut ch = c.lbu(src);
        loop {
            c.sb(dstp, ch);
            src = sx((src as u32).wrapping_add(1)) as u32;
            dstp = sx((dstp as u32).wrapping_add(1)) as u32;
            let v0 = c.lb(src);
            let more = v0 != 0;
            ch = c.lbu(src);
            if more {
                if event_due(c) {
                    deliver_event_here(c, RENAME_COPY);
                }
            } else {
                break;
            }
        }
    }
    Ok(0)
}

// --- TagFieldStrnzcpy. -------------------------------------------------------------------------

/// `int TagFieldStrnzcpy(char* dst, int len, const char* src)` (0x3ebb60): copy at most
/// `len-1` characters, NUL-terminate when `len > 0`, and return the number copied.
pub fn tag_field_strnzcpy(c: &mut Cpu, dst: u32, len: u32, src: u32) -> u32 {
    let mut left = sx(len);
    let mut d = dst;
    let mut s = src;
    if (left as i64) >= 2 {
        loop {
            if c.lb(s) == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_bb70);
            }
            let ch = c.lbu(s);
            c.sb(d, ch);
            left = sx((left as u32).wrapping_sub(1));
            s = sx((s as u32).wrapping_add(1)) as u32;
            d = sx((d as u32).wrapping_add(1)) as u32;
            if (left as i64) < 2 {
                break;
            }
        }
    }
    if (left as i64) > 0 {
        c.sb(d, 0);
    }
    len.wrapping_sub(left as u32)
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

fn a_tag_field_copy_tag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = tag_field_copy_tag(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_tag_field_set_raw(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_set_raw(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_tag_field_find(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = tag_field_find(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_tag_field_find_skip_ws(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_find_skip_ws(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_tag_field_delete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_delete(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_tag_field_rename(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_rename(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_u32(c, ra, r);
}

fn a_tag_field_strnzcpy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = tag_field_strnzcpy(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_b198, a_tag_field_copy_tag, "TagFieldCopyTag"),
    (0x003e_b1e0, a_tag_field_set_raw, "TagFieldSetRaw"),
    (0x003e_b6d8, a_tag_field_find, "TagFieldFind"),
    (0x003e_b8b8, a_tag_field_find_skip_ws, "TagFieldFindSkipWs"),
    (0x003e_b918, a_tag_field_delete, "TagFieldDelete"),
    (0x003e_b9e8, a_tag_field_rename, "TagFieldRename"),
    (0x003e_bb60, a_tag_field_strnzcpy, "TagFieldStrnzcpy"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2920;
    const MAGIC: u32 = 0x5e21_0023;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_FIND: u32 = 0x00; // 64-bit fake TagFieldFind answer
    const CFG_STRLEN: u32 = 0x08;
    const CFG_MEMCMP: u32 = 0x0c;

    const REC_BUF: u32 = DATA + 0x11000; // record / tag buffers (0x800)
    const TEMP_BUF: u32 = DATA + 0x12000; // temp / name / value strings (0x400)
    const NAME_BUF: u32 = DATA + 0x12400;
    const VALUE_BUF: u32 = DATA + 0x12800;
    const DST_BUF: u32 = DATA + 0x13000;

    fn put8(c: &mut Cpu, at: u32, v: u8) {
        c.bus.write8(at, v);
    }

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn write_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), b);
        }
    }

    fn write_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
        write_bytes(c, at, bytes);
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

    fn write_tag_tables(c: &mut Cpu) {
        // 0x4963c0: case-fold table (lowercase -> uppercase, everything else identity).
        for i in 0..256u32 {
            let f = if (b'a' as u32..=b'z' as u32).contains(&i) {
                (i - 32) as u8
            } else {
                i as u8
            };
            c.bus.write8(TAG_FOLD_TABLE.wrapping_add(i), f);
        }
        // 0x4964c0: name character-class table. Digits map to their ASCII byte, letters fold
        // to uppercase, '_' maps to itself, '=' and ':' map to 1, everything else 0.
        for i in 0..256u32 {
            let cls: u8 = if i == b'=' as u32 || i == b':' as u32 {
                1
            } else if (b'0' as u32..=b'9' as u32).contains(&i) {
                i as u8
            } else if (b'A' as u32..=b'Z' as u32).contains(&i) {
                i as u8
            } else if (b'a' as u32..=b'z' as u32).contains(&i) {
                (i - 32) as u8
            } else if i == b'_' as u32 {
                b'_'
            } else {
                0
            };
            c.bus.write8(TAG_CLASS_TABLE.wrapping_add(i), cls);
        }
        write_cstr(c, TAG_BLOCK_MARKER, b"~~");
        // Field divider at gp+0x1980 (normally '\n').
        c.bus.write8(GAME_GP.wrapping_add(FIELD_DIVIDER_GP), b'\n');
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_tag_find(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_find),
                ssx3_ee::s14::f_003eb6d8__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_FIND);
        answer(c, v);
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_STRLEN);
        answer(c, sx(v));
    }

    fn fake_memcmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcmp),
                ssx3_ee::s15::f_00415fc8__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_MEMCMP);
        answer(c, sx(v));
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
        let n = (c.g[A2][0] as u32).min(0x400);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        answer(c, sx(dst));
    }

    fn fake_memmove(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memmove),
                ssx3_ee::s15::f_0041610c__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = (c.g[A2][0] as u32).min(0x400);
        if dst <= src {
            for i in 0..n {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
        } else {
            for i in (0..n).rev() {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
        }
        answer(c, sx(dst));
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EB6D8),
            fake_tag_find,
            prev_cell(fake_tag_find),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
            fake_strlen,
            prev_cell(fake_strlen),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00415FC8),
            fake_memcmp,
            prev_cell(fake_memcmp),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
            fake_memcpy,
            prev_cell(fake_memcpy),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041610C),
            fake_memmove,
            prev_cell(fake_memmove),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn base_setup(c: &mut Cpu, seed: u32, entry: u32, salt: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64 ^ salt as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        put64(c, CFG + CFG_FIND, 0);
        put32(c, CFG + CFG_STRLEN, 0);
        put32(c, CFG + CFG_MEMCMP, 0);
        write_tag_tables(c);
        arm(c);
        r
    }

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:ident, $newf:ident $(,)?) => {
            fn $old(c: &mut Cpu) {
                ssx3_ee::s14::$oldf(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $newf(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- TagFieldCopyTag. ----------------------------------------------------------------------
    // Branches: null name (NUL at buf, dst returned full 64-bit), empty name, one-char name,
    // multi-char names; destination carries noncanonical upper words on some seeds (null/empty
    // paths return full registers, copy paths sign-extend as the old body does).

    result_pair!(
        old_copy_tag,
        new_copy_tag,
        f_003eb198__generated,
        a_tag_field_copy_tag
    );

    #[test]
    fn tag_field_copy_tag_boundary() {
        fakes::boundary_mapped(
            old_copy_tag,
            new_copy_tag,
            120,
            &|c, seed| {
                let mut r = base_setup(c, seed, 0x003e_b198, 1);
                fill(c, &mut r, DST_BUF, 0x80 / 4);
                fill(c, &mut r, NAME_BUF, 0x40 / 4);
                write_bytes(c, DST_BUF, &[0xaa; 0x40]);
                let name = if seed % 4 == 0 {
                    0
                } else {
                    let at = NAME_BUF + 0x10;
                    match seed % 6 {
                        0 => {
                            write_cstr(c, at, b"");
                            at
                        }
                        1 => {
                            write_cstr(c, at, b"a");
                            at
                        }
                        2 => {
                            write_cstr(c, at, b"tag");
                            at
                        }
                        3 => {
                            write_cstr(c, at, b"long_field_name");
                            at
                        }
                        4 => {
                            write_bytes(c, at, b"mix123_XY");
                            c.bus.write8(at.wrapping_add(9), 0);
                            at
                        }
                        _ => {
                            let len = (seed % 12) as usize + 1;
                            let bytes: Vec<u8> = (0..len)
                                .map(|i| b'a' + ((seed as usize + i) % 26) as u8)
                                .collect();
                            write_cstr(c, at, &bytes);
                            at
                        }
                    }
                };
                let dst = if seed % 4 == 0 || seed % 4 == 3 {
                    ((r.next_u32() as u64) << 32) | (DST_BUF + 8) as u64
                } else {
                    sx(DST_BUF + 8)
                };
                c.g[A0][0] = sx(DST_BUF);
                c.g[A1][0] = dst;
                c.g[A2][0] = sx(name);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TagFieldSetRaw. -----------------------------------------------------------------------
    // Branches: null record / null temp / blank temp; tilde append at empty record, after a
    // printable term (room and no-room), after divider and control tails; scan append at empty
    // record, printable tail, divider/control tail and at the len-1 limit; class-1 bare delimiter;
    // mismatching names (first class, compare loop mismatch, compare loop stop below class 2);
    // case-insensitive match; room fail/fit; memcmp equal/non-equal; shrink/grow/equal sizeDelta
    // memmoves; final divider vs NUL rewrite; high-byte temp first byte (signed class lookup).

    result_pair!(
        old_set_raw,
        new_set_raw,
        f_003eb1e0__generated,
        a_tag_field_set_raw
    );

    #[test]
    fn tag_field_set_raw_boundary() {
        fakes::boundary(old_set_raw, new_set_raw, 320, &|c, seed| {
            let mut r = base_setup(c, seed, 0x003e_b1e0, 2);
            fill(c, &mut r, REC_BUF, 0x200);
            fill(c, &mut r, TEMP_BUF, 0x100);
            // Default len is a large roomy buffer.
            let mut len: u32 = 0x100;
            let case = seed % 25;
            let mut rec_null = false;
            let mut temp_null = false;
            match case {
                0 => rec_null = true,
                1 => temp_null = true,
                2 => {
                    let blank = [0u8, 0x20, 0x1f][(seed / 24 % 3) as usize];
                    put8(c, TEMP_BUF, blank);
                    c.bus.write8(TEMP_BUF + 1, 0);
                }
                3 => {
                    // tilde, empty record
                    c.bus.write8(REC_BUF, 0);
                    write_cstr(c, TEMP_BUF, b"~x=1");
                }
                4 => {
                    // tilde, printable tail without divider: append divider, fits.
                    write_cstr(c, REC_BUF, b"abc");
                    write_cstr(c, TEMP_BUF, b"~x=1");
                }
                5 => {
                    // tilde, tail already ends with divider.
                    write_cstr(c, REC_BUF, b"abc\n");
                    write_cstr(c, TEMP_BUF, b"~y");
                }
                6 => {
                    // tilde, tail ends with a control byte.
                    write_cstr(c, REC_BUF, b"abc\x01");
                    write_cstr(c, TEMP_BUF, b"~z");
                }
                7 => {
                    // tilde, record ends exactly at len-1 (no divider room).
                    write_cstr(c, REC_BUF, b"abc");
                    write_cstr(c, TEMP_BUF, b"~x=1");
                    len = 4 + (seed / 24 % 2) as u32 * 2; // 4 (no write) / 6 (write)
                }
                8 => {
                    // scan append, empty record.
                    c.bus.write8(REC_BUF, 0);
                    write_cstr(c, TEMP_BUF, b"tag=1");
                }
                9 => {
                    // scan append, printable tail.
                    write_cstr(c, REC_BUF, b"abc");
                    write_cstr(c, TEMP_BUF, b"xyz=1");
                }
                10 => {
                    write_cstr(c, REC_BUF, b"abc\n");
                    write_cstr(c, TEMP_BUF, b"xyz=1");
                }
                11 => {
                    write_cstr(c, REC_BUF, b"abc\x01");
                    write_cstr(c, TEMP_BUF, b"xyz=1");
                }
                12 => {
                    // scan append at the len-1 limit (no divider write).
                    write_cstr(c, REC_BUF, b"abc");
                    write_cstr(c, TEMP_BUF, b"xyz=1");
                    len = 4;
                }
                13 => {
                    // bare delimiter '=' after whitespace: class-1 path.
                    write_cstr(c, REC_BUF, b"abc\n=\nxyz");
                    write_cstr(c, TEMP_BUF, b"abc=1");
                }
                14 => {
                    // colon separator, class-1 match with a field already present.
                    write_cstr(c, REC_BUF, b"k:old\nz=2");
                    write_cstr(c, TEMP_BUF, b"k:longer");
                    len = 0x100;
                }
                15 => {
                    // existing field, temp longer, room fail through small len.
                    let rec = b"abc=old\nxyz=zzz";
                    write_cstr(c, REC_BUF, rec);
                    write_cstr(c, TEMP_BUF, b"abc=longer");
                    let delta = 11u32 - 8u32; // term_len 11, old 8
                    len = rec.len() as u32 + 1 + delta - 1;
                }
                16 => {
                    // existing field, temp same length, memcmp equal -> 0.
                    write_cstr(c, REC_BUF, b"abc=old\nxyz=zzz");
                    write_cstr(c, TEMP_BUF, b"abc=new");
                    put32(c, CFG + CFG_MEMCMP, 0);
                }
                17 => {
                    // existing field, same length, memcmp non-equal -> copy path.
                    write_cstr(c, REC_BUF, b"abc=old\nxyz=zzz");
                    write_cstr(c, TEMP_BUF, b"abc=new");
                    put32(c, CFG + CFG_MEMCMP, 1);
                }
                18 => {
                    // existing field, temp shorter -> left memmove.
                    write_cstr(c, REC_BUF, b"abc=old\nxyz=zzz");
                    write_cstr(c, TEMP_BUF, b"abc=x");
                }
                19 => {
                    // case-insensitive match, uppercase record vs lowercase temp.
                    write_cstr(c, REC_BUF, b"ABC=old\nq=1");
                    write_cstr(c, TEMP_BUF, b"abc=NEWER");
                }
                20 => {
                    // mismatch in the compare loop after one matching char.
                    write_cstr(c, REC_BUF, b"abx=1\nq=2");
                    write_cstr(c, TEMP_BUF, b"abc=3");
                }
                21 => {
                    // compare loop stops when both classes are below 2 (punctuation).
                    write_cstr(c, REC_BUF, b"a-b=1\nq=2");
                    write_cstr(c, TEMP_BUF, b"a-b=3");
                }
                22 => {
                    // first char class 0 on both sides (punctuation).
                    write_cstr(c, REC_BUF, b"@=1");
                    write_cstr(c, TEMP_BUF, b"@=2");
                }
                23 => {
                    // multiple leading whitespace runs plus a mismatching field, then append.
                    write_cstr(c, REC_BUF, b"  qq=1\n  rr=2");
                    write_cstr(c, TEMP_BUF, b"rr=3");
                    len = 0x100;
                }
                _ => {
                    // high-byte record/temp first bytes exercise the signed temp lookup.
                    write_bytes(c, REC_BUF, &[0x80, b'=', b'1', 0]);
                    write_bytes(c, TEMP_BUF, &[0x80, 0]);
                }
            }
            let temp = if temp_null { 0 } else { TEMP_BUF };
            let record = if rec_null { 0 } else { REC_BUF };
            c.g[A0][0] = sx(record);
            c.g[A1][0] = sx(len);
            c.g[A2][0] = sx(temp);
        });
    }

    // --- TagFieldFind. -------------------------------------------------------------------------
    // Branches: null/empty record, null/empty name, match at record start, match after space,
    // '=' and ':' separators, space-after-separator skip, name length 1 and >1, case-insensitive
    // fold match, backwards match failure, boundary failure with the compare continuing one byte
    // before the name (mismatch there), bare separator line returning 0, non-separator scan, no
    // separator before NUL.

    // --- TagFieldFind2 is held under Rule 4 (see the module header). --------------------------

    // --- TagFieldFindSkipWs. -------------------------------------------------------------------

    result_pair!(
        old_find_skip_ws,
        new_find_skip_ws,
        f_003eb8b8__generated,
        a_tag_field_find_skip_ws
    );

    #[test]
    fn tag_field_find_skip_ws_boundary() {
        fakes::boundary(old_find_skip_ws, new_find_skip_ws, 120, &|c, seed| {
            let mut r = base_setup(c, seed, 0x003e_b8b8, 3);
            fill(c, &mut r, REC_BUF, 0x40);
            fill(c, &mut r, VALUE_BUF, 0x100);
            let at = VALUE_BUF + 0x10;
            put64(c, CFG + CFG_FIND, 0);
            let answer_v: u64 = match seed % 10 {
                0 => 0,
                1 => {
                    // leading control bytes then empty -> 0
                    write_bytes(c, at, &[0x20, 0x1f, 0x00]);
                    sx(at)
                }
                2 => {
                    write_cstr(c, at, b"");
                    sx(at)
                }
                3 => {
                    write_bytes(c, at, &[0x01, 0x20, b'A', 0]);
                    sx(at)
                }
                4 => {
                    write_bytes(c, at, &[0x20, 0x01, b'B', 0]);
                    sx(at)
                }
                5 => {
                    write_bytes(c, at, &[b'C', 0]);
                    sx(at)
                }
                6 => {
                    write_bytes(c, at, &[0x7f, b'D', 0]);
                    sx(at)
                }
                7 => {
                    let lead = (seed / 10 % 4) as usize + 1;
                    let mut bytes = vec![0x20u8; lead];
                    bytes.extend_from_slice(b"E");
                    bytes.push(0);
                    write_bytes(c, at, &bytes);
                    sx(at)
                }
                8 => {
                    // Noncanonical upper word survives when no byte is skipped.
                    write_bytes(c, at, &[b'F', 0]);
                    ((r.next_u32() as u64) << 32) | (at as u64)
                }
                _ => {
                    write_bytes(c, at, &[0x10, 0x20, 0x1f, 0, b'G', 0]);
                    sx(at)
                }
            };
            put64(c, CFG + CFG_FIND, answer_v);
            c.g[A0][0] = sx(REC_BUF);
        });
    }

    // --- TagFieldDelete. -----------------------------------------------------------------------

    // --- TagFieldRename and TagFieldStrnzcpy old/new wrappers. ---------------------------------

    result_pair!(
        old_delete,
        new_delete,
        f_003eb918__generated,
        a_tag_field_delete
    );

    #[test]
    fn tag_field_delete_boundary() {
        fakes::boundary(old_delete, new_delete, 160, &|c, seed| {
            let mut r = base_setup(c, seed, 0x003e_b918, 4);
            fill(c, &mut r, REC_BUF, 0x200);
            fill(c, &mut r, TEMP_BUF, 0x40);
            let answer_v: u64 = match seed % 10 {
                0 => 0, // missing
                1 => {
                    // field at start of the record
                    write_cstr(c, REC_BUF, b"abc=old\nxyz=1");
                    sx(REC_BUF + 4)
                }
                2 => {
                    // field after another field (walk back to record start)
                    write_cstr(c, REC_BUF, b"q=1\nabc=old\nxyz=2");
                    sx(REC_BUF + 8)
                }
                3 => {
                    // field with empty value ending at NUL
                    write_cstr(c, REC_BUF, b"abc=");
                    sx(REC_BUF + 4)
                }
                4 => {
                    // multiple control characters after the value
                    write_cstr(c, REC_BUF, b"abc=1\n\n\nxyz");
                    sx(REC_BUF + 4)
                }
                5 => {
                    // walk stops on a control byte before reaching the record start
                    write_cstr(c, REC_BUF, b"q\nabc=old\nxyz");
                    sx(REC_BUF + 6)
                }
                6 => {
                    // fake field pointer equals the record start
                    write_cstr(c, REC_BUF, b"abc=1\nxyz");
                    sx(REC_BUF)
                }
                7 => {
                    // value starts with a control byte
                    write_cstr(c, REC_BUF, b"abc=\nxyz=1");
                    sx(REC_BUF + 4)
                }
                8 => {
                    // long tail (copy loop, several rounds); value ends at NUL
                    let mut bytes = b"abc=".to_vec();
                    let tail_len = 8 + (seed / 10 % 48) as usize;
                    bytes.extend(std::iter::repeat(b'z').take(tail_len));
                    bytes.push(0);
                    write_bytes(c, REC_BUF, &bytes);
                    sx(REC_BUF + 4)
                }
                _ => {
                    // single-char value followed by spaces and a non-empty tail
                    write_cstr(c, REC_BUF, b"ab=1   tail");
                    sx(REC_BUF + 3)
                }
            };
            put64(c, CFG + CFG_FIND, answer_v);
            c.g[A0][0] = sx(REC_BUF);
            c.g[A1][0] = sx(TEMP_BUF);
        });
    }

    // --- TagFieldRename. -----------------------------------------------------------------------
    // Branches: missing field; found with space before value (back up); delta 0; delta > 0 with
    // room check tripping (fail) and passing (tail shift, several bytes); no tail at all; delta <
    // 0 with empty tail (*S0 == 0, reachable only by a fake field pointer just after a NUL); and
    // the copy loop with empty and non-empty new names. The non-empty-tail shrink branch is the
    // original's infinite loop and cannot be run under the 60 Hz boundary cycle budget; the
    // typed side halts there with a message.

    // --- TagFieldStrnzcpy. ---------------------------------------------------------------------

    result_pair!(
        old_rename,
        new_rename,
        f_003eb9e8__generated,
        a_tag_field_rename
    );

    #[test]
    fn tag_field_rename_boundary() {
        fakes::boundary(old_rename, new_rename, 160, &|c, seed| {
            let mut r = base_setup(c, seed, 0x003e_b9e8, 5);
            fill(c, &mut r, REC_BUF, 0x200);
            fill(c, &mut r, TEMP_BUF, 0x80);
            fill(c, &mut r, VALUE_BUF, 0x80);
            let mut len: u32 = 0x100;
            let case = seed % 10;
            let answer_v: u64;
            match case {
                0 => {
                    answer_v = 0;
                    write_cstr(c, VALUE_BUF, b"new");
                    put32(c, CFG + CFG_STRLEN, 3);
                }
                1 => {
                    // found normal field, delta 0 (value of length 3)
                    write_cstr(c, REC_BUF, b"abc=old\nxyz=1");
                    answer_v = sx(REC_BUF + 4);
                    write_cstr(c, VALUE_BUF, b"new");
                    put32(c, CFG + CFG_STRLEN, 3);
                }
                2 => {
                    // found normal field, grow but room check fails (big len)
                    write_cstr(c, REC_BUF, b"abc=old\nxyz=1");
                    answer_v = sx(REC_BUF + 4);
                    write_cstr(c, VALUE_BUF, b"newlo");
                    put32(c, CFG + CFG_STRLEN, 5);
                    len = 0x40;
                }
                3 => {
                    // found normal field, grow and room check passes (small len): shift tail
                    write_cstr(c, REC_BUF, b"abc=old\nxyz=1");
                    answer_v = sx(REC_BUF + 4);
                    write_cstr(c, VALUE_BUF, b"newlo");
                    put32(c, CFG + CFG_STRLEN, 5);
                    len = 6;
                }
                4 => {
                    // found value preceded by a space
                    write_cstr(c, REC_BUF, b"abc= old\nxyz=1");
                    answer_v = sx(REC_BUF + 5);
                    write_cstr(c, VALUE_BUF, b"newer");
                    put32(c, CFG + CFG_STRLEN, 5);
                    len = 6;
                }
                5 => {
                    // shrink with empty tail: fake Find returns a pointer after a NUL
                    write_cstr(c, REC_BUF, b"ab");
                    answer_v = sx(REC_BUF + 3);
                    write_cstr(c, VALUE_BUF, b"");
                    put32(c, CFG + CFG_STRLEN, 0);
                }
                6 => {
                    // grow with no tail (A2 == S0), room check passes
                    write_cstr(c, REC_BUF, b"ab");
                    answer_v = sx(REC_BUF + 3);
                    write_cstr(c, VALUE_BUF, b"new");
                    put32(c, CFG + CFG_STRLEN, 3);
                    len = 3;
                }
                7 => {
                    // grow with no tail, room check fails
                    write_cstr(c, REC_BUF, b"ab");
                    answer_v = sx(REC_BUF + 3);
                    write_cstr(c, VALUE_BUF, b"new");
                    put32(c, CFG + CFG_STRLEN, 3);
                    len = 0x40;
                }
                8 => {
                    // found field with empty new name and delta 0? (old len 2 vs strlen 2
                    // needs a 2-char new name; this case grows/shrinks based on value)
                    write_cstr(c, REC_BUF, b"ab=1\nz=2");
                    answer_v = sx(REC_BUF + 3);
                    write_cstr(c, VALUE_BUF, b"xy");
                    put32(c, CFG + CFG_STRLEN, 2);
                }
                _ => {
                    // long field name, grow and shift a longer tail
                    let name = b"abcdefgh";
                    let mut rec = name.to_vec();
                    rec.extend_from_slice(b"=1\n");
                    let tail = b"zzzzzzzzzzzz";
                    rec.extend_from_slice(tail);
                    write_cstr(c, REC_BUF, &rec);
                    answer_v = sx(REC_BUF + name.len() as u32 + 1);
                    write_cstr(c, VALUE_BUF, b"abcdefghijkl");
                    put32(c, CFG + CFG_STRLEN, 12);
                    len = 14;
                }
            }
            put64(c, CFG + CFG_FIND, answer_v);
            c.g[A0][0] = sx(REC_BUF);
            c.g[A1][0] = sx(len);
            c.g[A2][0] = sx(TEMP_BUF);
            c.g[A3][0] = sx(VALUE_BUF);
        });
    }

    result_pair!(
        old_strnzcpy,
        new_strnzcpy,
        f_003ebb60__generated,
        a_tag_field_strnzcpy
    );

    #[test]
    fn tag_field_strnzcpy_boundary() {
        fakes::boundary_mapped(
            old_strnzcpy,
            new_strnzcpy,
            160,
            &|c, seed| {
                let mut r = base_setup(c, seed, 0x003e_bb60, 6);
                fill(c, &mut r, DST_BUF, 0x40 / 4);
                fill(c, &mut r, TEMP_BUF, 0x40 / 4);
                write_bytes(c, DST_BUF, &[0xcc; 0x20]);
                let len_i: i32 = match seed % 12 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => -1,
                    5 => -7,
                    6 => 5,
                    7 => 10,
                    8 => 100,
                    _ => (seed % 16) as i32,
                };
                let len = len_i as u32;
                let src = if len_i < 2 {
                    0
                } else {
                    let at = TEMP_BUF + 0x10;
                    let slen: usize = match seed % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3 => 4,
                        _ => 12,
                    };
                    let bytes: Vec<u8> = (0..slen)
                        .map(|i| b'A' + ((seed as usize + i) % 26) as u8)
                        .collect();
                    write_cstr(c, at, &bytes);
                    at
                };
                c.g[A0][0] = sx(DST_BUF);
                c.g[A1][0] = sx(len);
                c.g[A2][0] = sx(src);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // TagFieldFind leaf wrapper and test (kept after the call-based ones because its wrapper uses
    // the generated body directly and no fake callees).

    fn old_find(c: &mut Cpu) {
        ssx3_ee::s14::f_003eb6d8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_find(c: &mut Cpu) {
        a_tag_field_find(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn tag_field_find_boundary() {
        fakes::boundary_mapped(
            old_find,
            new_find,
            240,
            &|c, seed| {
                let mut r = base_setup(c, seed, 0x003e_b6d8, 7);
                fill(c, &mut r, REC_BUF, 0x100);
                fill(c, &mut r, NAME_BUF, 0x80);
                let mut rec_ptr = REC_BUF;
                let mut name_ptr = NAME_BUF;
                match seed % 16 {
                    0 => rec_ptr = 0,
                    1 => {
                        c.bus.write8(REC_BUF, 0);
                    }
                    2 => name_ptr = 0,
                    3 => {
                        c.bus.write8(NAME_BUF, 0);
                        write_cstr(c, REC_BUF, b"a=1");
                    }
                    4 => {
                        write_cstr(c, REC_BUF, b"a=1");
                        write_cstr(c, NAME_BUF, b"a");
                    }
                    5 => {
                        write_cstr(c, REC_BUF, b"b:2");
                        write_cstr(c, NAME_BUF, b"b");
                    }
                    6 => {
                        write_cstr(c, REC_BUF, b"ab=1");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                    7 => {
                        write_cstr(c, REC_BUF, b" ab=1");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                    8 => {
                        write_cstr(c, REC_BUF, b"AB=1");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                    9 => {
                        // match at start, space after separator
                        write_cstr(c, REC_BUF, b"ab= 1");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                    10 => {
                        // backwards match mismatch after the last char matched
                        write_cstr(c, REC_BUF, b"xb=1");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                    11 => {
                        // boundary fails; compare continues one byte before the name and fails
                        put8(c, NAME_BUF, b'q');
                        write_cstr(c, NAME_BUF + 1, b"ab");
                        name_ptr = NAME_BUF + 1;
                        write_cstr(c, REC_BUF, b"xab=1");
                    }
                    12 => {
                        // bare separator line: control after separator and whitespace before
                        write_cstr(c, REC_BUF, b" =\nab=2");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                    13 => {
                        // no separator anywhere
                        write_cstr(c, REC_BUF, b"abcdef");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                    14 => {
                        // mismatch at first char, then real field later in the record
                        write_cstr(c, REC_BUF, b"zz=0\nab=7");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                    _ => {
                        // separator ':' with control after it but non-space before it
                        write_cstr(c, REC_BUF, b"ab:\x01xy");
                        write_cstr(c, NAME_BUF, b"ab");
                    }
                }
                c.g[A0][0] = sx(rec_ptr);
                c.g[A1][0] = sx(name_ptr);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
