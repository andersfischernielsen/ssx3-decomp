//! `tags_4` (dirtysock, `src/dirtysock/tags.cpp` and `src/ealib/seg_2DCAE8.c`), native
//! (cluster n21, list `list-n21-dirtysock-tags-4`): the tag structure decoder, the crypt
//! decoder, the time tag parser, the calendar split helpers, the decimal parser and the
//! seconds-to-calendar converter.
//!
//! The reference names differ from the old override labels kept in `TYPED`:
//! `TagFieldGetBinary` (0x3ed678) is `TagFieldGetStructure`, `TagFieldGetEncoded` (0x3ed970) is
//! `TagFieldGetCrypt`, `TagFieldGetDate` (0x3edb08) is `TagFieldGetTime`, and the YMDHMS/packed
//! getters map to `TagFieldGetDateTime` / `TagFieldGetPackedDateTime`.
//!
//! Read-only tag tables stay at their game addresses (`HEX_DECODE_HI` 0x4961c0,
//! `HEX_DECODE_LO` 0x4962c0, `MONTH_DAYS` 0x4969e0, the empty name 0x4a4a90 and the default key
//! 0x4a4a88). Calls to other functions stay `call_full`/`call_ptr` calls by address so the call
//! logs match the generated bodies'; the time helpers internally use the typed shared cores
//! `parse_decimal_core` and `seconds_to_calendar` instead of the legacy ABI stack records.
//!
//! `TagFieldGetStructure` uses a `0x440`-byte scratch frame only when the caller's buffer is
//! null (`T7 = sp`), of the old size, filled by typed code. `TagFieldGetTime` keeps its parsed
//! fields in Rust locals and builds its `0x24`-byte `sDsTmK2` in a `0x90`-byte scratch frame
//! (the old frame size) which it lends to the single `ds_timetosecs` call; it never reads stack
//! scratch back written by a legacy callee. `TagFieldGetDateYMDHMS` and
//! `TagFieldGetDatePacked` keep the calendar record in a Rust `Tm` value (no guest stack).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and register saves
//! (apart from the scratch buffers above), event back-edge unwinding (the structured loop
//! checks remain; native code charges no cycles), and stale argument registers for callees
//! that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
const TAG_FIELD_GET_DATE: u32 = 0x003e_db08;
const DS_TIMETOSECS: u32 = 0x003e_b090;
const DS_TIMEINSECS: u32 = 0x003e_f088;

// --- Guest data and offsets. -------------------------------------------------------------------

const EMPTY_NAME: u32 = 0x004a_4a90;
const TAG_FALLBACK_KEY: u32 = 0x004a_4a88;
const HEX_DECODE_HI: u32 = 0x0049_61c0;
const HEX_DECODE_LO: u32 = 0x0049_62c0;
const MONTH_DAYS: u32 = 0x0049_69e0;

const TM_SEC: u32 = 0x00;
const TM_MIN: u32 = 0x04;
const TM_HOUR: u32 = 0x08;
const TM_MDAY: u32 = 0x0c;
const TM_MON: u32 = 0x10;
const TM_YEAR: u32 = 0x14;
const TM_WDAY: u32 = 0x18;
const TM_YDAY: u32 = 0x1c;
const TM_ISDST: u32 = 0x20;

const GET_BINARY_ENTRY: u32 = 0x003e_d678;
const GET_BINARY_END: u32 = 0x003e_d96c;
const GET_ENCODED_ENTRY: u32 = 0x003e_d970;
const GET_ENCODED_END: u32 = 0x003e_db04;
const DS_SECSTOTIME_ENTRY: u32 = 0x003e_aeb8;
const DS_SECSTOTIME_END: u32 = 0x003e_b08c;

const GET_BINARY_HEAD_FMT: u32 = 0x003e_d6e8;
const GET_BINARY_HEAD_SKIP: u32 = 0x003e_d708;
const GET_BINARY_HEAD_DIGIT: u32 = 0x003e_d738;
const GET_BINARY_HEAD_HEX: u32 = 0x003e_d7c0;
const GET_BINARY_HEAD_S: u32 = 0x003e_d880;
const GET_BINARY_HEAD_FILL: u32 = 0x003e_d8f8;
const GET_ENCODED_HEAD_COUNT: u32 = 0x003e_d9d8;
const GET_ENCODED_HEAD_DECODE: u32 = 0x003e_da60;
const PARSE_DECIMAL_HEAD: u32 = 0x003e_ae88;
const GET_DATE_HEAD_HEX: u32 = 0x003e_db60;
const SECSTOTIME_HEAD_YEAR: u32 = 0x003e_af30;
const SECSTOTIME_HEAD_MONTH: u32 = 0x003e_b058;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `f` with all eight 64-bit argument registers and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`, restoring `sp` when `f` finishes.
fn with_scratch<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> T) -> T {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    c.g[SP][0] = stack;
    r
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`, restoring `sp` only on success
/// (an unwound call leaves the old frame lowered).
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

#[inline]
fn is_digit_u(v: u64) -> bool {
    (v as u32).wrapping_sub(0x30) < 10
}

/// `unsigned char` after `%` skip: `unsigned char(*p - '-') <= 1` (separator '-' or '.').
#[inline]
fn skip_dash_or_dot(c: &mut Cpu, p: u32) -> u32 {
    let diff = (c.lbu(p) as u32).wrapping_sub(0x2d) & 0xff;
    if diff <= 1 { p.wrapping_add(1) } else { p }
}

/// The shared decimal parser (`LobbyApi_parseDecimal`, 0x3eae68): returns `(end, value)`.
fn parse_decimal_core(c: &mut Cpu, text: u32) -> (u32, u32) {
    let mut p = text;
    let mut chr = c.lbu(p);
    let mut value: u32 = 0;
    if is_digit_u(chr) {
        loop {
            p = p.wrapping_add(1);
            value = value.wrapping_mul(10).wrapping_add((chr & 0xf) as u32);
            chr = c.lbu(p);
            if !is_digit_u(chr) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PARSE_DECIMAL_HEAD);
            }
        }
    }
    (p, value)
}

/// A `sDsTmK2` record as `LobbyApi_secondsToCalendar` fills it (no weekday write).
#[derive(Default, Clone, Copy)]
pub(crate) struct Tm {
    pub(crate) sec: u32,
    pub(crate) min: u32,
    pub(crate) hour: u32,
    pub(crate) mday: u32,
    pub(crate) mon: u32,
    pub(crate) year: u32,
    yday: u32,
    isdst: u32,
}

