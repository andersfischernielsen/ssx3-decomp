//! DirtySock field names, text records and numeric writers.
//!
//! Guest records keep their addresses. A request constructed in Rust holds its bytes
//! until the send. Both forms read the game's class, fold, flag and divider tables.
//! The guest entry for each writer lends a complete field to TagFieldSetRaw.
//!
//! `TagFieldRename`'s shrink-with-non-empty-tail path is the original's endless spin (it never
//! advances its pointers); the typed body halts with a message there instead of spinning.
//! Kernel services: none.

use crate::abi::{arg64, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const LIBC_MEMCMP: u32 = 0x0041_5fc8;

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
            n = sx(n.wrapping_add(1)) as u32;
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
/// Keep the owned edit in `store_field` in sync with this entry.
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
                        s0 = sx(s0.wrapping_add(1)) as u32;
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
                if (prev as u64) != c.lb(divider_ptr(c)) && sx(s0) < limit {
                    c.sb(s0, divider_byte as u64);
                    s0 = sx(s0.wrapping_add(1)) as u32;
                    c.sb(s0, 0);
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
                s0 = sx(s0.wrapping_add(1)) as u32;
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
                    a3 = sx(a3.wrapping_add(1)) as u32;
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
                s0 = sx(s0.wrapping_add(1)) as u32;
                loop {
                    let ch = c.lbu(s0) as u32;
                    if ch < 0x20 {
                        break;
                    }
                    s0 = sx(s0.wrapping_add(1)) as u32;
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
                s1 = sx(s1.wrapping_add(1)) as u32;
                loop {
                    if c.lbu(s1) < 0x20 {
                        break;
                    }
                    s1 = sx(s1.wrapping_add(1)) as u32;
                    if event_due(c) {
                        deliver_event_here(c, SET_RAW_END_SCAN);
                    }
                }
            }
            if c.lbu(s1) != 0 {
                s1 = sx(s1.wrapping_add(1)) as u32;
            }
            t1 = c.lbu(temp) as u32;
            break;
        }
    }
    // 0x3eb434: count the temp term length.
    let old_len = sx(s1.wrapping_sub(s0)) as i64;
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
        cur = sx(cur.wrapping_add(1)) as u32;
        loop {
            if c.lbu(cur) == 0 {
                break;
            }
            cur = sx(cur.wrapping_add(1)) as u32;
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
        ssx3_game_sys::string::call_memmove(c, dst, s1, count)?;
    }
    // 0x3eb4f8
    if size_delta < 0 {
        let a1 = sx(s4.wrapping_sub(size_delta as u32)) as u32;
        let a2 = sx(cur.wrapping_sub(a1)) as u32;
        ssx3_game_sys::string::call_memmove(c, s4, a1, a2)?;
    }
    // 0x3eb510
    ssx3_game_lib::memory::call_memcpy_a(c, s4, temp, term_len)?;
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
const FIND_MATCH: u32 = 0x003e_b758;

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
        term = sx(term.wrapping_add(1)) as u32;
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

        let sep_byte: u32 = if b == b'=' as u32 {
            c.lbu(p.wrapping_add(1)) as u32
        } else if b == b':' as u32 {
            c.lbu(p.wrapping_add(1)) as u32
        } else {
            p = sx(p.wrapping_add(1)) as u32;
            if event_due(c) {
                deliver_event_here(c, FIND_SCAN);
            }
            continue;
        };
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
        if event_due(c) {
            deliver_event_here(c, FIND_MATCH);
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
        p = sx(p.wrapping_add(1)) as u32;
    }
}

/// [`tag_field_find`] in an owned text: where the value of `name` starts. Nothing before the text
/// or the name counts as part of it. The original read the byte before its buffer there.
pub(crate) fn find_in_text(c: &mut Cpu, text: &[u8], name: &[u8]) -> Option<usize> {
    let poll = |c: &mut Cpu, head| {
        if event_due(c) {
            deliver_event_here(c, head);
        }
    };
    let class = |c: &mut Cpu, byte: u8| c.lbu(TAG_FOLD_TABLE + u32::from(byte));
    if text.is_empty() || name.is_empty() {
        return None;
    }
    for _ in 1..name.len() {
        poll(c, FIND_NAME_END);
    }
    for (at, &byte) in text.iter().enumerate() {
        if !matches!(byte, b'=' | b':') {
            poll(c, FIND_SCAN);
            continue;
        }
        let next = text.get(at + 1).copied().unwrap_or(0);
        let blank_before = |i: usize| i == 0 || text[i - 1] < 0x21;
        if next < 0x20 && blank_before(at) {
            return None;
        }
        poll(c, FIND_MATCH);
        for (n, &letter) in name.iter().rev().enumerate() {
            if n == at || class(c, text[at - 1 - n]) != class(c, letter) {
                break;
            }
            if n > 0 {
                poll(c, FIND_BACK);
            }
            if n + 1 == name.len() && blank_before(at - n - 1) {
                return Some(at + 1 + usize::from(next == b' '));
            }
        }
    }
    None
}

// --- TagFieldFindSkipWs. -----------------------------------------------------------------------

/// `char* TagFieldFindSkipWs(char* record)` (0x3eb8b8): look up `"~~"`, then skip bytes 1..0x20;
/// returns the block pointer, or 0 when the field is missing or the block is empty.
pub fn tag_field_find_skip_ws(c: &mut Cpu, record: u32) -> R<u64> {
    let _ = call_tag_field_find(c, record, TAG_BLOCK_MARKER)?;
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
    let _ = call_tag_field_find(c, record, name)?;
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
    let _ = call_tag_field_find(c, record, name)?;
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
    let _ = ssx3_game_lib::memory::call_strlen_a(c, value)?;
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
            c.sb(v1, ch);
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
                let ch = c.lbu(a2);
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
            src = sx(src.wrapping_add(1)) as u32;
            dstp = sx(dstp.wrapping_add(1)) as u32;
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
    copy_text(c, len, src, |c, offset, b| {
        c.sb(dst.wrapping_add(offset), b)
    })
}

/// Return exactly the bytes a bounded copy would write, including its NUL.
/// A nonpositive limit leaves the destination untouched.
pub fn strnzcpy_value(c: &mut Cpu, len: u32, src: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    copy_text(c, len, src, |_, _, b| bytes.push(b as u8));
    bytes
}

fn copy_text(c: &mut Cpu, len: u32, src: u32, mut write: impl FnMut(&mut Cpu, u32, u64)) -> u32 {
    let mut left = sx(len);
    let mut d = 0u32;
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
            write(c, d, ch);
            left = sx((left as u32).wrapping_sub(1));
            s = sx(s.wrapping_add(1)) as u32;
            d = sx(d.wrapping_add(1)) as u32;
            if (left as i64) < 2 {
                break;
            }
        }
    }
    if (left as i64) > 0 {
        write(c, d, 0);
    }
    len.wrapping_sub(left as u32)
}

// --- Tag records and field writers. ------------------------------------------------------------

const TAG_FIELD_SET_RAW: u32 = 0x003e_b1e0;
const TAG_FIELD_DELETE: u32 = 0x003e_b918;
const FLAG_LETTERS: u32 = 0x0049_65c0;
const FIND2_FRAME: u32 = 0x130;
const NUMBER_FRAME: u32 = 0x160;
const FLAGS_FRAME: u32 = 0x160;
const ADDRESS_FRAME: u32 = 0x180;
const DIVIDE_DIGITS: u32 = 0x003e_be98;
const COPY_DIGITS: u32 = 0x003e_bee0;
const FLAGS_SHIFT: u32 = 0x003e_bf70;
const ADDRESS_OCTET: u32 = 0x003e_c030;

/// The limit includes the terminating NUL. Owned bytes exclude it until the send.
/// The owned editor takes any record up to its first NUL, a server's too, with a nonzero divider.
/// Delete takes a single-token name. It excludes records where '=' or ':' precedes
/// a space, or where the separator starts a token (at the start or after a blank
/// or control) and is followed by a control or NUL.
/// The pointer entries keep the original search and deletion rules for those inputs.
pub(crate) enum TagRecord {
    Guest { address: u64, limit: u64 },
    Owned { bytes: Vec<u8>, limit: usize },
}

pub(crate) fn append_text(c: &mut Cpu, bytes: &mut Vec<u8>, mut at: u32) {
    loop {
        let byte = c.lbu(at) as u8;
        if byte == 0 {
            break;
        }
        bytes.push(byte);
        at = at.wrapping_add(1);
    }
}

/// Write `bytes` and a NUL where the next guest call reads them.
pub(crate) fn write_text(c: &mut Cpu, dst: u32, bytes: &[u8]) {
    for (i, &byte) in bytes.iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), byte.into());
    }
    c.sb(dst.wrapping_add(bytes.len() as u32), 0);
}

/// The bytes lent for `text` at `offset` in an old `frame`-byte frame (the address the old body
/// gave it), grown for unbounded names or values.
pub(crate) fn field_lend(frame: u32, offset: u32, text: &[u8]) -> u32 {
    frame.max(offset + text.len() as u32 + 1)
}

fn field_call(c: &mut Cpu, target: u32, args: [u64; 3]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(&args, 4))?.v0)
}

