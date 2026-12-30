//! `tags_3` (dirtysock, `src/dirtysock/tags.cpp`), native (`docs/plans/single-loop.md`, cluster
//! n21, list `list-n21-dirtysock-tags-3`): the tag-field text getters, the printf-style record
//! formatter and the `$`-hex decoder.
//!
//! The tag text/buffers stay in caller memory; the only guest state these bodies read besides
//! their arguments is the field divider byte at `gp+0x1980` (`TagFieldPrintf`) and the fixed
//! tag tables (`0x4961c0`/`0x4962c0` hex nibble tables, `0x4965e0` flag-bit table). Calls into
//! still register-level code stay `gcall` calls by address so the call logs match the old
//! bodies': `TagFieldGetDelim` and `TagFieldGetString` call `strlen` (0x00416810) on the default
//! string when measuring it with a null buffer; `TagFieldPrintf` calls the five `TagFieldSet*`
//! record writers (0x003ec180, 0x003ebe40, 0x003ebfc8, 0x003ebf28, 0x003ec7e0).
//!
//! `TagFieldPrintf` is a varargs formatter: its old frame spills the five vararg GPRs (`a3`,
//! `t0`..`t3`) as 8-byte slots and later reloads each slot's low word (`lw`); the typed body
//! takes those five words as a Rust array (the first five vararg slots). A format consuming a
//! sixth vararg is not representable without reading the caller's stack frame; that path halts
//! with a message instead (the game's formats use at most the five register slots).
//!
//! Return values that pass an argument through unchanged (`defval` when `data == 0`, and the
//! `strlen` answer) keep the old body's full 64-bit `v0`, not just its low word.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, event back-edge delivery (the structured loops keep `event_due` checks at the old
//! heads and charge no cycles, so the 60 Hz fixtures never trigger them), and stale argument
//! registers for callees that ignore them. Kernel services: none.

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp+0x1980`: `cDirtysock_tag_divider` (`D_004A4A70`, normally `'\n'`).
const FIELD_SEP_GP: u32 = 0x1980;
/// Empty field name (`D_004A4A90`) passed to the five `TagFieldSet*` writers.
const EMPTY_NAME: u32 = 0x004a_4a90;
/// Flag-letter -> bit table (`D_004965E0`, 256 words).
const FLAG_BIT_TABLE: u32 = 0x0049_65e0;
/// First / second hex-digit nibble tables (`D_004961C0`, `D_004962C0`, 256 bytes each).
const HEX_DECODE_HI: u32 = 0x0049_61c0;
const HEX_DECODE_LO: u32 = 0x0049_62c0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn lb(c: &mut Cpu, a: u32) -> i64 {
    c.lb(a) as i64
}

#[inline]
fn lbu(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

#[inline]
fn lbu8(c: &mut Cpu, a: u32) -> u8 {
    c.lbu(a) as u8
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn sx64(v: u32) -> u64 {
    sx(v)
}

/// Next vararg word of `TagFieldPrintf`; the old body's sixth slot is the caller's stack frame.
fn next_vararg(c: &mut Cpu, va: &[u32; 5], idx: &mut usize) -> R<u32> {
    if *idx >= va.len() {
        c.fatal(0x003e_cbd8, "TagFieldPrintf: more than five varargs");
        return Err(Unwound);
    }
    let v = va[*idx];
    *idx += 1;
    Ok(v)
}

// --- TagFieldPrintf (0x3ecbd8). ----------------------------------------------------------------

/// `int TagFieldPrintf(char* buf, int len, const char* fmt, ...)` (0x3ecbd8): format `fmt` into
/// `buf`, turning whitespace runs into the divider byte and `%s/%d/%a/%f/%e` into empty-name
/// `TagFieldSet*` record terms (dropping a preceding `=`); `%r` copies a raw string argument,
/// any other letter writes nothing. Stops when fewer than 2 bytes remain and NUL-terminates
/// while room remains; returns the number of bytes written.
pub fn tag_field_printf(c: &mut Cpu, buf: u32, len: i64, fmt: u32, va: [u32; 5]) -> R<u32> {
    let orig = len as u64;
    let mut s0 = buf;
    let mut s1 = len as u64;
    let mut s3 = fmt;
    let mut a1 = lbu(c, s3) as u64;
    s3 = s3.wrapping_add(1);
    if a1 != 0 && (s1 as i64) >= 2 {
        let mut va_idx = 0usize;
        loop {
            if a1 < 0x21 {
                // Whitespace: write the divider, then skip the control/space run.
                let sep = c.lbu((c.g[GP][0] as u32).wrapping_add(FIELD_SEP_GP));
                s1 = sx64((s1 as u32).wrapping_sub(1));
                c.sb(s0, sep);
                s0 = s0.wrapping_add(1);
                let first = lb(c, s3);
                if first == 0 {
                    a1 = lbu(c, s3) as u64;
                } else if first < 33 {
                    s3 = s3.wrapping_add(1);
                    loop {
                        let ch = lb(c, s3);
                        if ch == 0 {
                            a1 = lbu(c, s3) as u64;
                            break;
                        }
                        if ch < 33 {
                            s3 = s3.wrapping_add(1);
                            if event_due(c) {
                                deliver_event_here(c, 0x003e_cc80);
                            }
                            continue;
                        }
                        a1 = lbu(c, s3) as u64;
                        break;
                    }
                } else {
                    a1 = lbu(c, s3) as u64;
                }
            } else if a1 != b'%' as u64 {
                c.sb(s0, a1);
                s1 = sx64((s1 as u32).wrapping_sub(1));
                s0 = s0.wrapping_add(1);
                a1 = lbu(c, s3) as u64;
            } else {
                // '%' conversion, or a trailing '%' followed by NUL.
                if lb(c, s3) == 0 {
                    a1 = lbu(c, s3) as u64;
                } else {
                    a1 = lbu(c, s3) as u64;
                    let prev = lb(c, s0.wrapping_sub(1));
                    s3 = s3.wrapping_add(1);
                    if prev == b'=' as i64 {
                        s0 = s0.wrapping_sub(1);
                        s1 = sx64((s1 as u32).wrapping_add(1));
                    }
                    c.sb(s0, 0);
                    let mut n: i64 = 0;
                    match a1 as u8 {
                        b's' => {
                            let v = next_vararg(c, &va, &mut va_idx)?;
                            crate::tags_2::call_tag_field_set_string(
                                c, s0, s1 as u32, EMPTY_NAME, v,
                            )?;
                            n = c.g[V0][0] as i64;
                        }
                        b'd' => {
                            let v = next_vararg(c, &va, &mut va_idx)?;
                            crate::tags::call_tag_field_set_number(
                                c, s0, s1 as u32, EMPTY_NAME, v,
                            )?;
                            n = c.g[V0][0] as i64;
                        }
                        b'a' => {
                            let v = next_vararg(c, &va, &mut va_idx)?;
                            crate::tags::call_tag_field_set_address(
                                c, s0, s1 as u32, EMPTY_NAME, v,
                            )?;
                            n = c.g[V0][0] as i64;
                        }
                        b'f' => {
                            let v = next_vararg(c, &va, &mut va_idx)?;
                            crate::tags::call_tag_field_set_flags(c, s0, s1 as u32, EMPTY_NAME, v)?;
                            n = c.g[V0][0] as i64;
                        }
                        b'e' => {
                            let v = next_vararg(c, &va, &mut va_idx)?;
                            crate::tags_2::call_tag_field_set_date(
                                c, s0, s1 as u32, EMPTY_NAME, v,
                            )?;
                            n = c.g[V0][0] as i64;
                        }
                        b'r' => {
                            let mut p = next_vararg(c, &va, &mut va_idx)?;
                            loop {
                                let ch = lb(c, p);
                                let chb = lbu(c, p);
                                if ch == 0 {
                                    break;
                                }
                                if (s1 as i64) <= 0 {
                                    break;
                                }
                                c.sb(s0, chb as u64);
                                if event_due(c) {
                                    deliver_event_here(c, 0x003e_cdc0);
                                }
                                p = p.wrapping_add(1);
                                s0 = s0.wrapping_add(1);
                                s1 = sx64((s1 as u32).wrapping_sub(1));
                            }
                        }
                        _ => {}
                    }
                    if n <= 0 {
                        a1 = lbu(c, s3) as u64;
                    } else {
                        s1 = sx64((s1 as u32).wrapping_sub(n as u32));
                        s0 = s0.wrapping_add(n as u32);
                        a1 = lbu(c, s3) as u64;
                    }
                }
            }
            // Loop tail (0x3ecdf4): test NUL, advance fmt, stop when fewer than 2 bytes remain.
            let done = a1 == 0;
            s3 = s3.wrapping_add(1);
            if done {
                break;
            }
            if (s1 as i64) < 2 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_cc50);
            }
        }
    }
    if (s1 as i64) > 0 {
        c.sb(s0, 0);
    }
    Ok((orig as u32).wrapping_sub(s1 as u32))
}

// --- TagFieldGetNumber (0x3ecf30). -------------------------------------------------------------

/// `int TagFieldGetNumber(const char* data, int defval)` (0x3ecf30): parse a signed decimal
/// (one optional `+`/`-`, stops at the first non-digit, wrapping 32-bit accumulation); null
/// `data` returns `defval` whole.
pub fn tag_field_get_number(c: &mut Cpu, data: u32, defval: u64) -> u64 {
    if data == 0 {
        return defval;
    }
    let mut p = data;
    let mut sign: i64 = 1;
    let first = lb(c, p);
    if first == b'+' as i64 {
        p = p.wrapping_add(1);
    } else if first == b'-' as i64 {
        p = p.wrapping_add(1);
        sign = -1;
    }
    let mut acc: u32 = 0;
    let mut ch = lbu(c, p);
    let is_digit = |ch: u32| (ch.wrapping_sub(0x30) as i32 as i64 as u64) < 0xa;
    if is_digit(ch) {
        loop {
            let d = ch & 0xf;
            acc = acc.wrapping_mul(10);
            p = p.wrapping_add(1);
            ch = lbu(c, p);
            let more = is_digit(ch);
            acc = acc.wrapping_add(d);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_cf80);
            }
        }
    }
    let r = if sign < 0 { acc.wrapping_neg() } else { acc };
    sx64(r)
}

// --- TagFieldGetFlags (0x3ecfb0). --------------------------------------------------------------

/// `int TagFieldGetFlags(const char* data, int defval)` (0x3ecfb0): OR the flag-bit table words
/// of the characters of `data` up to the first character with a zero entry; null `data`
/// returns `defval` whole.
pub fn tag_field_get_flags(c: &mut Cpu, data: u32, defval: u64) -> u64 {
    if data == 0 {
        return defval;
    }
    let mut p = data;
    let mut flags: u32 = 0;
    loop {
        let ch = lb(c, p) as i32;
        let off = (ch as u32).wrapping_shl(2);
        let bit = rd32(c, FLAG_BIT_TABLE.wrapping_add(off));
        if bit == 0 {
            return sx64(flags);
        }
        flags |= bit;
        if event_due(c) {
            deliver_event_here(c, 0x003e_cfd0);
        }
        p = p.wrapping_add(1);
    }
}

// --- TagFieldGetAddress (0x3ecff8). ------------------------------------------------------------

/// `unsigned TagFieldGetAddress(const char* data, unsigned defval)` (0x3ecff8): parse a dotted
/// decimal address (`addr = (addr & ~0xff) | ((addr & 0xff) * 10 + digit)`, `.` shifts left 8,
/// anything else stops); null `data` returns `defval` whole.
pub fn tag_field_get_address(c: &mut Cpu, data: u32, defval: u64) -> u64 {
    if data == 0 {
        return defval;
    }
    let mut p = data;
    let mut addr: u32 = 0;
    loop {
        let ch = lbu(c, p);
        let is_digit = (ch.wrapping_sub(0x30) as i32 as i64 as u64) < 0xa;
        if is_digit {
            let scaled = (addr & 0xff).wrapping_mul(10);
            let next = scaled.wrapping_add(ch & 0xf);
            addr = (addr & 0xffff_ff00) | next;
            if event_due(c) {
                deliver_event_here(c, 0x003e_d020);
            }
            p = p.wrapping_add(1);
        } else {
            let signed = ch as u8 as i8 as i64;
            if signed != b'.' as i64 {
                return sx64(addr);
            }
            addr = addr.wrapping_shl(8);
            if event_due(c) {
                deliver_event_here(c, 0x003e_d020);
            }
            p = p.wrapping_add(1);
        }
    }
}

// --- TagFieldGetToken (0x3ed070). --------------------------------------------------------------

/// `int TagFieldGetToken(const char* data, int defval)` (0x3ed070): read up to four characters
/// (bytes 33..126) into a FourCC starting from four spaces (0x20202020); empty, control-start,
/// high-byte-start or `data == 0` returns `defval` whole.
pub fn tag_field_get_token(c: &mut Cpu, data: u32, defval: u64) -> u64 {
    read_token(c, data, defval, guest_byte)
}

/// [`tag_field_get_token`] of the value at `at` in an owned text.
pub(crate) fn token_in_text(c: &mut Cpu, text: &[u8], at: usize) -> u64 {
    read_token(c, at as u32 + 1, 0, text_byte(text))
}

fn read_token(c: &mut Cpu, data: u32, defval: u64, load: impl Fn(&mut Cpu, u32) -> u8) -> u64 {
    if data == 0 {
        return defval;
    }
    let first_signed = i64::from(load(c, data) as i8);
    if first_signed < 33 {
        return defval;
    }
    let first = u32::from(load(c, data));
    if first_signed >= 127 {
        return defval;
    }
    let mut tok: u32 = 0x2020_2020;
    let mut p = data;
    let mut cur: u32 = first;
    loop {
        tok = tok.wrapping_shl(8);
        let sign_byte = ((cur as u8 as i8) as i32) as u32;
        tok |= sign_byte;
        p = p.wrapping_add(1);
        if (0x20ff_fffeu32 as i64) < (tok as i32 as i64) {
            return sx64(tok);
        }
        let ch = i64::from(load(c, p) as i8);
        if ch < 33 {
            return sx64(tok);
        }
        let next = u32::from(load(c, p));
        if ch >= 127 {
            return sx64(tok);
        }
        cur = next;
        if event_due(c) {
            deliver_event_here(c, 0x003e_d0b0);
        }
    }
}

// --- TagFieldGetDelim (0x3ed0f8). --------------------------------------------------------------

/// `int TagFieldGetDelim(const char* pData, char* pBuffer, int iLength, const char* pDefval,
/// int iIndex, int iDelim)` (0x3ed0f8): `TagFieldGetString` with `iIndex` delimiter-separated
/// fields skipped first (`iDelim`), quote-aware, with `%xx` decoding and `%%` -> `%` in the copy
/// path; measures when `pBuffer == 0`, falls back to `pDefval` when the item is missing. Returns
/// the character count, -1 when missing without a default or `iLength <= 0` on a copy; the
/// `strlen` measurement answer keeps its full 64-bit register.
pub fn tag_field_get_delim(
    c: &mut Cpu,
    data: u32,
    buf: u32,
    len: i64,
    dflt: u32,
    index: i64,
    delim: i64,
) -> R<u64> {
    let mut a0 = data;
    let mut quote: u32 = 0;
    if a0 != 0 {
        let first = lb(c, a0);
        if first == b'"' as i64 {
            quote = lbu(c, a0);
            a0 = a0.wrapping_add(1);
        } else if first == b'\'' as i64 {
            quote = lbu(c, a0);
            a0 = a0.wrapping_add(1);
        } else {
            quote = 0;
        }
        // Skip `index` delimiter-separated fields.
        let mut idx = index;
        if idx > 0 {
            let mut cur = lb(c, a0);
            loop {
                loop {
                    if cur == quote as i64 || cur < 32 || cur == delim {
                        break;
                    }
                    a0 = a0.wrapping_add(1);
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_d148);
                    }
                    cur = lb(c, a0);
                }
                let v0 = lb(c, a0);
                a0 = a0.wrapping_add(1);
                if v0 != delim {
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_d12c);
                    }
                    a0 = 0;
                    break;
                }
                idx = sx64((idx as u32).wrapping_sub(1)) as i64;
                if idx > 0 {
                    cur = lb(c, a0);
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_d14c);
                    }
                    continue;
                }
                break;
            }
        }
    }
    if a0 == 0 {
        if dflt == 0 {
            return Ok(sx64(0xffff_ffff));
        }
        if buf == 0 {
            ssx3_game_lib::memory::call_strlen_a(c, dflt)?;
            return Ok(c.g[V0][0]);
        }
        let mut t0: u64 = 1;
        let mut t2 = buf;
        let mut d = dflt;
        loop {
            if (t0 as i64) >= len {
                c.sb(t2, 0);
                return Ok(sx64((t0 as u32).wrapping_sub(1)));
            }
            let ch = lb(c, d);
            let byte = lbu(c, d);
            if ch == 0 {
                c.sb(t2, 0);
                return Ok(sx64((t0 as u32).wrapping_sub(1)));
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_d1a8);
            }
            c.sb(t2, byte as u64);
            t0 = sx64((t0 as u32).wrapping_add(1));
            d = d.wrapping_add(1);
            t2 = t2.wrapping_add(1);
        }
    }
    let mut a3 = a0;
    if buf == 0 {
        // Measure: count decoded characters without writing.
        let mut v1 = lbu(c, a3);
        let v = v1 & 0xff;
        let mut t0: u64 = 0;
        if v == quote || v < 0x20 || v as i64 == delim {
            return Ok(sx64(t0 as u32));
        }
        loop {
            if v1 != b'%' as u32 {
                a3 = a3.wrapping_add(1);
            } else {
                let b1 = lbu(c, a3.wrapping_add(1));
                if b1 < 0x20 {
                    a3 = a3.wrapping_add(1);
                } else {
                    let b2 = lbu(c, a3.wrapping_add(2));
                    if b2 >= 0x20 {
                        a3 = a3.wrapping_add(2);
                    }
                    a3 = a3.wrapping_add(1);
                }
            }
            v1 = lbu(c, a3);
            let vv = v1 & 0xff;
            t0 = sx64((t0 as u32).wrapping_add(1));
            if vv == quote {
                return Ok(sx64(t0 as u32));
            }
            if vv < 0x20 {
                return Ok(sx64(t0 as u32));
            }
            if vv as i64 == delim {
                return Ok(sx64(t0 as u32));
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_d210);
            }
        }
    }
    // Copy path.
    if len <= 0 {
        return Ok(sx64(0xffff_ffff));
    }
    let mut t0: u64 = 1;
    let mut t2 = buf;
    if (t0 as i64) >= len {
        c.sb(t2, 0);
        return Ok(sx64((t0 as u32).wrapping_sub(1)));
    }
    let first = lbu(c, a3);
    let first_v = first & 0xff;
    if first_v == quote || first_v < 0x20 || first_v as i64 == delim {
        c.sb(t2, 0);
        return Ok(sx64((t0 as u32).wrapping_sub(1)));
    }
    let mut v1 = first_v;
    loop {
        let v0: u32;
        if v1 != b'%' as u32 {
            v0 = lbu(c, a3);
            t0 = sx64((t0 as u32).wrapping_add(1));
            a3 = a3.wrapping_add(1);
        } else {
            let b1 = lbu(c, a3.wrapping_add(1));
            if b1 != b'%' as u32 {
                if b1 < 0x20 {
                    v0 = lbu(c, a3);
                    t0 = sx64((t0 as u32).wrapping_add(1));
                    a3 = a3.wrapping_add(1);
                } else {
                    let b2 = lbu(c, a3.wrapping_add(2));
                    if b2 < 0x20 {
                        v0 = lbu(c, a3);
                        t0 = sx64((t0 as u32).wrapping_add(1));
                        a3 = a3.wrapping_add(1);
                    } else {
                        let hi = lbu8(c, HEX_DECODE_HI.wrapping_add(b1)) as u32;
                        let lo = lbu8(c, HEX_DECODE_LO.wrapping_add(b2)) as u32;
                        v0 = hi | lo;
                        t0 = sx64((t0 as u32).wrapping_add(1));
                        a3 = a3.wrapping_add(3);
                    }
                }
            } else {
                v0 = b1;
                a3 = a3.wrapping_add(2);
                t0 = sx64((t0 as u32).wrapping_add(1));
            }
        }
        c.sb(t2, v0 as u64);
        t2 = t2.wrapping_add(1);
        if (t0 as i64) >= len {
            c.sb(t2, 0);
            return Ok(sx64((t0 as u32).wrapping_sub(1)));
        }
        let ch = lbu(c, a3);
        let v = ch & 0xff;
        if v == quote || v < 0x20 || v as i64 == delim {
            c.sb(t2, 0);
            return Ok(sx64((t0 as u32).wrapping_sub(1)));
        }
        v1 = v;
        if event_due(c) {
            deliver_event_here(c, 0x003e_d2c0);
        }
    }
}