/// The shared calendar converter (`LobbyApi_secondsToCalendar`, 0x3eaeb8).
pub(crate) fn seconds_to_calendar(c: &mut Cpu, secs: u32) -> Tm {
    let days_u = secs / 86400;
    let rem = secs % 86400;
    let rest = rem / 60;
    let mut tm = Tm {
        sec: rem % 60,
        min: rest % 60,
        hour: rest / 60,
        ..Tm::default()
    };
    let mut days = days_u as i32;
    let mut y: i32 = 1970;
    let mut ylen: i32;
    loop {
        ylen = if (y & 3) == 0 && (y % 100 != 0 || y % 400 == 0) {
            366
        } else {
            365
        };
        if days < ylen {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, SECSTOTIME_HEAD_YEAR);
        }
        let mut yg = y.wrapping_add(days / 366);
        if yg == y {
            yg = yg.wrapping_add(1);
        }
        days = days.wrapping_sub(yg.wrapping_sub(y).wrapping_mul(365));
        let y1 = y.wrapping_sub(1);
        days = days.wrapping_add(y1 / 4 - y1 / 100 + y1 / 400);
        let yg1 = yg.wrapping_sub(1);
        days = days.wrapping_sub(yg1 / 4 - yg1 / 100 + yg1 / 400);
        y = yg;
    }
    tm.year = y.wrapping_sub(1900) as u32;
    tm.yday = days as u32;
    let mut mon: u32 = 0;
    let mut ip = MONTH_DAYS.wrapping_add(((ylen & 1) as u32).wrapping_mul(0x30));
    loop {
        let len = c.lw(ip) as i32;
        if days < len {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, SECSTOTIME_HEAD_MONTH);
        }
        days = days.wrapping_sub(len);
        ip = ip.wrapping_add(4);
        mon = mon.wrapping_add(1);
    }
    tm.mon = mon;
    tm.mday = days.wrapping_add(1) as u32;
    tm.isdst = 0;
    tm
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_tag_field_get_binary(c: &mut Cpu) {
    if c.pc != GET_BINARY_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, GET_BINARY_ENTRY, GET_BINARY_END);
        return;
    }
    let ra = c.g[RA][0];
    let v = tag_field_get_binary(c, arg64(c, 0), arg64(c, 1), arg64(c, 2) as i64, arg64(c, 3));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_tag_field_get_encoded(c: &mut Cpu) {
    if c.pc != GET_ENCODED_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, GET_ENCODED_ENTRY, GET_ENCODED_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = tag_field_get_encoded(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_tag_field_get_date(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_get_date(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_tag_field_get_date_ymdhms(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_get_date_ymdhms(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done_u64(c, ra, r);
}

fn a_tag_field_get_date_packed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_get_date_packed(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_tag_field_parse_decimal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = tag_field_parse_decimal(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ds_secstotime(c: &mut Cpu) {
    if c.pc != DS_SECSTOTIME_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, DS_SECSTOTIME_ENTRY, DS_SECSTOTIME_END);
        return;
    }
    let ra = c.g[RA][0];
    let out_full = arg64(c, 0);
    let _ = ds_secstotime(c, out_full as u32, arg(c, 1));
    c.g[V0][0] = out_full;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- TagFieldGetStructure (0x3ed678). ----------------------------------------------------------

/// `int TagFieldGetStructure(const char* data, void* buffer, int len, const char* tmpl)`
/// (0x3ed678, old label `TagFieldGetBinary`): decode comma-separated tag value text into a
/// structure laid out by `tmpl`. A null buffer decodes into a scratch frame of the old size
/// (`0x440`) with the limit taken from the null pointer, so only the first item is processed.
pub fn tag_field_get_binary(c: &mut Cpu, data: u64, buffer: u64, len: i64, tmpl: u64) -> u32 {
    with_scratch(c, 0x440, |c, local| {
        let buf_low = buffer as u32;
        let limit = if len >= 0 {
            buf_low.wrapping_add(len as u32)
        } else {
            buf_low.wrapping_add(0xffff)
        };
        let buf_base = if buffer == 0 { local } else { buf_low };
        read_binary(c, field_text(data), guest_byte, buf_base, limit, tmpl, None)
    })
}

/// The hexadecimal digits that one `l` of a template takes at most.
const LONG_WORD_DIGITS: i32 = 8;

/// Decode a long-word template. An empty or short template leaves some output
/// unwritten. An empty value, by contrast, supplies zero for every requested word.
pub(crate) fn binary_words<const N: usize>(c: &mut Cpu, data: u64, tmpl: u64) -> Option<[u32; N]> {
    read_words(c, field_text(data), guest_byte, tmpl)
}

/// [`binary_words`] of an owned text.
pub(crate) fn text_words<const N: usize>(c: &mut Cpu, text: &[u8], tmpl: u64) -> Option<[u32; N]> {
    let byte = |_: &mut Cpu, at| text.get(at as usize).copied().unwrap_or(0);
    read_words(c, 0, byte, tmpl)
}

fn read_words<const N: usize>(
    c: &mut Cpu,
    data: u32,
    load: impl Fn(&mut Cpu, u32) -> u8,
    tmpl: u64,
) -> Option<[u32; N]> {
    let mut words = [0; N];
    let bytes = std::mem::size_of_val(&words) as u32;
    if bytes == 0 || read_binary(c, data, load, 0, bytes, tmpl, Some(&mut words)) == bytes {
        Some(words)
    } else {
        None
    }
}

/// The text of a field. A missing one reads as empty.
fn field_text(data: u64) -> u32 {
    if data == 0 { EMPTY_NAME } else { data as u32 }
}

fn guest_byte(c: &mut Cpu, at: u32) -> u8 {
    c.lbu(at) as u8
}

// Keep guest stores interleaved with the reads because the template and data
// may overlap the destination. With owned output the cursor is a byte offset.
// Numbers come from `load`; the other items are only read from guest memory.
fn read_binary(
    c: &mut Cpu,
    data: u32,
    load: impl Fn(&mut Cpu, u32) -> u8,
    buf_base: u32,
    limit: u32,
    tmpl: u64,
    mut words: Option<&mut [u32]>,
) -> u32 {
    let mut data_ptr = data;
    let mut cursor = buf_base;
    let mut fmt = tmpl as u32;
    if c.lbu(fmt) == 0 {
        return cursor.wrapping_sub(buf_base);
    }
    loop {
        let top_u = c.lbu(fmt);
        let top_s = (top_u as u8 as i8) as i64;
        let mut temp_byte: u64;
        if top_s == b'#' as i64 {
            fmt = fmt.wrapping_add(1);
            loop {
                let b = c.lb(fmt) as i64;
                if b == 0 {
                    break;
                }
                fmt = fmt.wrapping_add(1);
                if b == b'=' as i64 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, GET_BINARY_HEAD_SKIP);
                }
            }
            temp_byte = c.lbu(fmt);
        } else {
            temp_byte = c.lbu(fmt);
        }
        let mut count: u32 = 0;
        if is_digit_u(temp_byte) {
            loop {
                count = count
                    .wrapping_mul(10)
                    .wrapping_add((temp_byte & 0xf) as u32);
                fmt = fmt.wrapping_add(1);
                temp_byte = c.lbu(fmt);
                if !is_digit_u(temp_byte) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, GET_BINARY_HEAD_DIGIT);
                }
            }
        }
        let cur_u = c.lbu(fmt);
        let cur_s = c.lb(fmt) as i64;
        if words.is_some() {
            assert_eq!(
                cur_s, b'l' as i64,
                "word output requires a long-word template"
            );
        }
        if cur_s == b'a' as i64 {
            if count == 0 {
                cursor = cursor.wrapping_add(1);
            } else {
                cursor = cursor.wrapping_add(count);
            }
        }
        let size: i32 = match cur_u as u8 {
            b'b' => 2,
            b'w' => 4,
            b'l' => LONG_WORD_DIGITS,
            _ => 0,
        };
        if size > 0 {
            let stored = read_number(c, &mut data_ptr, size, &load);
            if cur_s == b'b' as i64 {
                c.sb(cursor, stored as u64);
                cursor = cursor.wrapping_add(1);
            } else if cur_s == b'w' as i64 {
                c.sh(cursor, stored as u64);
                cursor = cursor.wrapping_add(2);
            } else if cur_s == b'l' as i64 {
                if let Some(out) = words.as_deref_mut() {
                    out[(cursor / 4) as usize] = stored;
                } else {
                    c.sw(cursor, stored as u64);
                }
                cursor = cursor.wrapping_add(4);
            }
        }
        let ch_signed = c.lb(fmt) as i64;
        if ch_signed == b's' as i64 && (count as i32) > 0 {
            let count_i = (count as i32) as i64;
            let mut size_s: u32 = 0;
            loop {
                let sb0 = c.lb(data_ptr) as i64;
                let ub0 = c.lbu(data_ptr);
                if !(sb0 >= 48 || sb0 == b'%' as i64) {
                    if (size_s as i32 as i64) < count_i {
                        fill_zero(c, cursor, &mut size_s, count_i);
                    }
                    break;
                }
                let next_size = size_s.wrapping_add(1);
                let copy_ok = (next_size as i32 as i64) < count_i;
                let room = (size_s as i32 as i64) < count_i;
                if copy_ok {
                    if event_due(c) {
                        deliver_event_here(c, GET_BINARY_HEAD_S);
                    }
                    let dst = cursor.wrapping_add(size_s);
                    if sb0 == b'%' as i64 {
                        let hi_idx = c.lb(data_ptr.wrapping_add(1)) as i64 as u32;
                        let lo_idx = c.lb(data_ptr.wrapping_add(2)) as i64 as u32;
                        let hi = c.lbu(HEX_DECODE_HI.wrapping_add(hi_idx)) as u32;
                        let lo = c.lbu(HEX_DECODE_LO.wrapping_add(lo_idx)) as u32;
                        data_ptr = data_ptr.wrapping_add(3);
                        c.sb(dst, (hi | lo) as u64);
                    } else {
                        data_ptr = data_ptr.wrapping_add(1);
                        c.sb(dst, ub0);
                    }
                    size_s = next_size;
                } else {
                    if room {
                        fill_zero(c, cursor, &mut size_s, count_i);
                    }
                    break;
                }
            }
            let next_data = data_ptr.wrapping_add(1);
            let cur_data = c.lb(data_ptr) as i64;
            cursor = cursor.wrapping_add(size_s);
            if cur_data == b',' as i64 {
                data_ptr = next_data;
            }
        }
        if !(sx(cursor) < sx(limit)) {
            break;
        }
        fmt = fmt.wrapping_add(1);
        let next_ch = c.lb(fmt) as i64;
        let prev_fmt = fmt.wrapping_sub(1);
        if next_ch == b'*' as i64 {
            fmt = prev_fmt;
        }
        let more_fmt = c.lb(fmt) as i64 != 0;
        if !more_fmt {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, GET_BINARY_HEAD_FMT);
        }
    }
    cursor.wrapping_sub(buf_base)
}

fn read_number(
    c: &mut Cpu,
    cursor: &mut u32,
    size: i32,
    load: impl Fn(&mut Cpu, u32) -> u8,
) -> u32 {
    let signed = |c: &mut Cpu, at| i64::from(load(c, at) as i8);
    let mut data_ptr = *cursor;
    let orig_first = signed(c, data_ptr);
    let data_plus_one = data_ptr.wrapping_add(1);
    let negative = orig_first == b'-' as i64;
    if negative {
        data_ptr = data_plus_one;
    }
    let mut value: u32 = 0;
    let mut rem = size;
    let first_signed = signed(c, data_ptr);
    let mut byte_u = load(c, data_ptr);
    if first_signed < 48 {
        if rem > 0 && signed(c, data_ptr) == b',' as i64 {
            data_ptr = data_ptr.wrapping_add(1);
        }
    } else {
        loop {
            let signed_idx = (byte_u as i8) as u32;
            let table_addr = HEX_DECODE_LO.wrapping_add(signed_idx);
            data_ptr = data_ptr.wrapping_add(1);
            rem = rem.wrapping_sub(1);
            let v = c.lbu(table_addr) as u32;
            value = value.wrapping_shl(4) | v;
            if rem <= 0 {
                break;
            }
            let next_signed = signed(c, data_ptr);
            byte_u = load(c, data_ptr);
            if next_signed < 48 {
                if rem > 0 && signed(c, data_ptr) == b',' as i64 {
                    data_ptr = data_ptr.wrapping_add(1);
                }
                break;
            }
            if event_due(c) {
                deliver_event_here(c, GET_BINARY_HEAD_HEX);
            }
        }
    }
    let stored = if negative {
        0u32.wrapping_sub(value)
    } else {
        value
    };

    *cursor = data_ptr;
    stored
}

fn fill_zero(c: &mut Cpu, cursor: u32, size_s: &mut u32, count_i: i64) {
    loop {
        let dst = cursor.wrapping_add(*size_s);
        *size_s = (*size_s).wrapping_add(1);
        let more = (*size_s as i32 as i64) < count_i;
        c.sb(dst, 0);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, GET_BINARY_HEAD_FILL);
        }
    }
}