impl TagRecord {
    pub(crate) fn new(limit: u32) -> Self {
        Self::Owned {
            bytes: Vec::new(),
            limit: limit as usize,
        }
    }

    pub(crate) fn guest(address: u64, limit: u64) -> Self {
        Self::Guest { address, limit }
    }

    /// Publish the completed record in the outgoing call's frame.
    pub(crate) fn lend(&self, c: &mut Cpu, sp: u32) {
        match self {
            Self::Owned { bytes, .. } => write_text(c, sp, bytes),
            Self::Guest { .. } => unreachable!("guest records already have an address"),
        }
    }

    pub(crate) fn prefix(&mut self, c: &mut Cpu, name: u64) -> Vec<u8> {
        let mut text = Vec::new();
        if name as u32 == 0 {
            match self {
                Self::Guest { address, .. } => c.sb(*address as u32, 0),
                Self::Owned { bytes, .. } => bytes.clear(),
            }
        } else {
            append_text(c, &mut text, name as u32);
            text.push(b'=');
        }
        text
    }

    pub(crate) fn finish(
        &mut self,
        c: &mut Cpu,
        field: Vec<u8>,
        frame: u32,
        offset: u32,
        before: impl FnOnce(u32) -> u64,
    ) -> R<u64> {
        match self {
            Self::Guest { address, limit } => {
                lend(c, field_lend(frame, offset, &field), |c, sp| {
                    let at = sp.wrapping_add(offset);
                    write_text(c, at, &field);
                    c.g[V0][0] = before(at);
                    field_call(c, TAG_FIELD_SET_RAW, [*address, *limit, sx(at)])
                })
            }
            Self::Owned { bytes, limit } => Ok(store_field(c, bytes, *limit, &field)),
        }
    }

    pub(crate) fn delete(&mut self, c: &mut Cpu, name: u64) -> R<u64> {
        match self {
            Self::Guest { address, .. } => {
                field_call(c, TAG_FIELD_DELETE, [*address, name, 0])?;
            }
            Self::Owned { bytes, .. } if name as u32 != 0 => {
                let mut key = Vec::new();
                append_text(c, &mut key, name as u32);
                if !key.is_empty() {
                    for (pos, &sep) in bytes.iter().enumerate() {
                        if !matches!(sep, b'=' | b':') || pos < key.len() {
                            continue;
                        }
                        let begin = pos - key.len();
                        if begin > 0 && bytes[begin - 1] >= 0x21 {
                            continue;
                        }
                        if !bytes[begin..pos].iter().zip(&key).all(|(&a, &b)| {
                            c.lbu(TAG_FOLD_TABLE + a as u32) == c.lbu(TAG_FOLD_TABLE + b as u32)
                        }) {
                            continue;
                        }
                        let mut end = pos + 1;
                        while end < bytes.len() && bytes[end] >= 0x20 {
                            end += 1;
                        }
                        while end < bytes.len() && bytes[end] < 0x20 {
                            end += 1;
                        }
                        bytes.drain(begin..end);
                        break;
                    }
                }
            }
            Self::Owned { .. } => {}
        }
        Ok(0)
    }

    /// `int TagFieldSetNumber(char* record, int len, const char* name, int value)` (0x3ebe40).
    /// Append the decimal representation used by the lobby protocol. The sign
    /// test is wide but negation and division operate on signed words.
    pub(crate) fn set_number(&mut self, c: &mut Cpu, name: u64, value: u64) -> R<u64> {
        let mut field = self.prefix(c, name);
        let magnitude = if (value as i64) < 0 {
            field.push(b'-');
            i64::from((value as i32).wrapping_neg())
        } else {
            value as i64
        };
        let start = field.len();
        let mut n = magnitude as i32;
        if magnitude > 0 {
            loop {
                field.push((i32::from(b'0') + n % 10) as u8);
                n /= 10;
                if n <= 0 {
                    break;
                }
            }
            field[start..].reverse();
        } else {
            field.push(b'0');
        }
        let digits = field.len() - start;
        self.number_field(c, field, digits - 1, digits - 1)
    }

    fn number_field(
        &mut self,
        c: &mut Cpu,
        field: Vec<u8>,
        mut divisions: usize,
        mut copies: usize,
    ) -> R<u64> {
        // Both loops can yield. Keep the finished digits in Rust across a
        // pointer entry's re-entry, including the unconsumed event checks.
        while divisions + copies > 0 {
            let head = if divisions != 0 {
                divisions -= 1;
                DIVIDE_DIGITS
            } else {
                copies -= 1;
                COPY_DIGITS
            };
            if event_due(c) {
                if let Self::Guest { address, limit } = *self {
                    // Resumed by the stack pointer the thread comes back on.
                    let sp = c.g[SP][0];
                    let ra = c.g[RA][0];
                    if crate::events::deliver_event(c, head) {
                        c.state::<PendingNumbers>().0.push(PendingNumber {
                            address,
                            limit,
                            sp,
                            ra,
                            field,
                            divisions,
                            copies,
                        });
                        return Err(Unwound);
                    }
                } else {
                    deliver_event_here(c, head);
                }
            }
        }
        self.finish(c, field, NUMBER_FRAME, 0, |_| 0)
    }

    /// `int TagFieldSetFlags(char* record, int len, const char* name, int flags)` (0x3ebf28).
    /// Select flag letters in table order, continuing the arithmetic shift until the terminator.
    pub(crate) fn set_flags(&mut self, c: &mut Cpu, name: u64, mut bits: u64) -> R<u64> {
        let mut field = self.prefix(c, name);
        let mut p = FLAG_LETTERS;
        let mut before = None;
        if bits != 0 {
            let mut ch = c.lbu(p);
            before = Some(0);
            while ch != 0 {
                if bits & 1 != 0 {
                    field.push(ch as u8);
                    before = Some(ch);
                }
                bits = ((bits as i32) >> 1) as i64 as u64;
                if bits == 0 {
                    break;
                }
                p = p.wrapping_add(1);
                ch = c.lbu(p);
                before = Some(bits & 1);
                if ch != 0 && event_due(c) {
                    deliver_event_here(c, FLAGS_SHIFT);
                }
            }
        }
        let end = field.len() as u32;
        self.finish(c, field, FLAGS_FRAME, 0, |at| {
            before.unwrap_or_else(|| sx(at.wrapping_add(end)))
        })
    }

    /// `int TagFieldSetAddress(char* record, int len, const char* name, unsigned addr)` (0x3ebfc8).
    /// Write the high octet first, without zero padding.
    pub(crate) fn set_address(&mut self, c: &mut Cpu, name: u64, address: u64) -> R<u64> {
        let mut field = self.prefix(c, name);
        for (i, octet) in (address as u32).to_be_bytes().into_iter().enumerate() {
            if i != 0 {
                if event_due(c) {
                    deliver_event_here(c, ADDRESS_OCTET);
                }
                field.push(b'.');
            }
            field.extend_from_slice(octet.to_string().as_bytes());
        }
        let last = u64::from(*field.last().unwrap());
        self.finish(c, field, ADDRESS_FRAME, 0x10, |_| last)
    }
}

struct PendingNumber {
    address: u64,
    limit: u64,
    sp: u64,
    ra: u64,
    field: Vec<u8>,
    divisions: usize,
    copies: usize,
}
#[derive(Default)]
struct PendingNumbers(Vec<PendingNumber>);

/// Owned counterpart of `tag_field_set_raw`. Class 1 introduces the
/// value. A tilde starts a block and always appends, even for a repeated key.
pub(crate) fn store_field(c: &mut Cpu, bytes: &mut Vec<u8>, limit: usize, field: &[u8]) -> u64 {
    if field.first().copied().unwrap_or(0) < 0x21 {
        return u64::MAX;
    }
    let divider = c.lbu(divider_ptr(c)) as u8;
    let mut begin = 0;
    let mut end = 0;
    if field[0] == b'~' {
        begin = bytes.len();
    }
    while begin < bytes.len() {
        if bytes[begin] < 0x21 {
            begin += 1;
            continue;
        }
        end = begin;
        if c.lbu(TAG_CLASS_TABLE + bytes[begin] as u32) == 1 {
            break;
        }
        let mut i = 0;
        let same = loop {
            let a = bytes.get(begin + i).copied().unwrap_or(0);
            let b = field.get(i).copied().unwrap_or(0);
            let left = c.lbu(TAG_CLASS_TABLE + u32::from(a));
            let right = c.lbu(TAG_CLASS_TABLE.wrapping_add(b as i8 as u32));
            if left != right || left < 2 {
                break left + right == 2;
            }
            i += 1;
        };
        while end < bytes.len() && bytes[end] >= 0x20 {
            end += 1;
        }
        if end < bytes.len() {
            end += 1;
        }
        if same {
            break;
        }
        begin = end;
    }
    if begin == bytes.len() {
        if let Some(&prev) = bytes.last()
            && prev >= 0x20
            && i16::from(prev) != i16::from(divider as i8)
            && begin + 1 < limit
            && divider != 0
        {
            bytes.push(divider);
            begin += 1;
        }
        end = begin;
    }
    let n = field.iter().take_while(|&&b| (b as i8) >= 32).count();
    if bytes.len() - (end - begin) + n + 2 > limit {
        return u64::MAX;
    }
    let mut term = field[..n].to_vec();
    let next = field.get(n).copied().unwrap_or(0);
    if end - begin == n + 1 && bytes[begin..end - 1] == term && bytes[end - 1] == next {
        return 0;
    }
    if divider != 0 && (end < bytes.len() || divider == b'\n') {
        term.push(divider);
    }
    bytes.splice(begin..end, term);
    n as u64
}