// --- TagFieldGetString (0x3ed378). ------------------------------------------------------------

/// `int TagFieldGetString(const char* pData, char* pBuffer, int iLength, const char* pDefval)`
/// (0x3ed378): copy a quoted or bare field value into `pBuffer` with `%xx`/`%%` decoding, or the
/// default string when `pData == 0`; with a null buffer only measure the decoded length. Returns
/// -1 when there is no data and no default or on a copy with `iLength <= 0`; the `strlen`
/// measurement answer keeps its full 64-bit register.
pub fn tag_field_get_string(c: &mut Cpu, data: u32, buf: u32, len: i64, dflt: u32) -> R<u64> {
    read_string(
        c,
        data,
        len,
        dflt,
        buf == 0,
        guest_byte,
        |c, offset, byte| {
            c.sb(buf.wrapping_add(offset), byte);
        },
    )
}

/// Decoded field bytes, including the final NUL when one was written. Empty
/// output distinguishes a missing field without a default from an empty string.
pub struct FieldString {
    pub bytes: Vec<u8>,
    pub used_default: bool,
    pub result: u64,
}

impl FieldString {
    /// The text up to its first NUL, which is where a C reader stops: `%00` decodes to one.
    pub fn text(&self) -> &[u8] {
        let end = self.bytes.iter().position(|&byte| byte == 0);
        &self.bytes[..end.unwrap_or(self.bytes.len())]
    }
}