// --- TagFieldGetCrypt (0x3ed970). ---------------------------------------------------------------

/// `int TagFieldGetCrypt(const char* data, char* buf, int len, const unsigned char* key,
/// const char* defval)` (0x3ed970, old label `TagFieldGetEncoded`): decode a `$`-prefixed
/// encrypted field using `key` (default key when null/empty), measure/count pairs for a null
/// buffer, or fall back to `TagFieldGetString` for non-`$` text. Returns a full 64-bit value
/// (the callee's `v0`, `-1`, or a sign-extended count).
pub fn tag_field_get_encoded(
    c: &mut Cpu,
    data: u64,
    buf: u64,
    len: u64,
    key: u64,
    dflt: u64,
) -> R<u64> {
    with_stack(c, 0x10, |c, _local| -> R<u64> {
        if data == 0 {
            return Ok(u64::MAX);
        }
        let data32 = data as u32;
        if c.lb(data32) as i64 != b'$' as i64 {
            let v = call_full(c, TAG_FIELD_GET_STRING, [data, buf, len, dflt, 0, 0, 0, 0])?;
            return Ok(v);
        }
        let mut key32 = key as u32;
        if key == 0 || c.lbu(key32) == 0 {
            key32 = TAG_FALLBACK_KEY;
        }
        if buf == 0 {
            let mut cursor = data32.wrapping_add(1);
            let mut first = c.lbu(cursor);
            let mut count: u32 = 0;
            loop {
                if first < 0x30 {
                    break;
                }
                if c.lbu(cursor.wrapping_add(1)) < 0x30 {
                    break;
                }
                cursor = cursor.wrapping_add(2);
                if event_due(c) {
                    deliver_event_here(c, GET_ENCODED_HEAD_COUNT);
                }
                count = count.wrapping_add(1);
                first = c.lbu(cursor);
            }
            return Ok(sx(count));
        }
        let len_i = len as i64;
        if len_i <= 0 {
            return Ok(u64::MAX);
        }
        let mut buf_cursor = buf as u32;
        let mut data_cursor = data32.wrapping_add(1);
        let mut key_cursor = key32;
        let mut count: u32 = 1;
        if (count as i32 as i64) >= len_i {
            c.sb(buf_cursor, 0);
            return Ok(sx(count.wrapping_sub(1)));
        }
        if c.lbu(data_cursor) < 0x30 {
            c.sb(buf_cursor, 0);
            return Ok(sx(count.wrapping_sub(1)));
        }
        if c.lbu(data_cursor.wrapping_add(1)) < 0x30 {
            c.sb(buf_cursor, 0);
            return Ok(sx(count.wrapping_sub(1)));
        }
        let mut a1_char = c.lbu(data_cursor) as u32;
        let mut prev: u32 = 0;
        loop {
            count = count.wrapping_add(1);
            let second = c.lbu(data_cursor.wrapping_add(1)) as u32;
            let more = (count as i32 as i64) < len_i;
            let hi_idx = HEX_DECODE_HI.wrapping_add(a1_char);
            let key_byte = c.lbu(key_cursor) as u32;
            let lo_idx = HEX_DECODE_LO.wrapping_add(second);
            let hi = c.lbu(hi_idx) as u32;
            let lo = c.lbu(lo_idx) as u32;
            key_cursor = key_cursor.wrapping_add(1);
            let next_key = c.lbu(key_cursor);
            let raw = hi | lo;
            let decoded = key_byte ^ raw;
            if next_key == 0 {
                key_cursor = key32;
            }
            let rotated = decoded.wrapping_shl(5) | (decoded >> 3);
            c.sb(buf_cursor, (rotated ^ prev) as u64);
            buf_cursor = buf_cursor.wrapping_add(1);
            let cur0 = c.lbu(data_cursor) as u32;
            let cur1 = c.lbu(data_cursor.wrapping_add(1)) as u32;
            let hi2 = c.lbu(HEX_DECODE_HI.wrapping_add(cur0)) as u32;
            let lo2 = c.lbu(HEX_DECODE_LO.wrapping_add(cur1)) as u32;
            data_cursor = data_cursor.wrapping_add(2);
            prev = lo2 | hi2;
            if !more {
                c.sb(buf_cursor, 0);
                return Ok(sx(count.wrapping_sub(1)));
            }
            if c.lbu(data_cursor) < 0x30 {
                c.sb(buf_cursor, 0);
                return Ok(sx(count.wrapping_sub(1)));
            }
            if c.lbu(data_cursor.wrapping_add(1)) < 0x30 {
                c.sb(buf_cursor, 0);
                return Ok(sx(count.wrapping_sub(1)));
            }
            a1_char = c.lbu(data_cursor) as u32;
            if event_due(c) {
                deliver_event_here(c, GET_ENCODED_HEAD_DECODE);
            }
        }
    })
}

// --- TagFieldGetTime (0x3edb08). ----------------------------------------------------------------