/// `char* TagFieldFind2(char* record, const char* prefix, const char* name)` (0x3eb840).
/// Find a field by two optional name components. Only the joined name needs a lend.
fn tag_field_find2(c: &mut Cpu, record: u64, prefix: u64, name: u64) -> R<u64> {
    if prefix == 0 || name == 0 {
        return field_call(
            c,
            TAG_FIELD_FIND,
            [record, if prefix == 0 { name } else { prefix }, 0],
        );
    }
    let mut joined = Vec::new();
    append_text(c, &mut joined, prefix as u32);
    append_text(c, &mut joined, name as u32);
    lend(c, field_lend(FIND2_FRAME, 0, &joined), |c, at| {
        write_text(c, at, &joined);
        c.g[V0][0] = sx(at);
        field_call(c, TAG_FIELD_FIND, [record, sx(at), 0])
    })
}

fn a_tag_field_find2(c: &mut Cpu) {
    adapt(c, e_tag_field_find2)
}

fn e_tag_field_find2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_find2(c, a.d(0), a.d(1), a.d(2))?))
}
fn a_tag_field_set_number(c: &mut Cpu) {
    if matches!(c.pc, DIVIDE_DIGITS | COPY_DIGITS) {
        let sp = c.g[SP][0];
        let pending = &mut c.state::<PendingNumbers>().0;
        let i = pending
            .iter()
            .rposition(|p| p.sp == sp)
            .expect("resuming a suspended number");
        let saved = pending.remove(i);
        let result = TagRecord::guest(saved.address, saved.limit).number_field(
            c,
            saved.field,
            saved.divisions,
            saved.copies,
        );
        done_u64(c, saved.ra, result);
    } else {
        let ra = c.g[RA][0];
        let result =
            TagRecord::guest(arg64(c, 0), arg64(c, 1)).set_number(c, arg64(c, 2), arg64(c, 3));
        done_u64(c, ra, result);
    }
}
fn a_tag_field_set_flags(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = TagRecord::guest(arg64(c, 0), arg64(c, 1)).set_flags(c, arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, result);
}
fn a_tag_field_set_address(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result =
        TagRecord::guest(arg64(c, 0), arg64(c, 1)).set_address(c, arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, result);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_tag_field_copy_tag(c: &mut Cpu) {
    adapt(c, e_tag_field_copy_tag)
}

fn e_tag_field_copy_tag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_copy_tag(c, a.w(0), a.d(1), a.w(2))))
}

fn a_tag_field_set_raw(c: &mut Cpu) {
    adapt(c, e_tag_field_set_raw)
}

fn e_tag_field_set_raw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(tag_field_set_raw(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_tag_field_find(c: &mut Cpu) {
    adapt(c, e_tag_field_find)
}

fn e_tag_field_find(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(tag_field_find(c, a.w(0), a.w(1))))
}

fn a_tag_field_find_skip_ws(c: &mut Cpu) {
    adapt(c, e_tag_field_find_skip_ws)
}

fn e_tag_field_find_skip_ws(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_find_skip_ws(c, a.w(0))?))
}

fn a_tag_field_delete(c: &mut Cpu) {
    adapt(c, e_tag_field_delete)
}

fn e_tag_field_delete(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(tag_field_delete(c, a.w(0), a.w(1))?))
}

fn a_tag_field_rename(c: &mut Cpu) {
    adapt(c, e_tag_field_rename)
}