/// Copy a string value under the same length and default rules as TagFieldGetString.
pub fn string_value(c: &mut Cpu, data: u32, len: i64, dflt: u32) -> FieldString {
    copied_string(c, data, len, dflt, guest_byte)
}

/// [`string_value`] of the value at `at` in an owned text.
pub(crate) fn string_in_text(c: &mut Cpu, text: &[u8], at: usize, len: i64) -> FieldString {
    // A null pointer means a missing field, so offsets count from 1.
    copied_string(c, at as u32 + 1, len, 0, text_byte(text))
}

fn copied_string(
    c: &mut Cpu,
    data: u32,
    len: i64,
    dflt: u32,
    load: impl Fn(&mut Cpu, u32) -> u8,
) -> FieldString {
    let mut bytes = Vec::new();
    let result = read_string(c, data, len, dflt, false, load, |_, _, byte| {
        bytes.push(byte as u8)
    })
    .expect("only the measurement path calls strlen");
    FieldString {
        bytes,
        used_default: data == 0 && dflt != 0,
        result,
    }
}

fn guest_byte(c: &mut Cpu, at: u32) -> u8 {
    c.lbu(at) as u8
}

/// The bytes of `text` at offsets that count from 1, then NULs.
fn text_byte(text: &[u8]) -> impl Fn(&mut Cpu, u32) -> u8 + '_ {
    move |_, at| text.get(at as usize - 1).copied().unwrap_or(0)
}