/// `unsigned int TagFieldGetTime(char* data, unsigned int defval)` (0x3edb08, old label
/// `TagFieldGetDate`): parse `$`-hex, a plain decimal number, or `YYYY-MM-DD HH:MM:SS` into
/// seconds; zero/unparseable falls back to `defval`, or `ds_timeinsecs` when both are zero.
/// The return keeps the full 64-bit `v0` (fallback values are passed through whole).
pub fn tag_field_get_date(c: &mut Cpu, data: u64, dflt: u64) -> R<u64> {
    with_stack(c, 0x90, |c, local| -> R<u64> {
        let mut result: u64 = 0;
        if data != 0 {
            let base_ptr = data as u32;
            let mut ptr = base_ptr;
            if c.lb(ptr) as i64 == b'$' as i64 {
                ptr = ptr.wrapping_add(1);
                if (c.lb(ptr) as i64) >= 48 {
                    let mut r32: u32 = 0;
                    loop {
                        let b = c.lbu(ptr) as u32;
                        let idx = ((b as u8) as i8) as i32 as u32;
                        r32 = r32.wrapping_shl(4) | c.lbu(HEX_DECODE_LO.wrapping_add(idx)) as u32;
                        ptr = ptr.wrapping_add(1);
                        if (c.lb(ptr) as i64) < 48 {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, GET_DATE_HEAD_HEX);
                        }
                    }
                    result = sx(r32);
                }
            } else if is_digit_u(c.lbu(ptr)) {
                let (end_after_value, value) = parse_decimal_core(c, ptr);
                if (c.lb(end_after_value) as i64) < 33 {
                    result = sx(value);
                } else if is_digit_u(c.lbu(ptr)) {
                    let (end, year) = parse_decimal_core(c, ptr);
                    let mut p = skip_dash_or_dot(c, end);
                    let (end, mon) = parse_decimal_core(c, p);
                    p = skip_dash_or_dot(c, end);
                    let (end, mday) = parse_decimal_core(c, p);
                    p = end;
                    if c.lb(p) as i64 == 0x20 {
                        p = p.wrapping_add(1);
                    }
                    let (end, hour) = parse_decimal_core(c, p);
                    p = end;
                    if c.lb(p) as i64 == 0x3a {
                        p = p.wrapping_add(1);
                    }
                    let (end, min) = parse_decimal_core(c, p);
                    p = end;
                    if c.lb(p) as i64 == 0x3a {
                        p = p.wrapping_add(1);
                    }
                    let (_end, sec) = parse_decimal_core(c, p);
                    let mon_i = mon as i32;
                    let mday_i = mday as i32;
                    let hour_i = hour as i32;
                    let min_i = min as i32;
                    let sec_i = sec as i32;
                    let date_ok = year.wrapping_sub(1970) < 130
                        && mon_i > 0
                        && mon_i < 13
                        && mday_i > 0
                        && mday_i < 32;
                    let time_ok = (0..24).contains(&hour_i)
                        && (0..60).contains(&min_i)
                        && (0..62).contains(&sec_i);
                    if date_ok && time_ok {
                        c.sw(local.wrapping_add(TM_SEC), sx(sec));
                        c.sw(local.wrapping_add(TM_MIN), sx(min));
                        c.sw(local.wrapping_add(TM_HOUR), sx(hour));
                        c.sw(local.wrapping_add(TM_MDAY), sx(mday));
                        c.sw(local.wrapping_add(TM_MON), sx(mon.wrapping_sub(1)));
                        c.sw(local.wrapping_add(TM_YEAR), sx(year.wrapping_sub(1900)));
                        c.sw(local.wrapping_add(TM_WDAY), 0);
                        c.sw(local.wrapping_add(TM_YDAY), 0);
                        c.sw(local.wrapping_add(TM_ISDST), 0xffff_ffff);
                        c.g[V0][0] = sx(year.wrapping_sub(1900));
                        let ret = call_wide(c, DS_TIMETOSECS, [sx(local)])?;
                        result = sx(ret as u32);
                    }
                }
            }
        }
        if result == 0 {
            result = dflt;
            if result == 0 {
                c.g[V0][0] = 0;
                result = call_wide(c, DS_TIMEINSECS, [])?;
            }
        }
        Ok(result)
    })
}

// --- Calendar split getters (0x3edd70, 0x3ede80). -----------------------------------------------

/// `int TagFieldGetDateTime(char* data, int* y, int* mo, int* d, int* h, int* mi, int* s,
/// int off)` (0x3edd70, old label `TagFieldGetDateYMDHMS`): split a date tag into calendar
/// fields; -1 when the tag is missing/below 2 or conversion fails.
pub fn tag_field_get_date_ymdhms(
    c: &mut Cpu,
    data: u64,
    y: u64,
    mo: u64,
    d: u64,
    h: u64,
    mi: u64,
    s: u64,
    off: u64,
) -> R<u64> {
    let Some(date) = date_value(c, data, off)? else {
        return Ok(u64::MAX);
    };
    for (at, value) in [y, mo, d, h, mi, s].into_iter().zip(date.fields()) {
        if at != 0 {
            c.sw(at as u32, sx(value));
        }
    }
    Ok(0)
}

/// A date as a player reads it: the full year, and months and days from 1.
pub(crate) struct DateValue {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl DateValue {
    fn fields(&self) -> [u32; 6] {
        [
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
        ]
    }
}

/// The date in a field, `offset` seconds later, or `None` if it is missing or not a date.
pub(crate) fn date_value(c: &mut Cpu, data: u64, offset: u64) -> R<Option<DateValue>> {
    with_stack(c, 0xb0, |c, _local| {
        let secs = call_wide(c, TAG_FIELD_GET_DATE, [data, 1])?;
        if secs < 2 {
            return Ok(None);
        }
        let tm = seconds_to_calendar(c, (secs as u32).wrapping_add(offset as u32));
        Ok(Some(DateValue {
            year: tm.year.wrapping_add(1900),
            month: tm.mon.wrapping_add(1),
            day: tm.mday,
            hour: tm.hour,
            minute: tm.min,
            second: tm.sec,
        }))
    })
}

/// `int TagFieldGetPackedDateTime(char* data, unsigned int* date, unsigned int* time,
/// int offset)` (0x3ede80, old label `TagFieldGetDatePacked`): split a date tag into packed
/// date/time bit fields; -1 when the tag is missing/below 2 or conversion fails.
pub fn tag_field_get_date_packed(c: &mut Cpu, data: u64, date: u64, time: u64, off: u64) -> R<u64> {
    with_stack(c, 0x70, |c, _local| -> R<u64> {
        let secs = call_full(c, TAG_FIELD_GET_DATE, [data, 1, 0, 0, 0, 0, 0, 0])?;
        if secs < 2 {
            return Ok(u64::MAX);
        }
        let secs_off = (secs as u32).wrapping_add(off as u32);
        let tm = seconds_to_calendar(c, secs_off);
        if date != 0 {
            let packed = (tm.year.wrapping_add(1900).wrapping_shl(16))
                | (tm.mon.wrapping_add(1).wrapping_shl(8))
                | tm.mday;
            c.sw(date as u32, packed as u64);
        }
        if time != 0 {
            let packed = tm.hour.wrapping_shl(16) | tm.min.wrapping_shl(8) | tm.sec;
            c.sw(time as u32, packed as u64);
        }
        Ok(0)
    })
}

// --- TagField_ParseDecimal (0x3eae68). ---------------------------------------------------------

/// `char* TagField_ParseDecimal(char* p, uint* out)` (0x3eae68): parse an unsigned decimal at
/// `p`, writing the running value into `*out` after each digit (and 0 first). Returns the
/// pointer just past the digits.
pub fn tag_field_parse_decimal(c: &mut Cpu, text: u32, out: u32) -> u32 {
    c.sw(out, 0);
    let mut p = text;
    let mut chr = c.lbu(p);
    if is_digit_u(chr) {
        let mut value: u32 = 0;
        loop {
            p = p.wrapping_add(1);
            value = value.wrapping_mul(10).wrapping_add((chr & 0xf) as u32);
            c.sw(out, value as u64);
            chr = c.lbu(p);
            if !is_digit_u(chr) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PARSE_DECIMAL_HEAD);
            }
        }
    }
    p
}

// --- ds_secstotime (0x3eaeb8). -----------------------------------------------------------------