fn e_tag_field_rename(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(tag_field_rename(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_tag_field_strnzcpy(c: &mut Cpu) {
    adapt(c, e_tag_field_strnzcpy)
}

fn e_tag_field_strnzcpy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(tag_field_strnzcpy(c, a.w(0), a.w(1), a.w(2))))
}

/// The replacements of this unit: (address, adapter, name).
/// TagFieldFind called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tag_field_find(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003eb6d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tag_field_find)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let v = tag_field_find(c, x0, x1);
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// TagFieldSetNumber called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tag_field_set_number(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ebe40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tag_field_set_number)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        if matches!(c.pc, DIVIDE_DIGITS | COPY_DIGITS) {
            let sp = c.g[SP][0];
            let pending = &mut c.state::<PendingNumbers>().0;
            let i = pending
                .iter()
                .rposition(|p| p.sp == sp)
                .expect("resuming a suspended number");
            let saved = pending.remove(i);
            let result = TagRecord::guest(saved.address, saved.limit).number_field(
                c,
                saved.field,
                saved.divisions,
                saved.copies,
            );
            done_u64(c, saved.ra, result);
        } else {
            let ra = c.g[RA][0];
            let result = TagRecord::guest(ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1))
                .set_number(c, ssx3_ee_rt::cpu::sx(x2), ssx3_ee_rt::cpu::sx(x3));
            done_u64(c, ra, result);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// TagFieldSetFlags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tag_field_set_flags(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ebf28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tag_field_set_flags)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let result = TagRecord::guest(ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1)).set_flags(
            c,
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_u64(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// TagFieldSetAddress called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tag_field_set_address(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ebfc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tag_field_set_address)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let result = TagRecord::guest(ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1))
            .set_address(c, ssx3_ee_rt::cpu::sx(x2), ssx3_ee_rt::cpu::sx(x3));
        done_u64(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// TagFieldStrnzcpy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tag_field_strnzcpy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ebb60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tag_field_strnzcpy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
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
        let v = tag_field_strnzcpy(c, x0, x1, x2);
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_b198, a_tag_field_copy_tag, "TagFieldCopyTag"),
    (0x003e_b1e0, a_tag_field_set_raw, "TagFieldSetRaw"),
    (0x003e_b6d8, a_tag_field_find, "TagFieldFind"),
    (0x003e_b840, a_tag_field_find2, "TagFieldFind2"),
    (0x003e_b8b8, a_tag_field_find_skip_ws, "TagFieldFindSkipWs"),
    (0x003e_b918, a_tag_field_delete, "TagFieldDelete"),
    (0x003e_b9e8, a_tag_field_rename, "TagFieldRename"),
    (0x003e_bb60, a_tag_field_strnzcpy, "TagFieldStrnzcpy"),
    (0x003e_be40, a_tag_field_set_number, "TagFieldSetNumber"),
    (0x003e_bf28, a_tag_field_set_flags, "TagFieldSetFlags"),
    (0x003e_bfc8, a_tag_field_set_address, "TagFieldSetAddress"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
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

    pub(crate) fn write_tag_tables(c: &mut Cpu) {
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
            return fall_back(c);
        }
        let v = c.bus.read64(CFG + CFG_FIND);
        answer(c, v);
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG + CFG_STRLEN);
        answer(c, sx(v));
    }

    fn fake_memcmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG + CFG_MEMCMP);
        answer(c, sx(v));
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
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
            return fall_back(c);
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
        hook(0x003e_b6d8, fake_tag_find);
        hook(0x0041_6810, fake_strlen);
        hook(0x0041_5fc8, fake_memcmp);
        hook(0x0041_605c, fake_memcpy);
        hook(0x0041_610c, fake_memmove);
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
        ($new:ident, $newf:ident $(,)?) => {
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

    result_pair!(new_copy_tag, a_tag_field_copy_tag);

    #[test]
    fn tag_field_copy_tag_boundary() {
        fakes::boundary_mapped(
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

    result_pair!(new_set_raw, a_tag_field_set_raw);

    #[test]
    fn tag_field_set_raw_boundary() {
        fakes::boundary(new_set_raw, 320, &|c, seed| {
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

    result_pair!(new_find_skip_ws, a_tag_field_find_skip_ws);

    #[test]
    fn tag_field_find_skip_ws_boundary() {
        fakes::boundary(new_find_skip_ws, 120, &|c, seed| {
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

    result_pair!(new_delete, a_tag_field_delete);

    #[test]
    fn tag_field_delete_boundary() {
        fakes::boundary(new_delete, 160, &|c, seed| {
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

    result_pair!(new_rename, a_tag_field_rename);

    #[test]
    fn tag_field_rename_boundary() {
        fakes::boundary(new_rename, 160, &|c, seed| {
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

    result_pair!(new_strnzcpy, a_tag_field_strnzcpy);

    #[test]
    fn tag_field_strnzcpy_boundary() {
        fakes::boundary_mapped(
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

    fn new_find(c: &mut Cpu) {
        a_tag_field_find(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn tag_field_find_boundary() {
        fakes::boundary_mapped(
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

#[cfg(test)]
pub(crate) use writer_tests::{journal_vectors, sp_token, writer_fixture};

#[cfg(test)]
mod writer_tests {
    use super::*;
    use crate::difftest::{
        DATA, GAME_GP, elf_image,
        fakes::{self, fall_back, hook},
        fresh,
    };

    const GATE: u32 = DATA + 0x2ba0;
    const RECORD: u32 = DATA + 0x34138;
    const NAME: u32 = DATA + 0x34507;
    const VALUE: u32 = DATA + 0x34618;
    const SENT: u32 = DATA + 0x34a10;
    const RESULT: u32 = DATA + 0x34e00;
    const MODE: u32 = RESULT + 0x50;
    const BUILD: u32 = 0xda87_1312;
    const INSPECT: u32 = 0x5abb_0031;

    // Run the private writer once on the reference side of a request. The real
    // installed record primitives below perform its edits, including replacements.
    pub(crate) fn writer_fixture(c: &mut Cpu) {
        macro_rules! intercept {
            ($name:ident,$slot:ident,$old:ident,$body:expr) => {{
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != BUILD {
                        return fall_back(c);
                    }
                    ($body)(c)
                }
                hook(ssx3_game_base::ports::named(stringify!(s14::$slot)), $name);
            }};
        }
        // The setters run their ports (each held to the original by its own boundary test), so
        // a replay, which has no generated code, takes the same path.
        intercept!(number, OVERRIDE_003EBE40, f_003ebe40__generated, |c| {
            fakes::fold(c, installed(0x003e_be40))
        });
        intercept!(string, OVERRIDE_003EC180, f_003ec180__generated, |c| {
            fakes::fold(c, installed(0x003e_c180))
        });
        intercept!(structure, OVERRIDE_003EC3C0, f_003ec3c0__generated, |c| {
            fakes::fold(c, installed(0x003e_c3c0))
        });
        intercept!(flags, OVERRIDE_003EBF28, f_003ebf28__generated, |c| {
            fakes::fold(c, installed(0x003e_bf28))
        });
        intercept!(binary, OVERRIDE_003ED678, f_003ed678__generated, |c| {
            fakes::fold(c, installed(0x003e_d678))
        });
        intercept!(
            prefix,
            OVERRIDE_003EB198,
            f_003eb198__generated,
            a_tag_field_copy_tag
        );
        intercept!(
            store,
            OVERRIDE_003EB1E0,
            f_003eb1e0__generated,
            a_tag_field_set_raw
        );
        intercept!(
            delete,
            OVERRIDE_003EB918,
            f_003eb918__generated,
            a_tag_field_delete
        );
        intercept!(
            find,
            OVERRIDE_003EB6D8,
            f_003eb6d8__generated,
            a_tag_field_find
        );
        c.bus.write32(GATE, BUILD);
    }

    /// The port of the tag setter at `addr`, from the units' tables of replacements.
    fn installed(addr: u32) -> GuestFn {
        [
            crate::tags::TYPED,
            crate::tags_2::TYPED,
            crate::tags_4::TYPED,
        ]
        .into_iter()
        .flatten()
        .find(|row| row.0 == addr)
        .expect("a tag setter with a port")
        .1
    }

    /// `sp`, or an address on the stack, as the journal records it: anywhere in the stack window
    /// below the fixture's `sp`, or at it, is one token (the originals open frames there; the
    /// typed bodies lend only what a callee reads, #408).
    pub(crate) fn sp_token(sp: u64) -> u64 {
        let stack = crate::difftest::SP;
        if sp == sx(sp as u32) && (stack - 0x4000..=stack).contains(&(sp as u32)) {
            sx(stack)
        } else {
            sp
        }
    }

    fn journal_call(c: &mut Cpu, find: bool) {
        let p = arg(c, if find { 1 } else { 2 });
        c.sd(RESULT + 24, c.g[V0][0]);
        c.sd(RESULT + 32, sp_token(c.g[SP][0]));
        c.sd(RESULT + 40, arg64(c, 0));
        c.sd(RESULT + 48, arg64(c, 1));
        if !find {
            c.sd(RESULT + 56, arg64(c, 2));
        }
        if p != 0 {
            let mut text = Vec::new();
            append_text(c, &mut text, p);
            assert!(text.len() < 0x380);
            write_text(c, SENT, &text);
            c.sw(RESULT + 64, text.len() as u64);
        }
        let mode = c.bus.read32(MODE);
        if mode & 2 != 0 {
            c.g[V0][0] = 0xfedc_ba98_8877_6655;
        }
        c.pc = if mode & 1 == 0 {
            c.g[RA][0] as u32
        } else {
            0xdead_0100
        };
    }

    fn raw_call(c: &mut Cpu) {
        if c.bus.read32(GATE) != INSPECT {
            return fall_back(c);
        }
        journal_call(c, false);
    }
    fn find_call(c: &mut Cpu) {
        if c.bus.read32(GATE) != INSPECT {
            return fall_back(c);
        }
        journal_call(c, true);
    }
    fn setup(c: &mut Cpu, entry: u32, seed: u32) {
        let mut rng = fakes::machine(c, seed, entry.into(), 0);
        elf_image(c);
        hook(0x003e_b1e0, raw_call);
        hook(0x003e_b6d8, find_call);
        c.bus.write32(GATE, INSPECT);
        c.bus.write32(MODE, seed % 4);
        c.pc = entry;
        c.g[V0][0] = 0x8765_4321_1248_3690;
        c.g[A0][0] = 0x1234_0000_0000_0000 | sx(RECORD);
        c.g[A1][0] = 0x2143_0000_0000_0100;
        c.g[A2][0] = if seed / 4 % 2 == 0 { sx(NAME) } else { 0 };
        write_text(c, RECORD, b"NAME=existing\n");
        write_text(c, NAME, b"TAG");
        write_text(c, VALUE, b"PART");
        for i in 0..0x180 {
            c.sb(crate::difftest::SP - 0x180 + i, 0xaa);
        }
        for i in (1..=16).chain([18, 22]) {
            c.vu0().write_ctrl(i, rng.next_u32());
        }
    }

    fn capture(c: &mut Cpu, f: GuestFn) {
        f(c);
        c.sd(RESULT, c.g[V0][0]);
        c.sd(RESULT + 8, sp_token(c.g[SP][0]));
        c.sw(RESULT + 16, c.pc.into());
        c.sw(RESULT + 20, c.f[0].into());
        crate::tags::journal_vectors(c, RESULT + 0x100);
    }
    // The ordinary boundary skips volatile registers. Capture the argument floats,
    // VF, ACC, VI, status, MAC, clipping flags and Q outside the frame.
    pub(crate) fn journal_vectors(c: &mut Cpu, base: u32) {
        use crate::difftest::put_vec;
        for i in 0..32 {
            let value = c.vu0().vf(i);
            put_vec(c, base + i as u32 * 16, value);
        }
        let acc = c.vu0().acc();
        put_vec(c, base + 0x200, acc);
        for reg in (1..=18).chain([22]) {
            let value = c.vu0().read_ctrl(reg);
            c.bus.write32(base + 0x210 + 4 * reg, value);
        }
        for i in 0..4 {
            c.bus.write32(base + 0x270 + 4 * i, c.f[12 + i as usize]);
        }
    }

    fn private_calls(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] {
            0x003e_b198 | 0x0041_66f4 | 0x0041_62d0 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn tag_field_find2_boundary() {
        fakes::boundary_mapped(
            |c| capture(c, a_tag_field_find2),
            32,
            &|c, seed| {
                setup(c, 0x003e_b840, seed);
                c.g[A1][0] = if seed / 8 % 2 == 0 {
                    0
                } else {
                    0x1111_0000_0000_0000 | sx(VALUE)
                };
                if seed >= 16 {
                    write_text(c, VALUE, b"");
                }
            },
            private_calls,
            &[],
        );
    }

    macro_rules! writer {
        ($test:ident,$entry:expr,$old:ident,$new:ident,$cases:expr) => {
            #[test]
            fn $test() {
                let cases: &[u64] = &$cases;
                fakes::boundary_mapped(
                    |c| capture(c, $new),
                    8 * cases.len() as u32,
                    &|c, seed| {
                        setup(c, $entry, seed);
                        c.g[A3][0] = cases[(seed / 8) as usize];
                        if $entry == 0x003e_bf28 && seed / 8 == 2 {
                            c.sb(FLAG_LETTERS, 0);
                        }
                    },
                    private_calls,
                    &[],
                );
            }
        };
    }
    writer!(
        tag_field_set_number_boundary,
        0x003e_be40,
        f_003ebe40__generated,
        a_tag_field_set_number,
        [
            0,
            1,
            9,
            10,
            100,
            123456789,
            0x7fff_ffff,
            0x8000_0000,
            0x1_0000_0001,
            u64::MAX,
            sx(0x8000_0000),
            sx(0x8000_0001),
            sx(0xffff_ffff - 999)
        ]
    );
    writer!(
        tag_field_set_flags_boundary,
        0x003e_bf28,
        f_003ebf28__generated,
        a_tag_field_set_flags,
        [
            0,
            1,
            1,
            2,
            5,
            0x8000_0000,
            0x1_0000_0000,
            0xffff_ffff,
            0x4000_4000
        ]
    );
    writer!(
        tag_field_set_address_boundary,
        0x003e_bfc8,
        f_003ebfc8__generated,
        a_tag_field_set_address,
        [0, 0x090a_6364, 0x647f_80ff, u64::MAX, 0x1234_5678_c0a8_0001]
    );

    #[test]
    fn tag_field_set_number_events() {
        use crate::difftest::events::{driven, take_resumes};
        driven!(native, a_tag_field_set_number);
        use crate::difftest::vectors::{Digest, check_outcome, value_or_stack};
        // The typed run alone, its outcome folded into a digest.
        let stack = crate::difftest::SP - 0x4000..crate::difftest::SP + 1;
        for (i, head) in [DIVIDE_DIGITS, COPY_DIGITS].into_iter().enumerate() {
            let _ = take_resumes();
            let mut c = fresh();
            setup(&mut c, 0x003e_be40, 0);
            c.g[RA][0] = sx(crate::difftest::RA);
            c.g[A3][0] = 12345;
            c.next_event = 0;
            c.bus.write32(MODE + 4, head);
            c.hooks.event = |c| {
                if c.pc != c.bus.read32(MODE + 4) {
                    return false;
                }
                c.next_event = u64::MAX;
                c.pc |= 1;
                true
            };
            native(&mut c);
            assert_eq!(take_resumes().get(&head), Some(&1));
            assert_eq!(c.g[SP][0], sx(crate::difftest::SP));
            assert_eq!(
                &c.bus.ram[SENT as usize..SENT as usize + 10],
                b"TAG=12345\0"
            );
            // The journal's argument words, with stack addresses as one token.
            for at in [RESULT + 40, RESULT + 48, RESULT + 56] {
                let word = value_or_stack(c.ld(at), &stack);
                c.sd(at, word);
            }
            let mut d = Digest::default();
            d.u64(value_or_stack(c.g[V0][0], &stack));
            d.u64(c.pc.into());
            let sp = crate::difftest::SP;
            d.ram(&c, &[sp - 0x1000..sp]);
            check_outcome(i as u32, &d);
        }
    }

    #[test]
    fn strnzcpy_value_matches_pointer() {
        let mut c = fresh();
        write_text(&mut c, NAME, b"abc");
        for len in [u32::MAX, 0, 1, 2, 3, 4, 8] {
            for i in 0..10 {
                c.sb(VALUE - 1 + i, 0xab);
            }
            let bytes = strnzcpy_value(&mut c, len, NAME);
            let n = tag_field_strnzcpy(&mut c, VALUE, len, NAME);
            assert_eq!(n as usize, bytes.len().saturating_sub(1));
            let mut expected = [0xab; 10];
            expected[1..1 + bytes.len()].copy_from_slice(&bytes);
            assert_eq!(
                &c.bus.ram[VALUE as usize - 1..VALUE as usize + 9],
                &expected
            );
        }
    }

    #[test]
    fn tag_record_matches_pointer() {
        for limit in [0x100u32, 0x200] {
            let mut c = fresh();
            elf_image(&mut c);
            c.g[GP][0] = sx(GAME_GP);
            writer_fixture(&mut c);
            super::data::lobby_data(&mut c);
            let mut record = TagRecord::new(limit);
            let second = NAME + 0x20;
            write_text(&mut c, NAME, b"NAME");
            write_text(&mut c, second, b"DATA");
            write_text(&mut c, VALUE, b"Double space:  50%");
            for i in 0..limit + 2 {
                c.sb(RECORD + i, 0xdd);
            }
            c.sb(RECORD, 0);
            macro_rules! compare {
                ($method:ident, $pc:expr, $key:expr, $($value:expr),+) => {{
                    let key: u64 = $key;
                    let result = record.$method(&mut c, key, $($value),+).unwrap();
                    c.pc = $pc;
                    c.g[A0][0] = sx(RECORD);
                    c.g[A1][0] = sx(limit);
                    c.g[A2][0] = key;
                    for (reg, value) in [A3, T0, T1].into_iter().zip([$($value),+]) {
                        c.g[reg][0] = value;
                    }
                    let adapter = TYPED.iter().chain(crate::tags_2::TYPED)
                        .find(|row| row.0 == $pc).unwrap().1;
                    adapter(&mut c);
                    assert_eq!(result, c.g[V0][0], stringify!($method));
                    let mut actual = Vec::new();
                    append_text(&mut c, &mut actual, RECORD);
                    record.lend(&mut c, SENT);
                    let start = SENT as usize;
                    assert_eq!(
                        &c.bus.ram[start..start + actual.len()],
                        actual.as_slice(),
                        stringify!($method)
                    );
                    assert_eq!(c.lbu(SENT + actual.len() as u32), 0);
                    assert_eq!(c.lbu(RECORD + limit), 0xdd);
                }};
            }
            compare!(set_string, 0x003e_c180, sx(NAME), sx(VALUE));
            compare!(set_number, 0x003e_be40, sx(second), sx(0x8000_0000));
            compare!(set_flags, 0x003e_bf28, sx(NAME), 0x4000_4000);
            compare!(set_address, 0x003e_bfc8, sx(NAME), 0xc0a8_0001);
            compare!(set_token, 0x003e_c0f8, sx(second), 0x4142_4344);
            compare!(set_binary, 0x003e_c300, sx(second), sx(VALUE), 5);
            compare!(
                set_structure,
                0x003e_c3c0,
                sx(second),
                sx(VALUE),
                8,
                0x004a_2f30
            );
            compare!(set_encoded, 0x003e_c6d0, sx(NAME), 0, sx(VALUE));
            compare!(set_date, 0x003e_c7e0, sx(second), 1234567);
            compare!(set_string, 0x003e_c180, sx(NAME), 0);
            compare!(set_number, 0x003e_be40, 0, 42);
            compare!(set_string, 0x003e_c180, 0, 0);
            for len in [limit - 7, limit - 6, limit + 1] {
                write_text(&mut c, VALUE, &vec![b'x'; len as usize]);
                compare!(set_string, 0x003e_c180, 0, sx(VALUE));
                compare!(set_string, 0x003e_c180, sx(second), sx(VALUE));
            }
        }
    }

    fn edit_machine() -> Box<Cpu> {
        let mut c = fresh();
        c.g[GP][0] = sx(GAME_GP);
        elf_image(&mut c);
        writer_fixture(&mut c);
        c.next_event = u64::MAX;
        c
    }

    // Keep the full entry answer and the bytes through the first NUL. Bytes after it
    // are private to the guest buffer and have no counterpart in the owned record.
    fn guest_edit<'a>(
        c: &'a mut Cpu,
        initial: &[u8],
        field: &[u8],
        limit: usize,
        divider: u8,
        delete: bool,
    ) -> (u64, &'a [u8]) {
        c.sb(GAME_GP + FIELD_DIVIDER_GP, divider.into());
        write_text(c, RECORD, initial);
        write_text(c, VALUE, field);
        c.g[A0][0] = sx(RECORD);
        c.g[A1][0] = limit as u64;
        c.g[A2][0] = sx(VALUE);
        c.g[A3][0] = 0;
        let (pc, table) = if delete {
            (0x003e_c180, crate::tags_2::TYPED)
        } else {
            (TAG_FIELD_SET_RAW, TYPED)
        };
        c.pc = pc;
        (table.iter().find(|entry| entry.0 == pc).unwrap().1)(c);
        let start = RECORD as usize;
        let actual = &c.bus.ram[start..start + limit];
        let n = actual
            .iter()
            .position(|&b| b == 0)
            .expect("missing terminator");
        (c.g[V0][0], &actual[..n])
    }

    fn compare_edit(
        c: &mut Cpu,
        initial: &[u8],
        field: &[u8],
        limit: usize,
        divider: u8,
        delete: bool,
    ) {
        c.sb(GAME_GP + FIELD_DIVIDER_GP, divider.into());
        write_text(c, VALUE, field);
        let mut record = TagRecord::Owned {
            bytes: initial.to_vec(),
            limit,
        };
        let result = if delete {
            record.set_string(c, sx(VALUE), 0).unwrap()
        } else {
            record
                .finish(c, field.to_vec(), 0, 0, |_| unreachable!())
                .unwrap()
        };
        let TagRecord::Owned { bytes, .. } = record else {
            unreachable!()
        };
        assert_eq!(
            (result, bytes.as_slice()),
            guest_edit(c, initial, field, limit, divider, delete),
            "initial={initial:?} field={field:?} limit={limit} divider={divider} delete={delete}"
        );
    }

    const DIVIDERS: [u8; 4] = [b'\n', b'\r', 1, 0x80];

    fn words<const N: usize>(mut visit: impl FnMut(&[u8])) -> usize {
        const LETTERS: &[u8] = b"AaB=: \n\x01~!\"\x80\xff";
        let mut word = [0; N];
        let mut total = 0;
        for len in 0..=N {
            for mut index in 0..LETTERS.len().pow(len as u32) {
                for b in &mut word[..len] {
                    *b = LETTERS[index % LETTERS.len()];
                    index /= LETTERS.len();
                }
                visit(&word[..len]);
                total += 1;
            }
        }
        total
    }

    // For insertion retain exact control bytes for memcmp, leading spaces, folded A/B
    // prefixes, delimiters and the last byte's divider comparison. After the prefix,
    // payload only affects length and exact equality. Keep the field's tilde bypass
    // and signed stop byte, and test byte-identical windows separately. For deletion
    // retain separators, blanks, controls and the equality pattern of folded bytes.
    // Only the token immediately before a separator can match. All other names of
    // the same length miss. Try hits, case variants and misses at each length.
    fn raw_shape(word: &[u8], field: bool) -> [u8; 6] {
        let mut shape = [0; 6];
        let mut leading = true;
        let mut prefix = true;
        for (i, &b) in word.iter().enumerate() {
            if field && (b as i8) < 32 {
                shape[i] = b;
                break;
            }
            if b < 32 {
                shape[i] = b;
                leading = true;
                prefix = true;
            } else if leading && b == b' ' {
                shape[i] = b' ';
            } else {
                leading = false;
                shape[i] = match b {
                    b'~' if field && i == 0 => b'~',
                    0x80 | 0xff if i + 1 == word.len() => b,
                    b'A' | b'a' | b'B' if prefix => b.to_ascii_uppercase(),
                    b'=' | b':' if prefix => b'=',
                    _ => b'!',
                };
                prefix &= b.is_ascii_alphabetic();
            }
        }
        shape
    }

    fn delete_shape(word: &[u8]) -> Option<[u8; 6]> {
        let mut shape = [0; 6];
        for (i, &b) in word.iter().enumerate() {
            shape[i] = match b {
                b'=' | b':' => {
                    let after = word.get(i + 1).copied().unwrap_or(0);
                    let blank = i == 0 || word[i - 1] <= b' ';
                    if after == b' ' || (blank && after < 32) {
                        return None;
                    }
                    b
                }
                1 | b'\n' => b'\n',
                b' ' => b' ',
                _ => {
                    1 + word[..i]
                        .iter()
                        .position(|x| x.eq_ignore_ascii_case(&b))
                        .unwrap_or(i) as u8
                }
            };
        }
        Some(shape)
    }

    #[test]
    fn record_edits_on_short_inputs() {
        use std::collections::HashSet;
        let mut c = edit_machine();
        super::data::lobby_data(&mut c);
        let mut fields = Vec::new();
        let mut seen = HashSet::new();
        let field_count = words::<4>(|field| {
            if seen.insert(raw_shape(field, true)) {
                fields.push(field.to_vec());
            }
        });
        let mut inserts = HashSet::new();
        let mut deletes = HashSet::new();
        let mut counts = [0u64; 2];
        let mut excluded = 0;
        let record_count = words::<6>(|initial| {
            let mut cross = |field: &[u8], delete: bool| {
                for limit in initial.len() + 1..=9 {
                    for divider in DIVIDERS {
                        compare_edit(&mut c, initial, field, limit, divider, delete);
                        counts[delete as usize] += 1;
                    }
                }
            };
            if inserts.insert(raw_shape(initial, false)) {
                for field in &fields {
                    cross(field, false);
                }
                // memcmp includes the byte that stopped the signed term scan.
                for n in 1..=4 {
                    for field in initial.windows(n) {
                        if (field[n - 1] as i8) < 32 {
                            cross(field, false);
                        }
                    }
                }
            }
            let Some(shape) = delete_shape(initial) else {
                excluded += 1;
                return;
            };
            if deletes.insert(shape) {
                cross(b"", true);
                // At most two disjoint one-byte names fit in six bytes, so one
                // of these three distinct keys must miss at each length.
                for key in [b"AAAA", b"BBBB", b"!!!!"] {
                    for n in 1..=4 {
                        cross(&key[..n], true);
                    }
                }
                for (i, &b) in initial.iter().enumerate() {
                    if matches!(b, b'=' | b':') {
                        let start = initial[..i]
                            .iter()
                            .rposition(|&x| x <= b' ')
                            .map_or(0, |j| j + 1);
                        let key = &initial[start..i];
                        if (1..=4).contains(&key.len()) {
                            cross(key, true);
                            if key.contains(&b'A') {
                                let other: Vec<_> = key
                                    .iter()
                                    .map(|&b| if b == b'A' { b'a' } else { b })
                                    .collect();
                                cross(&other, true);
                            }
                        }
                    }
                }
            }
        });
        assert_eq!((record_count, field_count), (5_229_043, 30_941));
        eprintln!(
            "records={record_count} fields={field_count} raw_classes={} field_classes={} delete_classes={} delete_excluded={excluded} store_checks={} delete_checks={}",
            inserts.len(),
            fields.len(),
            deletes.len(),
            counts[0],
            counts[1]
        );
    }

    #[test]
    fn record_edit_boundaries() {
        let mut c = edit_machine();
        super::data::lobby_data(&mut c);
        for divider in DIVIDERS {
            for (initial, field, limit) in [
                (&b"A=\x80"[..], &b"B"[..], 9),
                (b"A=A", b"A=B", 8),
                (b"A=1\x01", b"A=1", 8),
                (b"A=1\n", b"A=1\n", 8),
                (b"A=1\nB=2\n", b"b=2\n", 9),
                (b"A=1\nB=2\n", b"B=2\n", 9),
                (b"A=1\nB=2\n", b"A=3", 9),
                (b"A=1\nB=2\n", b"A=33", 9),
                (b" X=1\n", b"X=2", 8),
                (b"!X=1\n", b"X=2", 8),
                (b"=head\n", b"~X=2", 16),
                (b"", b"A\xff", 4),
                (b"A=1", b"B", 4),
            ] {
                compare_edit(&mut c, initial, field, limit, divider, false);
            }
            // The name ends at NUL, even if another control byte follows it.
            c.sb(VALUE + 2, 1);
            for &(initial, key) in &[
                (&b"A=1\nB=2\n"[..], &b"a"[..]),
                (b"A=1\nB=2\n", b"b"),
                (b"A:one two\n\r\tB=3", b"A"),
                (b"AA=1\nA=2", b"A"),
                (b"A=B\n", b"B"),
                (b"A=\nB=2", b"A"),
                (b"A:x\nB=2", b"B"),
                (b"A=\nB=2", b"B"),
                (b"A=x y\nB=3", b"A"),
            ] {
                compare_edit(&mut c, initial, key, initial.len() + 1, divider, true);
            }
        }
        c.sb(TAG_CLASS_TABLE + 1, 1);
        compare_edit(&mut c, b"A", b"A=", 9, b'\n', false);
        compare_edit(&mut c, b"A=", b"A", 9, b'\n', false);
        // The ELF has no class 2. Make an unsigned field lookup change the class sum.
        c.sb(TAG_CLASS_TABLE + u32::from(b'A'), 2);
        compare_edit(&mut c, b"A=x\n", b"A=y", 9, b'\n', false);
        compare_edit(&mut c, b"A=\n", b"\x80", 9, b'\n', false);
    }

    #[test]
    fn record_domain_exclusions() {
        let mut c = edit_machine();
        assert!(!DIVIDERS.contains(&0));
        assert_eq!(guest_edit(&mut c, b"A", b"B=", 9, 0, false).1, b"A");
        for (initial, expected) in [(&b"A= B"[..], &b"A= "[..]), (b" =\nA=B", b" =\nA=B")] {
            assert!(delete_shape(initial).is_none());
            assert_eq!(
                guest_edit(&mut c, initial, b"A", 9, b'\n', true),
                (0, expected)
            );
        }
    }

    #[test]
    fn delete_matches_pointer() {
        let mut c = fresh();
        c.g[GP][0] = sx(GAME_GP);
        elf_image(&mut c);
        writer_fixture(&mut c);
        write_text(&mut c, 0, b"DATA");
        for initial in [
            &b"A=x\nDATA=abc\nOTHER=y\n"[..],
            b"A=x\nDATA=abc",
            b"DATA=value\n",
            b"DATA:one two\n\r\tA=3\n",
            b"DATA=\n",
            b" X=prefix DATA=abc\n",
            b"X=abc\nDATA=def\n!last=1",
            b"XDATA=prefix\n",
            b"DATA=value\n OTHER=x\n",
            b"B=DATA\n",
        ] {
            for name in [&b"data"[..], b"A", b"", b"OTHER", b"NEVER", b"NULL"] {
                let key = if name == b"NULL" { 0 } else { sx(NAME) };
                write_text(&mut c, NAME, name);
                write_text(&mut c, RECORD, initial);
                let mut r = TagRecord::Owned {
                    bytes: initial.to_vec(),
                    limit: 256,
                };
                assert_eq!(r.set_string(&mut c, key, 0).unwrap(), 0);
                r.lend(&mut c, SENT);
                c.pc = 0x003e_c180;
                c.g[A0][0] = sx(RECORD);
                c.g[A1][0] = 256;
                c.g[A2][0] = key;
                c.g[A3][0] = 0;
                (crate::tags_2::TYPED
                    .iter()
                    .find(|row| row.0 == 0x003e_c180)
                    .unwrap()
                    .1)(&mut c);
                let (mut expected, mut actual) = (Vec::new(), Vec::new());
                append_text(&mut c, &mut expected, RECORD);
                append_text(&mut c, &mut actual, SENT);
                assert_eq!(expected, actual, "{initial:?} {name:?}");
            }
        }
    }

    #[test]
    fn long_find_name_uses_an_aligned_lend() {
        let mut c = fresh();
        setup(&mut c, 0x003e_b840, 0);
        write_text(&mut c, VALUE, &[b'a'; 509]);
        c.g[A1][0] = sx(VALUE);
        a_tag_field_find2(&mut c);
        let sp = crate::difftest::SP;
        assert_eq!(c.g[SP][0], sx(sp));
        assert_eq!(c.ld(RESULT + 32), sx(sp));
        assert_eq!(c.ld(RESULT + 48), sx(sp - 528));
        assert_eq!(c.lbu(sp - 1), 0xaa);
        assert_eq!(c.lbu(SENT + 512), 0);
        assert_eq!(c.lbu(SENT + 511), u64::from(b'G'));
    }

    #[test]
    fn writer_back_edges_match() {
        const LOG: u32 = DATA + 0x36000;
        fn event(c: &mut Cpu) -> bool {
            if matches!(
                c.pc,
                DIVIDE_DIGITS | COPY_DIGITS | 0x003e_bf70 | 0x003e_c030
            ) {
                let n = c.bus.read32(LOG);
                assert!(n < 128);
                c.bus.write32(LOG + 4 + 4 * n, c.pc);
                c.bus.write32(LOG, n + 1);
            }
            false
        }
        let pairs: &[(u32, GuestFn, GuestFn, u64)] = &[
            (
                0x003e_be40,
                ssx3_game_base::difftest::fakes::deleted_body,
                a_tag_field_set_number,
                10000,
            ),
            (
                0x003e_be40,
                ssx3_game_base::difftest::fakes::deleted_body,
                a_tag_field_set_number,
                0,
            ),
            (
                0x003e_bf28,
                ssx3_game_base::difftest::fakes::deleted_body,
                a_tag_field_set_flags,
                u64::MAX,
            ),
            (
                0x003e_bfc8,
                ssx3_game_base::difftest::fakes::deleted_body,
                a_tag_field_set_address,
                0x2112_2334,
            ),
        ];
        for &(pc, _, new, value) in pairs {
            fakes::boundary_mapped(
                new,
                1,
                &|c, seed| {
                    setup(c, pc, seed);
                    c.g[A3][0] = value;
                    c.next_event = 0;
                    c.hooks.event = event;
                },
                private_calls,
                &[],
            );
        }
    }

    #[test]
    fn guest_method_sets_call_arguments_and_depth() {
        fn deleting(c: &mut Cpu) {
            if c.bus.read32(GATE) != INSPECT {
                return fall_back(c);
            }
            journal_call(c, true);
        }
        let mut c = fresh();
        setup(&mut c, 0x003e_c180, 2);
        hook(0x003e_b918, deleting);
        let stack = c.g[SP][0];
        let mut r = TagRecord::guest(sx(RECORD + 1), 99);
        assert_eq!(r.set_string(&mut c, sx(NAME), 0).unwrap(), 0);
        assert_eq!(c.ld(RESULT + 32), stack);
        assert_eq!(c.ld(RESULT + 40), sx(RECORD + 1));
        assert_eq!(c.ld(RESULT + 48), sx(NAME));
        assert_eq!(c.g[A2][0], 0);
        assert_eq!(c.g[SP][0], stack);
        c.g[A0][0] = 0;
        r.set_number(&mut c, sx(NAME), 7).unwrap();
        assert_eq!(c.ld(RESULT + 40), sx(RECORD + 1));
        assert_eq!(c.ld(RESULT + 48), 99);
        assert_eq!(c.ld(RESULT + 56), stack - 0x160);
        assert_eq!(c.g[SP][0], stack);
    }

    #[test]
    fn bounded_copy_polls_at_each_nonzero_byte() {
        let mut c = fresh();
        write_text(&mut c, NAME, b"hello");
        c.next_event = 0;
        c.hooks.event = |c| {
            assert_eq!(c.pc, 0x003e_bb70);
            let n = c.bus.read32(RESULT);
            c.bus.write32(RESULT, n + 1);
            false
        };
        assert_eq!(strnzcpy_value(&mut c, 4, NAME), b"hel\0");
        assert_eq!(c.bus.read32(RESULT), 3);
    }

    /// The pointer search against the owned one, with the loop heads it passes, on every short text.
    #[test]
    fn searches_on_short_texts() {
        use std::cell::RefCell;
        thread_local! {
            static HEADS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        }
        let mut c = edit_machine();
        c.next_event = 0;
        c.hooks.event = |c| {
            HEADS.with(|heads| {
                heads.borrow_mut().push(c.pc);
                assert!(heads.borrow().len() < 100, "a search without an end");
            });
            false
        };
        use crate::difftest::vectors::{Digest, check_outcome};
        // The pointer search is checked against the owned one, and what it finds (and the heads
        // it passes) is folded into one digest per name.
        let mut found = 0;
        for (i, name) in [&b"A"[..], b"BA", b"a~B", b"\x80"].into_iter().enumerate() {
            let mut d = Digest::default();
            // The original looks at the byte before each buffer. A zero there ends both.
            c.sb(NAME - 1, 0);
            write_text(&mut c, NAME, name);
            words::<4>(|text| {
                c.sb(RECORD - 1, 0);
                write_text(&mut c, RECORD, text);
                let pointer = tag_field_find(&mut c, RECORD, NAME);
                let pointer = (pointer, HEADS.take());
                let owned = find_in_text(&mut c, text, name);
                let owned = owned.map_or(0, |at| RECORD + at as u32);
                assert_eq!(
                    (owned, HEADS.take()),
                    pointer,
                    "{name:x?} in {text:x?}, owned"
                );
                d.u64(pointer.0.into());
                d.u64(pointer.1.len() as u64);
                for &head in &pointer.1 {
                    d.u64(head.into());
                }
                found += u32::from(owned != 0);
            });
            check_outcome(i as u32, &d);
        }
        assert!(found > 1000, "{found}");
    }
}

/// What the lobby and buddy code reads from the executable, which the synthetic image does not
/// hold: the tag library's tables, the field divider and the lobby's field names and formats.
/// Without them a field name runs on into the hash words, no field is found, and a text that is
/// copied or formatted onto the stack has no end. Fixtures that need them call `lobby_data`
/// after `elf_image`.
#[cfg(test)]
pub(crate) mod data {
    use crate::difftest::{put_c_str, put_words};
    use ssx3_ee_rt::Cpu;

    /// The hex digits of the tag library's encoder, one table for each half of a byte.
    const HEX_HIGH: u32 = 0x0049_5fc0;
    const HEX_LOW: u32 = 0x0049_60c0;
    /// The decoder's tables: the value of a hex digit, shifted up for the high half.
    const HEX_DECODE_HIGH: u32 = 0x0049_61c0;
    const HEX_DECODE_LOW: u32 = 0x0049_62c0;
    /// The flag letters and the bit of each letter.
    const FLAG_LETTERS: u32 = 0x0049_65c0;
    const FLAG_BITS: u32 = 0x0049_65e0;
    /// The days of each month, in a leap year and then in a plain year.
    const MONTH_DAYS: u32 = 0x0049_69e0;
    /// `TagFieldSetDate`'s format.
    const DATE_FORMAT: u32 = 0x0049_6a40;
    /// The default key of a structure (`"GS"`) and the empty name.
    const DEFAULT_KEY: u32 = 0x004a_4a88;
    const EMPTY_NAME: u32 = 0x004a_4a90;
    const BLOCK_END: u32 = 0x004a_4a80;

    /// The lobby's and the buddy list's field names, values and formats, at their places in the
    /// executable's small data.
    const TEXTS: &[(u32, &str)] = &[
        (0x004a_2ed0, " "),
        (0x004a_2f18, "en"),
        (0x004a_2f20, "US"),
        (0x004a_2f30, "l*"),
        (0x004a_2f38, "N"),
        (0x004a_2f40, ""),
        (0x004a_2f48, "T"),
        (0x004a_2f50, "ignore"),
        (0x004a_2f58, "NAME"),
        (0x004a_2f60, "SELF"),
        (0x004a_2f68, "HOST"),
        (0x004a_2f70, "OPPO"),
        (0x004a_2f78, "AUTH"),
        (0x004a_2f80, "WHEN"),
        (0x004a_2f88, "P1"),
        (0x004a_2f90, "P2"),
        (0x004a_2f98, "FROM"),
        (0x004a_2fa0, "ADDR"),
        (0x004a_2fa8, "SEED"),
        (0x004a_2fc8, "PROD"),
        (0x004a_2fd0, "PS2"),
        (0x004a_2fd8, "VERS"),
        (0x004a_2fe0, "LANG"),
        (0x004a_2fe8, "SLUS"),
        (0x004a_3010, "TEXT"),
        (0x004a_3030, "%c%c"),
        (0x004a_3038, "%c"),
        (0x004a_3040, "PASS"),
        (0x004a_3048, "SPAM"),
        (0x004a_3050, "MAIL"),
        (0x004a_3058, "PMAIL"),
        (0x004a_3060, "GEND"),
        (0x004a_3068, "BORN"),
        (0x004a_3070, "DEFPER"),
        (0x004a_3078, "ALTS"),
        (0x004a_3080, "MINAGE"),
        (0x004a_3090, "OPTS"),
        (0x004a_3098, "AGE"),
        (0x004a_30a0, "CHNG"),
        (0x004a_30c0, "TOS"),
        (0x004a_30c8, "MID"),
        (0x004a_30d0, "PID"),
        (0x004a_30d8, "HWFLAG"),
        (0x004a_30e0, "HWMASK"),
        (0x004a_30f0, "CPAT"),
        (0x004a_30f8, "DATE"),
        (0x004a_3100, "INTRO"),
        (0x004a_3108, "PERS"),
        (0x004a_3110, "CDEV"),
        (0x004a_3128, "STAT"),
        (0x004a_3130, "R"),
        (0x004a_3168, "PING"),
        (0x004a_3188, "INDEX"),
        (0x004a_3190, "CHAN"),
        (0x004a_3198, "START"),
        (0x004a_31a0, "RANGE"),
        (0x004a_31a8, "SEQN"),
        (0x004a_31c0, "RANK"),
        (0x004a_31c8, "ROOM"),
        (0x004a_31d8, "M"),
        (0x004a_31e0, "A"),
        (0x004a_31e8, "F"),
        (0x004a_31f0, "P"),
        (0x004a_31f8, "S"),
        (0x004a_3200, "KIND"),
        (0x004a_3208, "QMFP"),
        (0x004a_3218, "*"),
        (0x004a_3220, "MODE"),
        (0x004a_3228, "chal"),
        (0x004a_3230, "idle"),
        (0x004a_3238, "play"),
        (0x004a_3240, "1"),
        (0x004a_3250, "0"),
        (0x004a_3258, "PRIV"),
        (0x004a_3260, "ATTR"),
        (0x004a_3270, "decline"),
        (0x004a_3278, "REPT"),
        (0x004a_3280, "COMMERR"),
        (0x004a_3288, "SCOMERR"),
        (0x004a_3290, "FINISH0"),
        (0x004a_3298, "FINISH1"),
        (0x004a_32a0, "DNF0"),
        (0x004a_32a8, "DNF1"),
        (0x004a_32b0, "DESYNC"),
        (0x004a_32b8, "NAME0"),
        (0x004a_32c0, "QUIT0"),
        (0x004a_32c8, "CHEAT0"),
        (0x004a_32d0, "DISC0"),
        (0x004a_32d8, "SCORE0"),
        (0x004a_32e0, "POINTS0"),
        (0x004a_32e8, "SCORE1"),
        (0x004a_32f0, "NAME1"),
        (0x004a_32f8, "QUIT1"),
        (0x004a_3300, "CHEAT1"),
        (0x004a_3308, "DISC1"),
        (0x004a_3310, "POINTS1"),
        (0x004a_3358, "TYPE"),
        (0x004a_3360, "USER"),
        (0x004a_3368, "SUBJ"),
        (0x004a_3370, "BODY"),
        (0x004a_3378, "TIME"),
        (0x004a_3390, "C"),
        (0x004a_3398, "SECS"),
        (0x004a_33a8, "SSXID"),
        (0x004a_33b0, "LOCID"),
        (0x004a_33b8, "SZ1"),
        (0x004a_33c0, "SZ2"),
        (0x004a_33c8, "SZ3"),
        (0x004a_4870, "%d"),
        (0x004a_4878, "ORIG"),
        (0x004a_4880, "NAME"),
        (0x004a_4888, ""),
        (0x004a_4890, "ADDR"),
        (0x004a_4898, "PING"),
        (0x004a_48d8, "PASS"),
        (0x004a_48e0, "MASK"),
        (0x004a_48e8, "CHAN"),
        (0x004a_4908, "TIME"),
        (0x004a_4910, "DIRECT"),
        (0x004a_4918, "PORT"),
        (0x004a_4920, "SESS"),
        (0x004a_4928, "DOWN"),
        (0x004a_4930, "SKEY"),
        (0x004a_4938, "MORE"),
        (0x004a_4940, "SLOTS"),
        (0x004a_4948, "PERS"),
        (0x004a_4950, "SELF"),
        (0x004a_4958, "HOST"),
        (0x004a_4960, "OPPO"),
        (0x004a_4968, "P1"),
        (0x004a_4970, "P2"),
        (0x004a_4978, "P3"),
        (0x004a_4980, "P4"),
        (0x004a_4988, "AUTH"),
        (0x004a_4990, "FROM"),
        (0x004a_4998, "SEED"),
        (0x004a_49a0, "WHEN"),
        (0x004a_49a8, "F"),
        (0x004a_49b0, "N"),
        (0x004a_49b8, "RI"),
        (0x004a_49c0, "RT"),
        (0x004a_49c8, "R"),
        (0x004a_49d0, "RF"),
        (0x004a_49d8, "I"),
        (0x004a_49e0, "H"),
        (0x004a_49e8, "A"),
        (0x004a_49f0, "T"),
        (0x004a_49f8, "L"),
        (0x004a_4a00, "No"),
        (0x004a_4a08, "Yes"),
        (0x004a_4a10, "P"),
        (0x004a_4a18, "---"),
        (0x004a_4a20, "~%dms"),
        (0x004a_4a28, "Z"),
        (0x004a_4a30, "S"),
        (0x004a_4a38, "X"),
        (0x004a_4a40, "D"),
        (0x004a_4a48, "LIDENT"),
        (0x004a_4a50, "LCOUNT"),
        (0x004a_4a58, "IDENT"),
        (0x004a_4a60, "COUNT"),
        (0x004a_4a68, "FLAGS"),
        (0x004a_4aa0, "PASS"),
        (0x004a_4aa8, "DND"),
        (0x004a_4ab0, "XA"),
        (0x004a_4ab8, "AWAY"),
        (0x004a_4ac0, "CHAT"),
        (0x004a_4ac8, "DISC"),
        (0x004a_4ae0, "USER"),
        (0x004a_4ae8, ""),
        (0x004a_4af0, "DOMN"),
        (0x004a_4af8, "RSRC"),
        (0x004a_4b00, "SHOW"),
        (0x004a_4b08, "PROD"),
        (0x004a_4b10, "STAT"),
        (0x004a_4b18, "P"),
        (0x004a_4b20, "VERS"),
        (0x004a_4b28, "PRES"),
        (0x004a_4b30, "LKEY"),
        (0x004a_4b38, "LRSC"),
        (0x004a_4b40, "LIST"),
        (0x004a_4b48, "B"),
        (0x004a_4b50, "Y"),
        (0x004a_4b58, "ID"),
        (0x004a_4b60, "I"),
        (0x004a_4b68, "GROUP"),
        (0x004a_4b70, "BODY"),
        (0x004a_4b78, "SUBJ"),
        (0x004a_4b88, "SIZE"),
        (0x004a_4b90, "FUSR"),
        // `.rodata`: the challenge line's word and format, and the persona list's field name.
        (0x0048_0610, "challenge"),
        (0x0048_08e0, "%s %d %d %d %d %d %d %d %d %s %d %d %d %d"),
        (0x0048_0880, "PERSONAS"),
        // A buddy message's text for a missing field, and the format of its date.
        (0x0048_0e68, "Not Present"),
        (0x0048_0e78, "%02d/%02d/%02d, %02d:%02d GMT"),
        // The game's version tag (`cCommSystem::GetVersionTag`).
        (0x0048_1370, "NA_R_F004"),
    ];

    pub(crate) fn lobby_data(c: &mut Cpu) {
        crate::tags::tests::write_tag_tables(c);
        let digits = b"0123456789abcdef";
        for byte in 0..256u32 {
            c.bus.write8(HEX_HIGH + byte, digits[byte as usize >> 4]);
            c.bus.write8(HEX_LOW + byte, digits[byte as usize & 15]);
            let value = (byte as u8 as char).to_digit(16).unwrap_or(0) as u8;
            c.bus.write8(HEX_DECODE_HIGH + byte, value << 4);
            c.bus.write8(HEX_DECODE_LOW + byte, value);
        }
        // `@` and the letters for bits 0 to 26, then the digits 0 to 3; a letter in either case.
        put_c_str(c, FLAG_LETTERS, "@ABCDEFGHIJKLMNOPQRSTUVWXYZ0123");
        for byte in 0..256u32 {
            let bit = match byte as u8 {
                b'@' | b'`' => 1,
                letter @ b'A'..=b'Z' => 1 << (1 + u32::from(letter - b'A')),
                letter @ b'a'..=b'z' => 1 << (1 + u32::from(letter - b'a')),
                digit @ b'0'..=b'3' => 1 << (27 + u32::from(digit - b'0')),
                _ => 0,
            };
            c.bus.write32(FLAG_BITS + 4 * byte, bit);
        }
        let days = [
            31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31,
            30, 31,
        ];
        put_words(c, MONTH_DAYS, &days);
        put_c_str(c, DATE_FORMAT, "%d.%d.%d %d:%02d:%02d");
        put_c_str(c, DEFAULT_KEY, "GS");
        put_c_str(c, EMPTY_NAME, "");
        put_c_str(c, BLOCK_END, "~~=\n");
        for &(at, text) in TEXTS {
            put_c_str(c, at, text);
        }
    }
}