fn read_string(
    c: &mut Cpu,
    data: u32,
    len: i64,
    dflt: u32,
    measure: bool,
    load: impl Fn(&mut Cpu, u32) -> u8,
    mut write: impl FnMut(&mut Cpu, u32, u64),
) -> R<u64> {
    if data == 0 {
        if dflt == 0 {
            return Ok(sx64(0xffff_ffff));
        }
        if measure {
            ssx3_game_lib::memory::call_strlen_a(c, dflt)?;
            return Ok(c.g[V0][0]);
        }
        let mut t0: u64 = 1;
        let mut t2 = 0u32;
        let mut d = dflt;
        loop {
            if (t0 as i64) >= len {
                write(c, t2, 0);
                return Ok(sx64((t0 as u32).wrapping_sub(1)));
            }
            let ch = lb(c, d);
            let byte = lbu(c, d);
            if ch == 0 {
                write(c, t2, 0);
                return Ok(sx64((t0 as u32).wrapping_sub(1)));
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_d3b0);
            }
            write(c, t2, byte as u64);
            t0 = sx64((t0 as u32).wrapping_add(1));
            d = d.wrapping_add(1);
            t2 = t2.wrapping_add(1);
        }
    }
    let mut a3 = data;
    let first = i64::from(load(c, a3) as i8);
    let quote: u32;
    if first == b'"' as i64 {
        quote = u32::from(load(c, a3));
        a3 = a3.wrapping_add(1);
    } else if first == b'\'' as i64 {
        quote = u32::from(load(c, a3));
        a3 = a3.wrapping_add(1);
    } else {
        quote = 0;
    }
    if !measure {
        // Copy path.
        if len <= 0 {
            return Ok(sx64(0xffff_ffff));
        }
        let mut t0: u64 = 1;
        let mut t2 = 0u32;
        if (t0 as i64) >= len {
            write(c, t2, 0);
            return Ok(sx64((t0 as u32).wrapping_sub(1)));
        }
        let first_ch = u32::from(load(c, a3));
        let first_v = first_ch & 0xff;
        if first_v == quote || first_v < 0x20 {
            write(c, t2, 0);
            return Ok(sx64((t0 as u32).wrapping_sub(1)));
        }
        let mut v1 = first_v;
        loop {
            let v0: u32;
            if v1 != b'%' as u32 {
                v0 = u32::from(load(c, a3));
                t0 = sx64((t0 as u32).wrapping_add(1));
                a3 = a3.wrapping_add(1);
            } else {
                let b1 = u32::from(load(c, a3.wrapping_add(1)));
                if b1 != b'%' as u32 {
                    if b1 < 0x20 {
                        v0 = u32::from(load(c, a3));
                        t0 = sx64((t0 as u32).wrapping_add(1));
                        a3 = a3.wrapping_add(1);
                    } else {
                        let b2 = u32::from(load(c, a3.wrapping_add(2)));
                        if b2 < 0x20 {
                            v0 = u32::from(load(c, a3));
                            t0 = sx64((t0 as u32).wrapping_add(1));
                            a3 = a3.wrapping_add(1);
                        } else {
                            let hi = lbu8(c, HEX_DECODE_HI.wrapping_add(b1)) as u32;
                            let lo = lbu8(c, HEX_DECODE_LO.wrapping_add(b2)) as u32;
                            v0 = hi | lo;
                            t0 = sx64((t0 as u32).wrapping_add(1));
                            a3 = a3.wrapping_add(3);
                        }
                    }
                } else {
                    v0 = b1;
                    a3 = a3.wrapping_add(2);
                    t0 = sx64((t0 as u32).wrapping_add(1));
                }
            }
            write(c, t2, v0 as u64);
            t2 = t2.wrapping_add(1);
            if (t0 as i64) >= len {
                write(c, t2, 0);
                return Ok(sx64((t0 as u32).wrapping_sub(1)));
            }
            let ch = u32::from(load(c, a3));
            let v = ch & 0xff;
            if v == quote || v < 0x20 {
                write(c, t2, 0);
                return Ok(sx64((t0 as u32).wrapping_sub(1)));
            }
            v1 = v;
            if event_due(c) {
                deliver_event_here(c, 0x003e_d4c8);
            }
        }
    }
    // Measure path (null buffer): no length check.
    let mut v1 = lbu(c, a3);
    let v = v1 & 0xff;
    let mut t1: u64 = 0;
    if v == quote || v < 0x20 {
        return Ok(sx64(t1 as u32));
    }
    loop {
        if v1 != b'%' as u32 {
            a3 = a3.wrapping_add(1);
        } else {
            let b1 = lbu(c, a3.wrapping_add(1));
            if b1 < 0x20 {
                a3 = a3.wrapping_add(1);
            } else {
                let b2 = lbu(c, a3.wrapping_add(2));
                if b2 >= 0x20 {
                    a3 = a3.wrapping_add(2);
                }
                a3 = a3.wrapping_add(1);
            }
        }
        v1 = lbu(c, a3);
        let vv = v1 & 0xff;
        t1 = sx64((t1 as u32).wrapping_add(1));
        if vv == quote {
            return Ok(sx64(t1 as u32));
        }
        if vv < 0x20 {
            return Ok(sx64(t1 as u32));
        }
        if event_due(c) {
            deliver_event_here(c, 0x003e_d428);
        }
    }
}