/// `void* ds_secstotime(void* out, int secs)` (0x3eaeb8, `LobbyApi_secondsToCalendar`):
/// split seconds since 1970 into the `sDsTmK2` record at `out` (all fields except weekday)
/// and return `out`.
pub fn ds_secstotime(c: &mut Cpu, out: u32, secs: u32) -> u32 {
    let tm = seconds_to_calendar(c, secs);
    c.sw(out.wrapping_add(TM_SEC), sx(tm.sec));
    c.sw(out.wrapping_add(TM_MIN), sx(tm.min));
    c.sw(out.wrapping_add(TM_HOUR), sx(tm.hour));
    c.sw(out.wrapping_add(TM_YEAR), sx(tm.year));
    c.sw(out.wrapping_add(TM_YDAY), sx(tm.yday));
    c.sw(out.wrapping_add(TM_MON), sx(tm.mon));
    c.sw(out.wrapping_add(TM_MDAY), sx(tm.mday));
    c.sw(out.wrapping_add(TM_ISDST), sx(tm.isdst));
    out
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_d678, a_tag_field_get_binary, "TagFieldGetBinary"),
    (0x003e_d970, a_tag_field_get_encoded, "TagFieldGetEncoded"),
    (0x003e_db08, a_tag_field_get_date, "TagFieldGetDate"),
    (
        0x003e_dd70,
        a_tag_field_get_date_ymdhms,
        "TagFieldGetDateYMDHMS",
    ),
    (
        0x003e_de80,
        a_tag_field_get_date_packed,
        "TagFieldGetDatePacked",
    ),
    (
        0x003e_ae68,
        a_tag_field_parse_decimal,
        "TagField_ParseDecimal",
    ),
    (0x003e_aeb8, a_ds_secstotime, "ds_secstotime"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, elf_image};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tags_4`).
    const GATE: u32 = DATA + 0x2950;
    const MAGIC: u32 = 0x5e21_0026;

    // Script/counter/result words: DATA + 0x10000 .. 0x10200.
    const RES: u32 = DATA + 0x10000;
    const COUNTER: u32 = DATA + 0x10008;
    const CLOCK_CALLS: u32 = DATA + 0x10010;
    const NO_DATE: u32 = DATA + 0x10014;
    /// `t0..t3` of up to two clock calls.
    const UNUSED: u32 = DATA + 0x10018;
    /// What a conversion that finds no date leaves in them.
    const LEFT: [u64; 4] = [0x1111_2222_3333_4444, u64::MAX, 0x8000_0000, 7];
    const SCRIPT: u32 = DATA + 0x10100;

    // Fixture strings and buffers: DATA + 0x20000 .. 0x34000.
    const DATA_STR: u32 = DATA + 0x20000;
    const FMT_STR: u32 = DATA + 0x20100;
    const KEY_STR: u32 = DATA + 0x20200;
    const BUF: u32 = DATA + 0x20300;
    const OUT: u32 = DATA + 0x31000;

    // --- Gated fake callees. -------------------------------------------------------------------

    fn next_script64(c: &mut Cpu) -> u64 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n.wrapping_add(1));
        c.bus.read64(SCRIPT + 8 * (n % 64))
    }

    fn reset_script(c: &mut Cpu, vals: &[u64]) {
        c.bus.write32(COUNTER, 0);
        for i in 0..64u32 {
            c.bus.write64(SCRIPT + 8 * i, 0);
        }
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(SCRIPT + 8 * i as u32, *v);
        }
    }

    macro_rules! gated_script_fake {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let v = next_script64(c);
                c.g[V0][0] = v;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_script_fake!(fake_003ed378, ssx3_ee::s14::f_003ed378__generated);
    gated_script_fake!(fake_003edb08, ssx3_ee::s14::f_003edb08__generated);

    /// Neither clock call is given `t0..t3`, so what they held before has to be there.
    fn log_unused(c: &mut Cpu) {
        let calls = c.bus.read32(CLOCK_CALLS);
        c.bus.write32(CLOCK_CALLS, calls + 1);
        for (i, r) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.bus
                .write64(UNUSED + 0x20 * calls + 8 * i as u32, c.g[r][0]);
        }
    }

    fn fake_003ef088(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_003ef088),
                ssx3_ee::s14::f_003ef088__generated,
            );
        }
        log_unused(c);
        c.g[V0][0] = next_script64(c);
        c.pc = c.g[RA][0] as u32;
    }

    /// `ds_timetosecs`: answer a 64-bit hash of the nine `sDsTmK2` words at `a0` (with high
    /// bits set so the caller's truncation/sign extension is exercised), or find no such date.
    fn fake_003eb090(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_003eb090),
                ssx3_ee::s14::f_003eb090__generated,
            );
        }
        log_unused(c);
        let tm = c.g[A0][0] as u32;
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..9u32 {
            let w = c.bus.read32(tm.wrapping_add(4 * i)) as u64;
            h ^= w;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        c.g[V0][0] = h ^ 0x1234_5678_9abc_def0;
        if c.bus.read32(NO_DATE) != 0 {
            c.g[V0][0] = 0;
            for (r, left) in [T0, T1, T2, T3].into_iter().zip(LEFT) {
                c.g[r][0] = left;
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003ED378),
                fake_003ed378,
                prev_cell(fake_003ed378),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EB090),
                fake_003eb090,
                prev_cell(fake_003eb090),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EDB08),
                fake_003edb08,
                prev_cell(fake_003edb08),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EF088),
                fake_003ef088,
                prev_cell(fake_003ef088),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    fn put_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
        c.bus.write8(at + s.len() as u32 + 1, 0);
    }

    /// Real table stand-ins: hex nibble tables and the month-length table rows (plain then
    /// leap, as the old tests' `tables` fixture), plus the default key string "GS".
    fn write_tables(c: &mut Cpu) {
        for i in 0..256u32 {
            let v = (i as u8 as char).to_digit(16).unwrap_or(0) as u8;
            c.bus.write8(HEX_DECODE_HI + i, v << 4);
            c.bus.write8(HEX_DECODE_LO + i, v);
        }
        for (i, days) in [
            31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 31, 29, 31, 30, 31, 30, 31, 31, 30, 31,
            30, 31,
        ]
        .iter()
        .enumerate()
        {
            c.bus.write32(MONTH_DAYS + i as u32 * 4, *days);
        }
        for (i, b) in b"GS\0".iter().enumerate() {
            c.bus.write8(TAG_FALLBACK_KEY + i as u32, *b);
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RES, 0);
        arm(c);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RES, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RES, c.g[V0][0]);
            }
        };
    }

    fn map_parse_memset(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003e_ae68 | 0x0041_6210 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn map_calendar(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003e_aeb8 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    // --- TagField_ParseDecimal. ----------------------------------------------------------------

    pair!(
        old_parse,
        new_parse,
        ssx3_ee::s14::f_003eae68__generated,
        a_tag_field_parse_decimal
    );

    // Branches: non-digit first char (empty, ':'); one-digit and multi-digit strings;
    // stop at ':'/NUL; u32 wrap values (9999999999, 4294967295, 2^64). Event back-edge not
    // triggered (native code charges no cycles).
    #[test]
    fn tag_field_parse_decimal_boundary() {
        fakes::boundary_mapped(
            old_parse,
            new_parse,
            48,
            &|c, seed| {
                base(c, seed, 0x003e_ae68);
                let text = DATA_STR;
                let out = OUT;
                let s: &[u8] = match seed % 12 {
                    0 => b"",
                    1 => b":9",
                    2 => b"0",
                    3 => b"7",
                    4 => b"42",
                    5 => b"123456789",
                    6 => b"12:34",
                    7 => b"007",
                    8 => b"9999999999",
                    9 => b"4294967295",
                    _ => b"18446744073709551616",
                };
                put_str(c, text, s);
                c.bus.write32(out, 0xdead_beef);
                c.g[A0][0] = sx(text);
                c.g[A1][0] = sx(out);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TagFieldGetStructure (old label TagFieldGetBinary). ------------------------------------

    pair!(
        old_binary,
        new_binary,
        ssx3_ee::s14::f_003ed678__generated,
        a_tag_field_get_binary
    );

    // Branches: empty template; '#' skip to '=' and to NUL; digit counts (none/zero/nonzero);
    // 'a' count 0/advanced; b/w/l/unknown sizes; '-' negation; value_end first char <'0' with
    // and without comma skip; hex loop multi-digit, exit by size (no comma skip) or by char
    // (comma skip and no comma); sb/sh/sw stores; 's' count<=0 and >0 with plain bytes, %xx
    // escapes, fill loops, early stop and comma skip; '*' repeat until the limit; null vs
    // non-null buffer, len 0/1/4/16/-1, null data. Unreached: the generated body's
    // `A2 <= 0` test after value_end and the `room == false` fill arm (unreachable by
    // construction: the value loop exits at size 0 before value_end, and the string block
    // is only entered with count > 0), plus event back-edges (cycles never become due).
    #[test]
    fn tag_field_get_binary_boundary() {
        const FMTS: &[&[u8]] = &[
            b"",
            b"llwb",
            b"llwwbb",
            b"wwww",
            b"b3aw2al",
            b"4al",
            b"as",
            b"6s",
            b"#fieldname=6s",
            b"#x=4s",
            b"4sb",
            b"2:b",
            b"#",
            b"s",
            b"bbbb",
            b"b3aw2al6s",
            b"4a2ab",
        ];
        const DATAS: &[&[u8]] = &[
            b"$4142",
            b"-12",
            b"0",
            b"4142,4344",
            b"",
            b"$0a0b",
            b"a0,41",
            b"zz",
            b"%41ABC",
            b"41,X",
            b"12,34",
            b"-,",
            b"00",
            b"%",
        ];
        const CROSS: u32 = 17 * 14;
        const SEEDS: u32 = CROSS + 16;
        fakes::boundary_mapped(
            old_binary,
            new_binary,
            SEEDS,
            &|c, seed| {
                base(c, seed, 0x003e_d678);
                write_tables(c);
                let (fmt_bytes, data_bytes, len, buf_null, data_null): (
                    &[u8],
                    &[u8],
                    i64,
                    bool,
                    bool,
                ) = if seed < CROSS {
                    let fi = seed as usize % FMTS.len();
                    let di = seed as usize / FMTS.len() % DATAS.len();
                    let lens = [0i64, 1, 4, 16, -1];
                    let len = lens[(seed as usize % 5) as usize];
                    let buf_null = (seed / 7) % 2 == 1;
                    let data_null = (seed / 11) % 3 == 0;
                    (FMTS[fi], DATAS[di], len, buf_null, data_null)
                } else {
                    let ri = (seed - CROSS) as usize;
                    let lens = [1i64, 2, 3, 5];
                    let len = lens[(ri / 2) % 4];
                    let buf_null = ri >= 8;
                    let data_bytes: &[u8] = if ri % 2 == 0 { b"414243" } else { b"41" };
                    (&b"b*"[..], data_bytes, len, buf_null, false)
                };
                put_str(c, FMT_STR, fmt_bytes);
                put_str(c, DATA_STR, data_bytes);
                for i in 0..0x20u32 {
                    c.bus.write32(BUF + 4 * i, 0x5858_5858);
                }
                c.g[A0][0] = if data_null { 0 } else { sx(DATA_STR) };
                c.g[A1][0] = if buf_null { 0 } else { sx(BUF) };
                c.g[A2][0] = len as i64 as u64;
                c.g[A3][0] = sx(FMT_STR);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TagFieldGetCrypt (old label TagFieldGetEncoded). ---------------------------------------

    pair!(
        old_encoded,
        new_encoded,
        ssx3_ee::s14::f_003ed970__generated,
        a_tag_field_get_encoded
    );

    // Branches: null data; non-$ plain/empty -> full-64 GetString answer (including the 5th
    // dflt argument and noncanonical values); $ with null/empty/explicit key; null buffer
    // count with first<0x30, second<0x30 and multiple pairs; non-null buffer with len
    // 0/-1/1/2/3/4/5/16; entry prechecks for first/second char <0x30; mid-loop first/second
    // <0x30; stops by len or NUL; single/multi/fallback key wrap; non-hex table chars.
    // Event back-edges not triggered.
    #[test]
    fn tag_field_get_encoded_boundary() {
        const PLAIN: &[&[u8]] = &[
            b"plain", b"", b"abc", b"x", b"123", b" ", b"P", b"a", b"longer", b"zz", b"0", b"!",
        ];
        fakes::boundary(old_encoded, new_encoded, 120, &|c, seed| {
            base(c, seed, 0x003e_d970);
            write_tables(c);
            let ret = [0x1234_5678_9abc_def0u64, 0x0000_0001_0000_0000, u64::MAX, 0]
                [(seed / 40) as usize % 4];
            reset_script(c, &[ret]);
            for i in 0..0x20u32 {
                c.bus.write32(BUF + 4 * i, 0x5858_5858);
            }
            let case = (seed % 40) as u32;
            let (data_ptr, buf_ptr, len, key_ptr, dflt): (u64, u64, u64, u64, u64);
            if case == 0 {
                data_ptr = 0;
                buf_ptr = sx(BUF);
                len = 0x40;
                key_ptr = sx(KEY_STR);
                dflt = 0;
                put_str(c, KEY_STR, b"key");
            } else if case <= 12 {
                let i = (case - 1) as usize;
                put_str(c, DATA_STR, PLAIN[i]);
                let b = if i % 3 == 0 { 0 } else { sx(BUF) };
                let lens = [0x40u64, 0, 3, (-1i64) as u64];
                let l = lens[i % 4];
                let d = if i == 0 {
                    0x1234_5678_9abc_def0u64
                } else if i == 1 {
                    0
                } else {
                    sx(DATA_STR + 0x80)
                };
                put_str(c, KEY_STR, b"key");
                data_ptr = sx(DATA_STR);
                buf_ptr = b;
                len = l;
                key_ptr = sx(KEY_STR);
                dflt = d;
            } else {
                let sub = case - 13;
                let (text, buf_nonnull, l, key_kind): (&[u8], bool, i64, u8) = match sub {
                    0 => (b"$4142", false, 0x40, 0),
                    1 => (b"$", false, 0x40, 0),
                    2 => (b"$4", false, 0x40, 0),
                    3 => (b"$!", false, 0x40, 0),
                    4 => (b"$41424344", false, 0x40, 1),
                    5 => (b"$4142", false, 0x40, 2),
                    6 => (b"$4142", true, 0, 0),
                    7 => (b"$4142", true, -1, 0),
                    8 => (b"$4142", true, 1, 0),
                    9 => (b"$4142", true, 2, 0),
                    10 => (b"$414243", true, 3, 0),
                    11 => (b"$41424344", true, 4, 0),
                    12 => (b"$41424344", true, 16, 2),
                    13 => (b"$!4", true, 4, 2),
                    14 => (b"$4!", true, 4, 2),
                    15 => (b"$41!2", true, 8, 2),
                    16 => (b"$414!", true, 8, 2),
                    17 => (b"$414243", true, 4, 3),
                    18 => (b"$414243", true, 4, 2),
                    19 => (b"$414243", true, 4, 0),
                    20 => (b"$414243", true, 4, 1),
                    21 => (b"$0a0b", true, 4, 2),
                    22 => (b"$a041a0", true, 4, 2),
                    23 => (b"$zz", true, 4, 2),
                    24 => (b"$4aF0", true, 4, 2),
                    25 => (b"$4142", false, 0x40, 2),
                    _ => (b"$414243", true, 5, 2),
                };
                put_str(c, DATA_STR, text);
                let key_bytes: &[u8] = match key_kind {
                    0 => b"",
                    1 => b"",
                    3 => b"k",
                    _ => b"key",
                };
                put_str(c, KEY_STR, key_bytes);
                data_ptr = sx(DATA_STR);
                buf_ptr = if buf_nonnull { sx(BUF) } else { 0 };
                len = l as i64 as u64;
                key_ptr = match key_kind {
                    0 => 0,
                    1 => sx(KEY_STR),
                    3 => sx(KEY_STR),
                    _ => sx(KEY_STR),
                };
                dflt = 0;
            }
            c.g[A0][0] = data_ptr;
            c.g[A1][0] = buf_ptr;
            c.g[A2][0] = len;
            c.g[A3][0] = key_ptr;
            c.g[T0][0] = dflt;
        });
    }

    // --- TagFieldGetTime (old label TagFieldGetDate). -------------------------------------------

    pair!(
        old_date,
        typed_date,
        ssx3_ee::s14::f_003edb08__generated,
        a_tag_field_get_date
    );

    fn new_date(c: &mut Cpu) {
        let before = [T0, T1, T2, T3].map(|r| c.g[r][0]);
        c.bus.write32(CLOCK_CALLS, 0);
        typed_date(c);
        let calls = c.bus.read32(CLOCK_CALLS);
        for (call, expected) in (0..calls).zip([before, LEFT]) {
            let at = UNUSED + 0x20 * call;
            assert_eq!([0, 1, 2, 3].map(|i| c.bus.read64(at + 8 * i)), expected);
        }
    }

    /// The log of the unused registers is only for the typed side: the original clears its date
    /// with a routine that changes some of them.
    const UNUSED_LOG: std::ops::Range<u32> = CLOCK_CALLS..UNUSED + 0x40;

    // Branches: null data; '$' first char <'0'/good and multi-char hex loop (table hit and
    // non-hex table entry), sign-bit result; non-$ non-digit; plain decimal end <33 (NUL or
    // space) and >=33 (date parse); date parse '-'/'.' separators, space skip and missing
    // colon; every date/time validation bound (year low/high, month 0/13, mday 0/32, hour 24,
    // min 60/negative wrap, sec 62/negative wrap, valid sec 60/61); fallback to full-64 dflt
    // and to ds_timeinsecs when dflt is 0. Unreached: the re-test of `*data` digit after the
    // value parse is always true (the entry already required a digit), as in the generated
    // body; event back-edges are not due.
    #[test]
    fn tag_field_get_date_boundary() {
        const CASES: u32 = 52;
        fakes::boundary_mapped(
            old_date,
            new_date,
            CASES * 3,
            &|c, seed| {
                base(c, seed, 0x003e_db08);
                write_tables(c);
                reset_script(c, &[0x1234_5678_9abc_def0u64 ^ seed as u64]);
                let case = seed % CASES;
                c.bus.write32(NO_DATE, u32::from(case >= 50));
                let (data_null, text, dflt): (bool, &[u8], u64) = match case {
                    0 => (true, b"", 0x1122_3344_5566_7788),
                    1 => (true, b"", 0),
                    2 => (false, b"abc", 0x0102_0304_0506_0708),
                    3 => (false, b"", 0x0102_0304_0506_0708),
                    4 => (false, b":123", 0x0102_0304_0506_0708),
                    5 => (false, b"0", 0x1122_3344_5566_7788),
                    6 => (false, b"0", 0),
                    7 => (false, b"42", 0x1122_3344_5566_7788),
                    8 => (false, b"42 ", 0x1122_3344_5566_7788),
                    9 => (false, b"3000000000", 0x1122_3344_5566_7788),
                    10 => (false, b"4294967295", 0x1122_3344_5566_7788),
                    11 => (false, b"1234567890", 0x1122_3344_5566_7788),
                    12 => (false, b"42x", 0x1122_3344_5566_7788),
                    13 => (false, b"42!", 0x1122_3344_5566_7788),
                    14 => (false, b"2020-01-02 03:04:05", 0x1122_3344_5566_7788),
                    15 => (false, b"2020.01.02 03:04:05", 0x1122_3344_5566_7788),
                    16 => (false, b"2020-01-02 03:04:05", 0),
                    17 => (false, b"1970-01-01 00:00:00", 0x1122_3344_5566_7788),
                    18 => (false, b"1969-01-01 00:00:00", 0x1122_3344_5566_7788),
                    19 => (false, b"2100-01-01 00:00:00", 0x1122_3344_5566_7788),
                    20 => (false, b"2099-13-01 00:00:00", 0x1122_3344_5566_7788),
                    21 => (false, b"2099-00-01 00:00:00", 0x1122_3344_5566_7788),
                    22 => (false, b"2099-01-00 00:00:00", 0x1122_3344_5566_7788),
                    23 => (false, b"2099-01-32 00:00:00", 0x1122_3344_5566_7788),
                    24 => (false, b"2099-01-01 24:00:00", 0x1122_3344_5566_7788),
                    25 => (false, b"2099-01-01 23:60:00", 0x1122_3344_5566_7788),
                    26 => (false, b"2099-01-01 23:59:62", 0x1122_3344_5566_7788),
                    27 => (false, b"2099-01-01 23:59:61", 0x1122_3344_5566_7788),
                    28 => (false, b"2099-12-31 23:59:00", 0x1122_3344_5566_7788),
                    29 => (false, b"1971-01-01 00:00:01", 0x1122_3344_5566_7788),
                    30 => (false, b"$", 0x1122_3344_5566_7788),
                    31 => (false, b"$!", 0x1122_3344_5566_7788),
                    32 => (false, b"$4", 0x1122_3344_5566_7788),
                    33 => (false, b"$4142", 0x1122_3344_5566_7788),
                    34 => (false, b"$0a0b", 0x1122_3344_5566_7788),
                    35 => (false, b"$a041a0", 0x1122_3344_5566_7788),
                    36 => (false, b"$00000000", 0x1122_3344_5566_7788),
                    37 => (false, b"$00000000", 0),
                    38 => (false, b"$80000000", 0x1122_3344_5566_7788),
                    39 => (false, b"$4x", 0x1122_3344_5566_7788),
                    40 => (false, b"2020-01-02 03-04-05", 0x1122_3344_5566_7788),
                    41 => (false, b"2020-01-02 03:04", 0x1122_3344_5566_7788),
                    42 => (false, b"2020-01-02 03:04:62", 0x1122_3344_5566_7788),
                    43 => (false, b"2020-01-02 03:04:60", 0x1122_3344_5566_7788),
                    44 => (false, b"2020-01-02 03:4294967295:05", 0x1122_3344_5566_7788),
                    45 => (false, b"2020-01-02 03:04:4294967295", 0x1122_3344_5566_7788),
                    // Characters below the digits, first and later.
                    46 => (false, b"$ 41", 0x1122_3344_5566_7788),
                    47 => (false, b"$-41", 0x1122_3344_5566_7788),
                    48 => (false, b"$41 42", 0x1122_3344_5566_7788),
                    49 => (false, b"$41/42", 0x1122_3344_5566_7788),
                    // No such date, so the default counts or the clock is asked as well.
                    50 => (false, b"2020-02-31 03:04:05", 0x1122_3344_5566_7788),
                    _ => (false, b"2020-02-31 03:04:05", 0),
                };
                if data_null {
                    // Nobody may read a text there.
                    put_str(c, 0, b"77");
                } else {
                    put_str(c, DATA_STR, text);
                }
                c.g[A0][0] = if data_null { 0 } else { sx(DATA_STR) };
                c.g[A1][0] = dflt;
            },
            map_parse_memset,
            &[UNUSED_LOG],
        );
    }

    // --- TagFieldGetDateTime (old label TagFieldGetDateYMDHMS). ---------------------------------

    pair!(
        old_ymdhms,
        new_ymdhms,
        ssx3_ee::s14::f_003edd70__generated,
        a_tag_field_get_date_ymdhms
    );

    // Branches: full-64 secs <2 (0,1) and >=2 including upper-word-only values
    // (0x1_00000000/1/2, max), offsets incl. -1 wrap, calendar leap/century dates, each of
    // the six output pointers null vs non-null (8 masks cover both sides of all bits), and
    // null vs non-null data. The old body's `tm_missing` (ds_secstotime returning 0) is
    // unreachable because ds_secstotime always returns its non-zero out pointer.
    #[test]
    fn tag_field_get_date_ymdhms_boundary() {
        const SECS: &[u64] = &[
            0,
            1,
            2,
            59,
            3600,
            86400,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0001,
            0x0000_0001_0000_0002,
            u64::MAX,
            0x8000_0000,
            0x7fff_ffff,
            790 * 86400,
            11017 * 86400,
            47541 * 86400,
            30 * 86400,
            366 * 86400,
            365 * 86400,
        ];
        const MASKS: &[u32] = &[0x3f, 0x00, 0x3e, 0x1f, 0x2a, 0x15, 0x07, 0x38];
        const CASES: u32 = 18 * 8;
        fakes::boundary_mapped(
            old_ymdhms,
            new_ymdhms,
            CASES,
            &|c, seed| {
                base(c, seed, 0x003e_dd70);
                write_tables(c);
                let case = seed % CASES;
                let si = case as usize % SECS.len();
                let mi = case as usize / SECS.len() % MASKS.len();
                reset_script(c, &[SECS[si]]);
                put_str(c, DATA_STR, b"x");
                for i in 0..6u32 {
                    c.bus.write32(OUT + 4 * i, 0x5959_5959);
                }
                let off = [0u32, 3600, 0xffff_ffff, 86400, 12345][(seed as usize / 3) % 5];
                let mask = MASKS[mi];
                c.g[A0][0] = if (seed / 3) % 3 == 0 { 0 } else { sx(DATA_STR) };
                c.g[A1][0] = if mask & 1 != 0 { sx(OUT) } else { 0 };
                c.g[A2][0] = if mask & 2 != 0 { sx(OUT + 4) } else { 0 };
                c.g[A3][0] = if mask & 4 != 0 { sx(OUT + 8) } else { 0 };
                c.g[T0][0] = if mask & 8 != 0 { sx(OUT + 12) } else { 0 };
                c.g[T1][0] = if mask & 16 != 0 { sx(OUT + 16) } else { 0 };
                c.g[T2][0] = if mask & 32 != 0 { sx(OUT + 20) } else { 0 };
                c.g[T3][0] = off as u64;
            },
            map_calendar,
            &[],
        );
    }

    // --- TagFieldGetPackedDateTime (old label TagFieldGetDatePacked). ---------------------------

    pair!(
        old_packed,
        new_packed,
        ssx3_ee::s14::f_003ede80__generated,
        a_tag_field_get_date_packed
    );

    // Branches: full-64 secs <2 and >=2 (including upper-word-only values), offsets,
    // calendar conversions, date/time output pointers null vs non-null (4 masks), null vs
    // non-null data. The `tm_missing` branch is unreachable (out pointer always non-zero).
    #[test]
    fn tag_field_get_date_packed_boundary() {
        const SECS: &[u64] = &[
            0,
            1,
            2,
            59,
            3600,
            86400,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0001,
            0x0000_0001_0000_0002,
            u64::MAX,
            0x8000_0000,
            0x7fff_ffff,
            790 * 86400,
            11017 * 86400,
            47541 * 86400,
            30 * 86400,
            366 * 86400,
            365 * 86400,
        ];
        const CASES: u32 = 18 * 4;
        fakes::boundary_mapped(
            old_packed,
            new_packed,
            CASES,
            &|c, seed| {
                base(c, seed, 0x003e_de80);
                write_tables(c);
                let case = seed % CASES;
                let si = case as usize % SECS.len();
                let mask = (case as usize / SECS.len()) as u32;
                reset_script(c, &[SECS[si]]);
                put_str(c, DATA_STR, b"x");
                c.bus.write32(OUT, 0x5959_5959);
                c.bus.write32(OUT + 4, 0x5959_5959);
                let off = [0u32, 3600, 0xffff_ffff, 86399][(seed as usize / 5) % 4];
                c.g[A0][0] = if seed % 5 == 0 { 0 } else { sx(DATA_STR) };
                c.g[A1][0] = if mask & 1 != 0 { sx(OUT) } else { 0 };
                c.g[A2][0] = if mask & 2 != 0 { sx(OUT + 4) } else { 0 };
                c.g[A3][0] = off as u64;
            },
            map_calendar,
            &[],
        );
    }

    // --- ds_secstotime. ------------------------------------------------------------------------

    pair!(
        old_secstotime,
        new_secstotime,
        ssx3_ee::s14::f_003eaeb8__generated,
        a_ds_secstotime
    );

    // Branches: year loop zero iterations (days 0), one/many year jumps, the yg==y bump
    // (365 days), y%4 non-leap, leap y%100 != 0 (1972), leap century y%400 == 0 (2000),
    // non-leap century (2100) and the max/negative-bit secs inputs; month loop zero/one/many
    // iterations; output prefilled so the untouched weekday word is checked. Event
    // back-edges not triggered.
    #[test]
    fn ds_secstotime_boundary() {
        const SECS: &[u32] = &[
            0,
            1,
            59,
            60,
            61,
            3599,
            3600,
            86399,
            86400,
            30 * 86400,
            365 * 86400,
            366 * 86400,
            10 * 365 * 86400 + 12345,
            0xffff_ffff,
            0x7fff_ffff,
            790 * 86400,
            11017 * 86400,
            47541 * 86400,
            49710 * 86400,
            0x8000_0000,
            0xffff_ff00,
            3600 + 59,
            2 * 86400 + 86400,
            100 * 365 * 86400,
        ];
        fakes::boundary_mapped(
            old_secstotime,
            new_secstotime,
            SECS.len() as u32 * 2,
            &|c, seed| {
                base(c, seed, 0x003e_aeb8);
                write_tables(c);
                let secs = SECS[seed as usize % SECS.len()];
                for i in 0..9u32 {
                    c.bus.write32(OUT + 4 * i, 0x5858_5858);
                }
                c.g[A0][0] = sx(OUT);
                c.g[A1][0] = sx(secs);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The same with an event due in one of the two loops, delivered there or, under the generated
    /// body, unwinding and coming back at the loop's head.
    #[test]
    fn ds_secstotime_events() {
        use crate::difftest::events::{driven, schedule, take_resumes};
        driven!(generated, ssx3_ee::s14::f_003eaeb8__generated);
        const DAY: u32 = 86400;
        const SECS: [u32; 13] = [
            0,
            59,
            3600,
            DAY,
            30 * DAY,
            365 * DAY,
            366 * DAY,
            10 * 365 * DAY + 12345,
            0xffff_ffff,
            0x7fff_ffff,
            // The first of March of 1972, 2000 (a leap year) and 2100 (none).
            790 * DAY,
            11017 * DAY,
            47541 * DAY,
        ];
        take_resumes();
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = crate::difftest::Rng(0xaeb8 ^ seed as u64);
            crate::difftest::scramble(c, &mut r);
            elf_image(c);
            for i in 0..9u32 {
                c.bus.write32(OUT + 4 * i, 0x5858_5858);
            }
            c.g[A0][0] = sx(OUT);
            c.g[A1][0] = sx(SECS[(seed % 13) as usize]);
            schedule(c, &mut r, seed, 0x003e_aeb8);
            if seed % 3 != 0 {
                c.next_event = c.cycles + [0, 60, 120, 400][(seed / 13 % 4) as usize];
            }
        };
        let all = |_: &mut Cpu, _: &[u64; 7]| fakes::Map::Keep;
        fakes::boundary_mapped(generated, a_ds_secstotime, 104, &setup, all, &[]);
        // The old side's resumes: a replay runs the typed side alone.
        if crate::difftest::vectors::replay() {
            return;
        }
        let heads: Vec<u32> = take_resumes().into_keys().collect();
        assert_eq!(heads, [0x003e_af30, 0x003e_b058], "resumed at");
    }

    #[test]
    fn binary_field_boundaries_and_polls() {
        let cases: &[(&[u8], &[u8], i64)] = &[
            (b"l*", b"1,2", 8),
            (b"ll", b"0,3", 8),
            (b"lll", b"0123,,4", 12),
            (b"#word=12ab", b"10", 13),
            (b"4sb", b"%41,B", 8),
            (b"2sb", b"BB,1", 8),
            (b"1sb", b"x,1", 8),
            (b"sb", b"a,1", 8),
            (b"sb", b",1", 8),
            (b"bb", b"1 2", 8),
            (b"bb", b"1,2", 8),
            (b"ll", b"123456789abc", 8),
            (b"4s4s", b"A,B", 8),
            (b"65534ab", b"11", -1),
            (b"l", b"", 4),
        ];
        fakes::boundary_mapped(
            old_binary,
            new_binary,
            cases.len() as u32,
            &|c, seed| {
                base(c, seed, 0x003e_d678);
                write_tables(c);
                let (fmt, data, len) = cases[seed as usize];
                put_str(c, FMT_STR, fmt);
                put_str(c, DATA_STR, data);
                if data.is_empty() {
                    put_str(c, 0, b"a");
                    put_str(c, EMPTY_NAME ^ 16, b"b");
                }
                c.bus.write8(HEX_DECODE_HI + u32::from(b'4'), 0x41);
                c.bus.write8(HEX_DECODE_LO + u32::from(b'2'), 0x12);
                for i in 0..32 {
                    c.bus.write32(BUF + i * 4, 0xfeed_cafe);
                }
                c.g[A0][0] = if data.is_empty() { 0 } else { sx(DATA_STR) };
                c.g[A1][0] = sx(BUF);
                c.g[A2][0] = len as u64;
                c.g[A3][0] = sx(FMT_STR);
                c.next_event = 0;
                c.hooks.event = |c| {
                    assert!(matches!(
                        c.pc,
                        0x003e_d6e8
                            | 0x003e_d708
                            | 0x003e_d738
                            | 0x003e_d7c0
                            | 0x003e_d880
                            | 0x003e_d8f8
                    ));
                    assert_eq!(c.g[SP][0], sx(crate::difftest::SP - 0x440));
                    let n = c.bus.read32(OUT);
                    assert!(n < 64);
                    c.bus.write32(OUT + 4 + n * 4, c.pc);
                    c.bus.write32(OUT, n + 1);
                    false
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn calendar_at_year_and_month_edges() {
        let days = [31, 365, 366, 731, 732, 1096, 1097, 1461, 31];
        fakes::boundary_mapped(
            old_secstotime,
            new_secstotime,
            days.len() as u32,
            &|c, seed| {
                base(c, seed, 0x003e_aeb8);
                write_tables(c);
                c.g[A0][0] = sx(OUT);
                if seed as usize == days.len() - 1 {
                    // A synthetic month length distinguishes word and halfword reads.
                    c.bus.write32(MONTH_DAYS + 0x30, 0x10001);
                }
                c.g[A1][0] = sx(days[seed as usize] * 86400);
                c.next_event = 0;
                c.hooks.event = |c| {
                    assert!(matches!(c.pc, 0x003e_af30 | 0x003e_b058));
                    let n = c.bus.read32(BUF);
                    assert!(n < 100);
                    c.bus.write32(BUF + 4 + n * 4, c.pc);
                    c.bus.write32(BUF, n + 1);
                    false
                };
            },
            fakes::kernel_map,
            &[],
        );
    }
}

#[cfg(test)]
#[test]
fn binary_words_matches_pointer() {
    use crate::difftest::{DATA, elf_image, fresh};
    let mut c = fresh();
    elf_image(&mut c);
    let out = DATA + 0x6c;
    let template = 0x004a_2f30;
    for bytes in [
        &b"7FFFFFFF80000000"[..],
        b"-a,,f",
        b"1,2",
        b"",
        b"123456789abcdef0",
        b"-",
        b"1\xff2,3",
    ] {
        for (i, byte) in bytes.iter().copied().chain([0]).enumerate() {
            c.sb(DATA + 3 + i as u32, byte.into());
        }
        for i in 0..16 {
            c.sb(out - 4 + i, 0xad);
        }
        let data = u64::from(DATA + 3);
        let words = binary_words::<2>(&mut c, data, template).unwrap();
        assert_eq!(text_words(&mut c, bytes, template), Some(words));
        assert_eq!(
            tag_field_get_binary(&mut c, data, out.into(), 8, template),
            8
        );
        assert_eq!([c.lw(out) as u32, c.lw(out + 4) as u32], words);
        assert_eq!(c.lw(out + 8) as u32, 0xadadadad);
    }
    let short = DATA + 0x84;
    assert_eq!(binary_words::<0>(&mut c, 0, template), Some([]));
    assert_eq!(binary_words::<2>(&mut c, 0, short.into()), None);
    // Empty template is the no-write case, distinct from an empty value.
    c.sw(out, 0xadadadad);
    assert_eq!(
        tag_field_get_binary(&mut c, 0, out.into(), 8, short.into()),
        0
    );
    assert_eq!(c.lw(out) as u32, 0xadadadad);
    c.sb(short, b'l'.into());
    c.sw(out + 4, 0xadadadad);
    assert_eq!(binary_words::<2>(&mut c, 0, short.into()), None);
    assert_eq!(
        tag_field_get_binary(&mut c, 0, out.into(), 8, short.into()),
        4
    );
    assert_eq!(c.lw(out + 4) as u32, 0xadadadad);
    assert_eq!(
        binary_words::<1>(&mut c, 0, short.into()),
        Some([c.lw(out) as u32])
    );
}