// --- TagFieldDecodeHex (0x3ed578). ------------------------------------------------------------

/// `int TagFieldDecodeHex(const char* data, char* buffer, int len)` (0x3ed578): decode the
/// `$`-prefixed hex pairs into `buffer` (at most `len` bytes) or, with a null buffer, count the
/// available pairs; -1 when `data == 0`, it does not start with `$`, or `len <= 0` on a copy.
pub fn tag_field_decode_hex(c: &mut Cpu, data: u32, buf: u32, len: i64) -> u64 {
    if data == 0 {
        return sx64(0xffff_ffff);
    }
    if lb(c, data) != b'$' as i64 {
        return sx64(0xffff_ffff);
    }
    if buf == 0 {
        let mut p = data.wrapping_add(1);
        let mut count: u64 = 0;
        let mut b0 = lbu(c, p);
        loop {
            if b0 < 0x30 {
                return sx64(count as u32);
            }
            let b1 = lbu(c, p.wrapping_add(1));
            p = p.wrapping_add(2);
            if b1 < 0x30 {
                return sx64(count as u32);
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_d5b0);
            }
            count = sx64((count as u32).wrapping_add(1));
            b0 = lbu(c, p);
        }
    }
    if len <= 0 {
        if event_due(c) {
            deliver_event_here(c, 0x003e_d594);
        }
        return sx64(0xffff_ffff);
    }
    let mut p = data.wrapping_add(1);
    let mut count: u64 = 0;
    if lbu(c, p) < 0x30 {
        return sx64(0);
    }
    if lbu(c, p.wrapping_add(1)) < 0x30 {
        return sx64(0);
    }
    loop {
        let ch0 = lbu(c, p);
        let ch1 = lbu(c, p.wrapping_add(1));
        let hi = lbu8(c, HEX_DECODE_HI.wrapping_add(ch0));
        let lo = lbu8(c, HEX_DECODE_LO.wrapping_add(ch1));
        c.sb(buf.wrapping_add(count as u32), (hi | lo) as u64);
        count = sx64((count as u32).wrapping_add(1));
        p = p.wrapping_add(2);
        if (count as i64) >= len {
            return sx64(count as u32);
        }
        if lbu(c, p) < 0x30 {
            return sx64(count as u32);
        }
        if lbu(c, p.wrapping_add(1)) < 0x30 {
            return sx64(count as u32);
        }
        if event_due(c) {
            deliver_event_here(c, 0x003e_d620);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_tag_field_get_number(c: &mut Cpu) {
    adapt(c, e_tag_field_get_number)
}

fn e_tag_field_get_number(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_get_number(c, a.w(0), a.d(1))))
}

fn a_tag_field_get_flags(c: &mut Cpu) {
    adapt(c, e_tag_field_get_flags)
}

fn e_tag_field_get_flags(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_get_flags(c, a.w(0), a.d(1))))
}

fn a_tag_field_get_address(c: &mut Cpu) {
    adapt(c, e_tag_field_get_address)
}

fn e_tag_field_get_address(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_get_address(c, a.w(0), a.d(1))))
}

fn a_tag_field_get_token(c: &mut Cpu) {
    adapt(c, e_tag_field_get_token)
}

fn e_tag_field_get_token(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_get_token(c, a.w(0), a.d(1))))
}

fn a_tag_field_printf(c: &mut Cpu) {
    adapt(c, e_tag_field_printf)
}

fn e_tag_field_printf(c: &mut Cpu, a: &Args) -> Done {
    let va = [a.w(3), a.w(4), a.w(5), a.w(6), a.w(7)];
    Ok(Out::word(tag_field_printf(
        c,
        a.w(0),
        a.d(1) as i64,
        a.w(2),
        va,
    )?))
}

fn a_tag_field_get_delim(c: &mut Cpu) {
    adapt(c, e_tag_field_get_delim)
}

fn e_tag_field_get_delim(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_get_delim(
        c,
        a.w(0),
        a.w(1),
        a.d(2) as i64,
        a.w(3),
        a.d(4) as i64,
        a.d(5) as i64,
    )?))
}

fn a_tag_field_get_string(c: &mut Cpu) {
    adapt(c, e_tag_field_get_string)
}

fn e_tag_field_get_string(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_get_string(
        c,
        a.w(0),
        a.w(1),
        a.d(2) as i64,
        a.w(3),
    )?))
}

fn a_tag_field_decode_hex(c: &mut Cpu) {
    adapt(c, e_tag_field_decode_hex)
}

fn e_tag_field_decode_hex(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_decode_hex(
        c,
        a.w(0),
        a.w(1),
        a.d(2) as i64,
    )))
}

/// The replacements of this unit: (address, adapter, name).
/// TagFieldGetNumber called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tag_field_get_number(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ecf30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tag_field_get_number)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let v = tag_field_get_number(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, Ok(v));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_cbd8, a_tag_field_printf, "TagFieldPrintf"),
    (0x003e_cf30, a_tag_field_get_number, "TagFieldGetNumber"),
    (0x003e_cfb0, a_tag_field_get_flags, "TagFieldGetFlags"),
    (0x003e_cff8, a_tag_field_get_address, "TagFieldGetAddress"),
    (0x003e_d070, a_tag_field_get_token, "TagFieldGetToken"),
    (0x003e_d0f8, a_tag_field_get_delim, "TagFieldGetDelim"),
    (0x003e_d378, a_tag_field_get_string, "TagFieldGetString"),
    (0x003e_d578, a_tag_field_decode_hex, "TagFieldDecodeHex"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tags_3`).
    const GATE: u32 = DATA + 0x2940;
    const MAGIC: u32 = 0x5e21_0025;

    const RESULT: u32 = DATA + 0x10000;
    const COUNTER: u32 = DATA + 0x10008;
    const SCRIPT: u32 = DATA + 0x10040;
    const FMT: u32 = DATA + 0x11000;
    const STRG: u32 = DATA + 0x11180;
    const RAW: u32 = DATA + 0x11200;
    const INPUT: u32 = DATA + 0x11400;
    const DFLT: u32 = DATA + 0x11500;
    const BUF: u32 = DATA + 0x12000;

    fn put_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), b);
        }
    }

    fn put_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
        put_bytes(c, at, bytes);
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

    fn fill_byte(c: &mut Cpu, at: u32, len: u32, v: u8) {
        for i in 0..len {
            c.bus.write8(at.wrapping_add(i), v);
        }
    }

    fn seed_hex_tables(c: &mut Cpu) {
        for i in 0..256u32 {
            let nib = (i as u8 as char).to_digit(16).unwrap_or(0) as u8;
            c.bus.write8(HEX_DECODE_HI.wrapping_add(i), nib << 4);
            c.bus.write8(HEX_DECODE_LO.wrapping_add(i), nib);
        }
    }

    fn seed_flag_table(c: &mut Cpu) {
        for i in 0..256u32 {
            let ch = i as u8;
            let v: u32 = match ch {
                b'0'..=b'3' => 1u32 << (27 + (ch - b'0') as u32),
                b'@' | b'`' => 1,
                b'A'..=b'Z' => 1u32 << (1 + (ch - b'A') as u32),
                b'a'..=b'z' => 1u32 << (1 + (ch - b'a') as u32),
                _ => 0,
            };
            c.bus.write32(FLAG_BIT_TABLE.wrapping_add(4 * i), v);
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
    }

    fn prepare_calls(c: &mut Cpu, seed: u32, entry: u32) {
        base(c, seed, entry);
        c.bus.write32(COUNTER, 0);
        for i in 0..8u32 {
            let v = match (i + seed / 3) % 5 {
                0 => 0u32,
                1 => 2,
                2 => 0xffff_ffff,
                3 => 4,
                _ => 0x100,
            };
            c.bus.write32(SCRIPT.wrapping_add(4 * i), v);
        }
    }

    fn next_script(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n.wrapping_add(1));
        c.bus.read32(SCRIPT.wrapping_add(4 * (n % 8)))
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let v = next_script(c);
                    c.g[V0][0] = sx(v);
                    c.pc = c.g[RA][0] as u32;
                }
            )*
            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_tag_strlen s15 OVERRIDE_00416810 f_00416810__generated;
        fake_tag_set_string s14 OVERRIDE_003EC180 f_003ec180__generated;
        fake_tag_set_number s14 OVERRIDE_003EBE40 f_003ebe40__generated;
        fake_tag_set_address s14 OVERRIDE_003EBFC8 f_003ebfc8__generated;
        fake_tag_set_flags s14 OVERRIDE_003EBF28 f_003ebf28__generated;
        fake_tag_set_date s14 OVERRIDE_003EC7E0 f_003ec7e0__generated;
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    v0_pair!(new_printf, a_tag_field_printf);
    v0_pair!(new_get_number, a_tag_field_get_number);
    v0_pair!(new_get_flags, a_tag_field_get_flags);
    v0_pair!(new_get_address, a_tag_field_get_address);
    v0_pair!(new_get_token, a_tag_field_get_token);
    v0_pair!(new_get_delim, a_tag_field_get_delim);
    v0_pair!(new_get_string, a_tag_field_get_string);
    v0_pair!(new_decode_hex, a_tag_field_decode_hex);

    // --- TagFieldPrintf (0x3ecbd8). -----------------------------------------------------------
    // Branches: empty format (first byte 0); lengths 0/1 (skip), 2, 6, 0x21, 0x22 and -1
    // (signed full-register compare); whitespace single/run/only/run-to-NUL/run-to-'>'-char;
    // plain characters; '%' at end; unknown conversion; '%' drop of a preceding '=' (written in
    // the format and read from buf[-1] at the buffer start, both '='/non-'=' cases); all five
    // conversions ('s','d','a','f','e') and raw '%r' (NUL break, S1<=0 limit break, empty); fake
    // answers <=0 and >0 (including one larger than the remaining length); final NUL only when
    // room remains. Unreached on purpose: a sixth vararg (the old body would read the caller's
    // stack).

    #[test]
    fn tag_field_printf_boundary() {
        const SEEDS: u32 = 18 * 7;
        assert_eq!(SEEDS, 126, "format x length");
        fakes::boundary(new_printf, SEEDS, &|c, seed| {
            prepare_calls(c, seed, 0x003e_cbd8);
            c.bus.write8(GAME_GP.wrapping_add(FIELD_SEP_GP), b'\n');
            let fmts: &[&[u8]] = &[
                b"",
                b"abc",
                b"a ",
                b"a  b",
                b"   ",
                b"%s",
                b"a=%s",
                b"%s=%d",
                b"%a%f%e",
                b"%r",
                b"a%r",
                b"%x",
                b"a%",
                b"a !b",
                b"%sx",
                b"%d",
                b"a=b %s",
                b"%d%s%a%f%e",
            ];
            let f = (seed % 18) as usize;
            put_cstr(c, FMT, fmts[f]);
            let lens: [u32; 7] = [0, 1, 2, 6, 0x21, 0x22, 0xffff_ffff];
            let len_bits = lens[((seed / 18) % 7) as usize];
            c.g[A0][0] = sx(BUF);
            c.g[A1][0] = sx(len_bits);
            c.g[A2][0] = sx(FMT);
            fill_byte(c, BUF, 0x200, b'Z');
            c.bus
                .write8(BUF.wrapping_sub(1), if seed % 2 == 0 { b'=' } else { b'x' });
            let raw_len = [0usize, 1, 3, 30, 64][((seed / 2) % 5) as usize];
            put_bytes(c, RAW, &vec![b'R'; raw_len]);
            c.bus.write8(RAW.wrapping_add(raw_len as u32), 0);
            put_cstr(c, STRG, b"str");
            let mut va: [u32; 5] = [0; 5];
            match f {
                5 | 6 => va[0] = STRG,
                7 => {
                    va[0] = STRG;
                    va[1] = seed.wrapping_mul(7);
                }
                8 => {
                    va[0] = seed;
                    va[1] = 0x1234;
                    va[2] = 0x5678;
                }
                9 | 10 => va[0] = RAW,
                14 => va[0] = STRG,
                15 => va[0] = seed,
                16 => va[0] = STRG,
                17 => {
                    va[0] = seed;
                    va[1] = STRG;
                    va[2] = 0x11;
                    va[3] = 0x22;
                    va[4] = 0x33;
                }
                _ => {
                    for i in 0..5 {
                        va[i] = seed.wrapping_add(i as u32);
                    }
                }
            }
            c.g[A3][0] = sx(va[0]);
            c.g[T0][0] = sx(va[1]);
            c.g[T1][0] = sx(va[2]);
            c.g[T2][0] = sx(va[3]);
            c.g[T3][0] = sx(va[4]);
            arm(c);
        });
    }

    // --- Leaf getters. ------------------------------------------------------------------------

    // Branches: null data (defval returned whole, including a noncanonical high word); optional
    // '+'/'-' sign; digit loop (single/many digits, wrapping overflow, long string, event-free);
    // no-sign non-digit start; empty string; trailing non-digit; sign only.

    #[test]
    fn tag_field_get_number_boundary() {
        const SEEDS: u32 = 24;
        let texts: &[&[u8]] = &[
            b"123",
            b"-45",
            b"+7",
            b"",
            b"abc",
            b"0x10",
            b"-0",
            b"+",
            b"-",
            b"2147483648",
            b"-2147483648",
            b"99999999999999999999999",
            b" 12",
            b"--5",
        ];
        fakes::boundary_mapped(
            new_get_number,
            SEEDS,
            &|c, seed| {
                base(c, seed, 0x003e_cf30);
                let defval: u64 = match seed % 4 {
                    0 => sx(0x1234_5678),
                    1 => sx(0xffff_ffff),
                    2 => 0x0000_0001_8000_0005,
                    _ => 0,
                };
                c.g[A1][0] = defval;
                if seed % 6 == 0 {
                    c.g[A0][0] = 0;
                } else {
                    put_cstr(c, INPUT, texts[(seed % texts.len() as u32) as usize]);
                    c.g[A0][0] = sx(INPUT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: null data (defval whole, noncanonical included); empty string (0, not defval);
    // table nonzero/zero termination; upper/lower case flag letters, '@'/'`', digits '0'..'3';
    // terminator space/NUL/unknown; signed high byte (negative table index).

    #[test]
    fn tag_field_get_flags_boundary() {
        const SEEDS: u32 = 24;
        let texts: &[&[u8]] = &[
            b"", b"A", b"AZ0", b"abcxyz", b"@`", b"A B", b"?A", b"A1z", b"0", b"A\x00B", b"Z",
            b"A\xffZ", b"\x80", b"3A",
        ];
        fakes::boundary_mapped(
            new_get_flags,
            SEEDS,
            &|c, seed| {
                base(c, seed, 0x003e_cfb0);
                seed_flag_table(c);
                let defval: u64 = match seed % 4 {
                    0 => sx(0x00ff_00ff),
                    1 => sx(0xffff_ffff),
                    2 => 0x0000_0002_1357_9bdf,
                    _ => 0,
                };
                c.g[A1][0] = defval;
                if seed % 5 == 0 {
                    c.g[A0][0] = 0;
                } else {
                    put_cstr(c, INPUT, texts[(seed % texts.len() as u32) as usize]);
                    c.g[A0][0] = sx(INPUT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: null data (defval whole); digits accumulating/shifting on '.', stop on other
    // byte (letter/space/end), empty, leading/trailing/double dots, octet overflow, 5th octet.

    #[test]
    fn tag_field_get_address_boundary() {
        const SEEDS: u32 = 24;
        let texts: &[&[u8]] = &[
            b"1.2.3.4",
            b"10.0.0.1",
            b"255.255.255.255",
            b"1.2.3",
            b"1.2.x",
            b".",
            b"...",
            b"1..2",
            b"999.999",
            b"0.0.0.0",
            b"a1.2",
            b"0001.002.03.4",
            b"12.34.56.78.90",
            b"1.2.3.4x",
            b"",
            b"9",
        ];
        fakes::boundary_mapped(
            new_get_address,
            SEEDS,
            &|c, seed| {
                base(c, seed, 0x003e_cff8);
                let defval: u64 = match seed % 4 {
                    0 => sx(0x7f00_0001),
                    1 => sx(0xffff_ffff),
                    2 => 0x0000_0003_fe00_0001,
                    _ => 0,
                };
                c.g[A1][0] = defval;
                if seed % 5 == 0 {
                    c.g[A0][0] = 0;
                } else {
                    put_cstr(c, INPUT, texts[(seed % texts.len() as u32) as usize]);
                    c.g[A0][0] = sx(INPUT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: null data (defval whole); first byte <33 (empty/space/control/high byte), >=127
    // (127 and high bytes), 33..126; loop building one-to-four-char tokens and the 0x20fffffe
    // overflow stop on the fourth char; continuation stop on control/high byte/NUL.

    #[test]
    fn tag_field_get_token_boundary() {
        const SEEDS: u32 = 24;
        let texts: &[&[u8]] = &[
            b"",
            b"A",
            b"AB",
            b"ABC",
            b"ABCD",
            b"ABCDE",
            b"1234",
            b"zz",
            b"~~~~",
            b" A",
            b"!ABC",
            b"ABCD\x7f",
            b"AB\x7fCD",
            b"AB\x80CD",
            b"AB C",
            b"AB\x1fC",
            b"ABCDEFGH",
            b"\x7fA",
            b"\x80A",
            b"A!~B",
        ];
        fakes::boundary_mapped(
            new_get_token,
            SEEDS,
            &|c, seed| {
                base(c, seed, 0x003e_d070);
                let defval: u64 = match seed % 4 {
                    0 => sx(0x4142_4344),
                    1 => sx(0xffff_ffff),
                    2 => 0x0000_0004_2020_2021,
                    _ => 0,
                };
                c.g[A1][0] = defval;
                if seed % 6 == 0 {
                    c.g[A0][0] = 0;
                } else {
                    put_cstr(c, INPUT, texts[(seed % texts.len() as u32) as usize]);
                    c.g[A0][0] = sx(INPUT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: null data / not '$' -> -1; measure path (buf null, any len including <=0) first
    // byte <'0', second byte <'0', pair counting stopping/continuing; copy path len<=0 -> -1,
    // first/second byte <'0' -> 0, decode loop with table bytes, stopping at len, at a first or
    // second byte <'0', valid/invalid table entries, lowercase/uppercase hex.

    #[test]
    fn tag_field_decode_hex_boundary() {
        const SEEDS: u32 = 14 * 6;
        assert_eq!(SEEDS, 84, "text x buffer/length combo");
        fakes::boundary_mapped(
            new_decode_hex,
            SEEDS,
            &|c, seed| {
                base(c, seed, 0x003e_d578);
                seed_hex_tables(c);
                fill_byte(c, BUF, 0x40, b'Z');
                let texts: &[&[u8]] = &[
                    b"X41", b"", b"$", b"$41", b"$4142", b"$4142zz", b"$4", b"$01", b"$A",
                    b"$012345", b"$GG", b"$g1", b"$aB", b"$41 42",
                ];
                let t = (seed % 14) as usize;
                let combo = (seed / 14) % 6;
                let (buf, len_bits): (u32, u32) = match combo {
                    0 => (0, 0x40),
                    1 => (0, 0),
                    2 => (0, 0xffff_ffff),
                    3 => (BUF, 8),
                    4 => (BUF, 2),
                    _ => (BUF, 0xffff_ffff),
                };
                if seed % 11 == 0 {
                    c.g[A0][0] = 0;
                } else {
                    put_cstr(c, INPUT, texts[t]);
                    c.g[A0][0] = sx(INPUT);
                }
                c.g[A1][0] = sx(buf);
                c.g[A2][0] = sx(len_bits);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TagFieldGetDelim (0x3ed0f8). ---------------------------------------------------------
    // 9 value samples x 7 parameter groups x 3 data flags (0/2 null data, 1 present), full cross.
    // Branches: null/missing default path (dflt null -> -1; dflt + null buffer -> fake strlen,
    // full v0; dflt copy with len 0x40/6/1 limited and NUL-terminated; len<=0 writes NUL);
    // quote sniff double/single/none; index <=0 and >0 skipping fields, delimiter consumed with
    // remaining index and last field, missing by quote/control/end -> default, empty fields;
    // measure path (ignores len, negative len too) quote/control/delimiter initial exits, '%'
    // with next control, next byte >=0x20 with second control, valid hex decode, '%%' quirk not
    // special in measure, trailing '%'; copy path len<=0 -> -1, initial quote/control/delimiter
    // exits, length limit before/after store, plain/high-byte copy, '%%', '%' with next control
    // or second control, valid hex, trailing '%'. Unreached on purpose: event delivery (no
    // cycles charged), and a delimiter outside the sign-extended 32-bit range.

    #[test]
    fn tag_field_get_delim_boundary() {
        const SEEDS: u32 = 9 * 7 * 3;
        assert_eq!(SEEDS, 189, "sample x group x data flag");
        fakes::boundary(new_get_delim, SEEDS, &|c, seed| {
            prepare_calls(c, seed, 0x003e_d0f8);
            seed_hex_tables(c);
            let samples: &[&[u8]] = &[
                b"a\x80b,c,d",
                b"\"q,b\",c",
                b"'%\x1f,'",
                b"%41,b",
                b"%4\x1f,b",
                b"x%%y%",
                b"\"\"",
                b",b",
                b"\x1f,b",
            ];
            let sample = (seed % 9) as usize;
            let sub = ((seed / 9) % 7) as usize;
            let flag = (seed / 63) % 3;
            if flag == 1 {
                put_cstr(c, INPUT, samples[sample]);
                c.g[A0][0] = sx(INPUT);
            } else {
                c.g[A0][0] = 0;
            }
            fill_byte(c, BUF, 0x80, b'Z');
            put_cstr(c, DFLT, b"default");
            let (buf, len_bits, dflt, index, delim): (u32, u32, u32, i32, i32) = match sub {
                0 => (0, 0x40, DFLT, 0, b',' as i32),
                1 => (0, 0x40, DFLT, 2, b',' as i32),
                2 => (0, 0xffff_ffff, DFLT, 1, b';' as i32),
                3 => (BUF, 0x40, DFLT, 0, b',' as i32),
                4 => (BUF, 6, DFLT, 1, b',' as i32),
                5 => (BUF, 1, DFLT, 0, b',' as i32),
                _ => (BUF, 0, 0, 0, b',' as i32),
            };
            c.g[A1][0] = sx(buf);
            c.g[A2][0] = sx(len_bits);
            c.g[A3][0] = sx(dflt);
            c.g[T0][0] = sx(index as u32);
            c.g[T1][0] = sx(delim as u32);
            arm(c);
        });
    }

    // --- TagFieldGetString (0x3ed378). -------------------------------------------------------
    // 7 value samples x 8 parameter groups x 3 data flags (0/2 null data, 1 present), full cross.
    // Branches: null data (dflt null -> -1; dflt + null buffer -> fake strlen, full v0; default
    // copy len 0x40/6/1/NUL); quote sniff double/single/none; measure path (len 0x40/0/0x21/-1,
    // ignores length) initial quote/control/NUL exits, '%' next control, second control, valid
    // hex, '%%', trailing '%'; copy path len<=0 -> -1, initial quote/control/NUL exits, length
    // limit before/after store, plain/high-byte copy, '%%', '%' next control or second control,
    // valid hex, trailing '%', terminator quote/control/NUL. Unreached on purpose: event
    // delivery.

    #[test]
    fn tag_field_get_string_boundary() {
        const SEEDS: u32 = 7 * 8 * 3;
        assert_eq!(SEEDS, 168, "sample x group x data flag");
        fakes::boundary(new_get_string, SEEDS, &|c, seed| {
            prepare_calls(c, seed, 0x003e_d378);
            seed_hex_tables(c);
            let samples: &[&[u8]] = &[
                b"\"\"",
                b"\"q%41\"",
                b"'%\x1f'",
                b"%4 x%",
                b"%4\x1f",
                b"plain%%B\x80",
                b"\x1f",
            ];
            let sample = (seed % 7) as usize;
            let sub = ((seed / 7) % 8) as usize;
            let flag = (seed / 56) % 3;
            if flag == 1 {
                put_cstr(c, INPUT, samples[sample]);
                c.g[A0][0] = sx(INPUT);
            } else {
                c.g[A0][0] = 0;
            }
            fill_byte(c, BUF, 0x80, b'Z');
            put_cstr(c, DFLT, b"default");
            let (buf, len_bits, dflt): (u32, u32, u32) = match sub {
                0 => (0, 0x40, DFLT),
                1 => (0, 0, DFLT),
                2 => (0, 0x21, DFLT),
                3 => (0, 0xffff_ffff, DFLT),
                4 => (BUF, 0x40, DFLT),
                5 => (BUF, 6, DFLT),
                6 => (BUF, 1, DFLT),
                _ => (BUF, 0x40, 0),
            };
            c.g[A1][0] = sx(buf);
            c.g[A2][0] = sx(len_bits);
            c.g[A3][0] = sx(dflt);
            arm(c);
        });
    }

    #[test]
    fn string_limits_and_event_heads() {
        const EVENTS: u32 = DATA + 0x13000;
        let cases: &[&[u8]] = &[
            b" leading",
            b"X Y",
            b"% !a",
            b"%",
            b"%1",
            b"%!0",
            b"%\x1fAB",
            b"'a'b",
            b"''",
            b"abc",
            b"%41",
        ];
        // Only measuring a default calls out. Keep the other seeds for the loop heads.
        fakes::boundary_mapped(
            new_get_string,
            // Finish with default copy and default measurement (the strlen call).
            3 * cases.len() as u32 + 2,
            &|c, seed| {
                prepare_calls(c, seed, 0x003e_d378);
                seed_hex_tables(c);
                // Make the two decoded bit masks overlap to exercise their combination.
                c.bus.write8(HEX_DECODE_HI + u32::from(b'4'), 0x41);
                put_cstr(c, INPUT, cases[(seed as usize / 3) % cases.len()]);
                put_cstr(c, DFLT, b"default");
                fill_byte(c, BUF, 0x80, b'Z');
                c.g[A0][0] = if seed as usize >= 3 * cases.len() {
                    0
                } else {
                    sx(INPUT)
                };
                c.g[A1][0] = if seed % 3 == 1 { 0 } else { sx(BUF) };
                c.g[A2][0] = if seed % 3 == 2 { 0 } else { 64 };
                c.g[A3][0] = sx(DFLT);
                arm(c);
                c.next_event = 0;
                c.hooks.event = |c| {
                    let n = c.bus.read32(EVENTS);
                    assert!(n < 64);
                    c.bus.write32(EVENTS + 4 + 4 * n, c.pc);
                    c.bus.write32(EVENTS, n + 1);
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
fn string_value_matches_pointer() {
    use crate::difftest::{DATA, elf_image, fresh};
    let mut c = fresh();
    elf_image(&mut c);
    let text = DATA + 0x31;
    let default = DATA + 0x71;
    let out = DATA + 0x91;
    for (addr, bytes) in [
        (text, &b"\"A%20%%B%00C\"ignored\0"[..]),
        (default, &b"default\0"[..]),
    ] {
        for (i, &ch) in bytes.iter().enumerate() {
            c.sb(addr + i as u32, ch.into());
        }
    }
    c.sb(text + 36, 0);
    // Expectations describe which input supplied the text, independently of decoding.
    for (src, fallback, used_default) in [
        (text, default, false),
        (0, default, true),
        (0, 0, false),
        (text + 1, 0, false),
        (text + 36, default, false), // present but empty
        (0, default + 7, true),      // empty fallback
    ] {
        for len in [-1, 0, 1, 3, 32] {
            for i in 0..34 {
                c.sb(out - 1 + i, 0xad);
            }
            let value = string_value(&mut c, src, len, fallback);
            let result = tag_field_get_string(&mut c, src, out, len, fallback).unwrap();
            assert_eq!(value.result, result);
            assert_eq!(value.used_default, used_default);
            let mut expected = [0xad; 34];
            expected[1..1 + value.bytes.len()].copy_from_slice(&value.bytes);
            assert_eq!(&c.bus.ram[out as usize - 1..out as usize + 33], &expected);
        }
    }
}
