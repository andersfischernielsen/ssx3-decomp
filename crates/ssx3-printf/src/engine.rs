//! `vfprintf` (0x41b658) with its two engines: `_vfiprintf_r` (0x41ca70, integer-only) and
//! `_vfprintf_r` (0x41b728, with `%e %E %f %g %G` and `L`). One body serves both: they differ in
//! their specifier tables only (the integer engine prints `e f g E G L F` as literal characters).
//!
//! The old bodies write into a guest `FILE`; here every emitted byte goes to a `Vec`, and the
//! `FILE`'s room (string streams stop when it is used up) is taken as unlimited.

use crate::float::{float_conversion, insert_thousands_sep};
use crate::mbtowc::mbtowc;
use crate::{CountSize, Formatted, Locale, Source};

/// Conversion flags of this build's engines (not newlib's bit numbers).
const ALT: u32 = 0x0001;
const HASHX: u32 = 0x0002;
const LEFT: u32 = 0x0004;
const LONGDBL: u32 = 0x0008;
const LONGINT: u32 = 0x0010;
const LONGLONG: u32 = 0x0020;
const SHORTINT: u32 = 0x0040;
const ZEROPAD: u32 = 0x0080;
const GROUP: u32 = 0x0200;

/// The `FLOAT_SPEC_TABLE` (0x49a320) of `vfprintf`: the specifiers (`'E'..='g'`) whose arm is the
/// float engine.
fn is_float_spec(ch: u8) -> bool {
    matches!(ch, b'E' | b'G' | b'L' | b'e' | b'f' | b'g')
}

/// `vfprintf`'s float/integer decision (`needs_float`): the format is scanned once, flags, width
/// and precision (bytes below `'A'`, signed) are skipped after each `%`.
pub(crate) fn needs_float(fmt: &[u8]) -> bool {
    let at = |i: usize| fmt.get(i).copied().unwrap_or(0);
    if at(0) == 0 {
        return false;
    }
    let mut cur = 0usize;
    loop {
        if at(cur) != b'%' {
            cur += 1;
        } else {
            let next = at(cur + 1);
            cur += 1;
            if next != 0 {
                let spec = loop {
                    if (at(cur) as i8) < 65 && at(cur + 1) != 0 {
                        cur += 1;
                        continue;
                    }
                    break at(cur);
                };
                let idx = spec.wrapping_sub(0x45) as i8 as i32;
                if (0..0x23).contains(&idx) && is_float_spec(spec) {
                    return true;
                }
                cur += 1;
            }
        }
        if at(cur) == 0 {
            return false;
        }
    }
}

/// What one conversion left to lay out.
enum Spec {
    /// A character string (or one character), laid out as is.
    Text(Vec<u8>),
    /// A number: its value and the digit class (0 octal, 1 decimal, 2 hex); `clear_sign` for the
    /// unsigned conversions.
    Number {
        value: u64,
        class: u32,
        clear_sign: bool,
    },
    /// `%n`: nothing to print.
    Nothing,
    /// The format ended after a `%`.
    End,
}

fn pad(out: &mut Vec<u8>, byte: u8, count: i32) {
    if count > 0 {
        out.resize(out.len() + count as usize, byte);
    }
}

/// Fetch an argument for an integer conversion as the flags ask: 64 bits for `ll`/`l`, 16 for
/// `h`, else 32; `signed` sign- or zero-extends the narrower ones.
fn fetch(src: &mut dyn Source, flags: u32, signed: bool) -> u64 {
    let slot = src.int();
    if flags & (LONGLONG | LONGINT) != 0 {
        slot
    } else if flags & SHORTINT != 0 {
        if signed {
            slot as u16 as i16 as i64 as u64
        } else {
            slot as u16 as u64
        }
    } else if signed {
        slot as u32 as i32 as i64 as u64
    } else {
        slot as u32 as u64
    }
}

/// Run the engine. `float` selects `_vfprintf_r` over `_vfiprintf_r`.
pub(crate) fn run(
    locale: &Locale,
    fmt: &[u8],
    src: &mut dyn Source,
    float: bool,
    room: Option<u32>,
) -> Formatted {
    let at = |i: usize| fmt.get(i).copied().unwrap_or(0);
    let mut out: Vec<u8> = Vec::new();
    let mut written = 0u32;
    let mut mb_state = 0u32;
    let mut pos = 0usize;
    let mut overrun = false;
    let mut digit_overflow = false;
    // Room left in the string stream (`FILE._w`) after `emitted` bytes.
    let left = |emitted: usize| room.map(|r| (r as i32).max(0) as i64 - emitted as i64);
    macro_rules! finish {
        () => {{
            if let Some(r) = room {
                out.truncate((r as i32).max(0) as usize);
            }
            return Formatted {
                bytes: out,
                result: written,
                overrun,
                digit_overflow,
            };
        }};
    }
    'format: loop {
        // The literal run up to the next '%' (or the end), one multibyte character at a time.
        let run_start = pos;
        let n = loop {
            let (n, wc) = mbtowc(locale.charset, fmt, pos, locale.mb_cur_max, &mut mb_state);
            if n <= 0 {
                break n;
            }
            pos += n as usize;
            if pos > fmt.len() {
                // The character took the terminating NUL (or more): stop, flagged.
                overrun = true;
                break 0;
            }
            if wc == 0x25 {
                pos -= 1;
                break n;
            }
        };
        let run = pos - run_start;
        if run != 0 {
            let end = pos.min(fmt.len());
            if run_start < end {
                out.extend_from_slice(&fmt[run_start..end]);
            }
            written = written.wrapping_add(run as u32);
        }
        if n <= 0 {
            finish!();
        }
        // A conversion follows. A string stream with no room left stops here.
        if matches!(left(out.len()), Some(w) if w <= 0) {
            finish!();
        }
        let mut sign = 0u8;
        pos += 1;

        let mut flags = 0u32;
        let mut width = 0i32;
        let mut prec = -1i32;
        let mut prec_slot = 0i32;
        let mut upper = false;
        let mut ch = 0i32;
        let mut reread = true;
        let spec = loop {
            if reread {
                ch = at(pos) as i8 as i32;
                pos += 1;
            }
            reread = true;
            let c = ch as u8;
            match c {
                b' ' => {
                    if sign == 0 {
                        sign = 0x20;
                    }
                }
                b'#' => flags |= ALT,
                b'\'' => flags |= GROUP,
                b'*' => {
                    let v = src.int() as u32 as i32;
                    width = v;
                    if v < 0 {
                        width = v.wrapping_neg();
                        flags |= LEFT;
                    }
                }
                b'-' => flags |= LEFT,
                b'+' => sign = 0x2b,
                b'.' => {
                    ch = at(pos) as i8 as i32;
                    pos += 1;
                    if ch == 0x2a {
                        let v = src.int() as u32 as i32;
                        prec = if v > -2 { v } else { -1 };
                    } else {
                        let mut v = 0i32;
                        if (0..10).contains(&(ch - 0x30)) {
                            loop {
                                v = v.wrapping_mul(10).wrapping_add(ch - 0x30);
                                ch = at(pos) as i8 as i32;
                                pos += 1;
                                if !(0..10).contains(&(ch - 0x30)) {
                                    break;
                                }
                            }
                        }
                        prec = if v > -2 { v } else { -1 };
                        reread = false;
                    }
                }
                b'0' => flags |= ZEROPAD,
                b'1'..=b'9' => {
                    let mut v = 0i32;
                    loop {
                        v = v.wrapping_mul(10).wrapping_add(ch - 0x30);
                        ch = at(pos) as i8 as i32;
                        pos += 1;
                        if !(0..10).contains(&(ch - 0x30)) {
                            break;
                        }
                    }
                    width = v;
                    reread = false;
                }
                b'L' if float => flags |= LONGDBL,
                b'h' => flags |= SHORTINT,
                b'l' => {
                    if at(pos) != b'l' {
                        flags |= LONGINT;
                    } else {
                        pos += 1;
                        flags |= LONGLONG;
                    }
                }
                b'q' => flags |= LONGLONG,
                b'c' => {
                    let v = src.int() as u8;
                    sign = 0;
                    break Spec::Text(vec![v]);
                }
                b'D' | b'd' | b'i' => {
                    if c == b'D' {
                        flags |= LONGINT;
                    }
                    let mut value = fetch(src, flags, true);
                    if (value as i64) < 0 {
                        sign = 0x2d;
                        value = 0u64.wrapping_sub(value);
                    }
                    break Spec::Number {
                        value,
                        class: 1,
                        clear_sign: false,
                    };
                }
                b'E' | b'G' | b'e' | b'f' | b'g' if float => {
                    let x = src.double();
                    let r = float_conversion(x, flags & ALT != 0, flags & GROUP != 0, prec, ch);
                    digit_overflow |= r.overflow;
                    if r.negative {
                        sign = 0x2d;
                    }
                    break Spec::Text(r.text);
                }
                b'n' => {
                    let size = if flags & (LONGLONG | LONGINT) != 0 {
                        CountSize::Long
                    } else if flags & SHORTINT != 0 {
                        CountSize::Short
                    } else {
                        CountSize::Int
                    };
                    src.store_count(written, size);
                    break Spec::Nothing;
                }
                b'O' | b'o' => {
                    if c == b'O' {
                        flags |= LONGINT;
                    }
                    let value = fetch(src, flags, false);
                    break Spec::Number {
                        value,
                        class: 0,
                        clear_sign: true,
                    };
                }
                b'p' => {
                    // `c.lw(ap)`: the pointer sign-extends to 64 bits.
                    let value = src.int() as u32 as i32 as i64 as u64;
                    upper = false;
                    flags |= HASHX;
                    ch = 0x78;
                    break Spec::Number {
                        value,
                        class: 2,
                        clear_sign: true,
                    };
                }
                b's' => {
                    let bytes = match src.string(if prec < 0 { None } else { Some(prec as usize) })
                    {
                        Some(b) => b,
                        None => {
                            let mut n = b"(null)".to_vec();
                            if prec >= 0 {
                                n.truncate(prec as usize);
                            }
                            n
                        }
                    };
                    sign = 0;
                    break Spec::Text(bytes);
                }
                b'U' | b'u' => {
                    if c == b'U' {
                        flags |= LONGINT;
                    }
                    let value = fetch(src, flags, false);
                    break Spec::Number {
                        value,
                        class: 1,
                        clear_sign: true,
                    };
                }
                b'X' | b'x' => {
                    upper = c == b'X';
                    let value = fetch(src, flags, false);
                    if flags & ALT != 0 && value != 0 {
                        flags |= HASHX;
                    }
                    break Spec::Number {
                        value,
                        class: 2,
                        clear_sign: true,
                    };
                }
                // Everything else (including a `%` and any byte outside `' '..='x'`): the
                // character itself, or the end of the format when it is the NUL.
                _ => {
                    if ch == 0 {
                        break Spec::End;
                    }
                    sign = 0;
                    break Spec::Text(vec![ch as u8]);
                }
            }
        };

        let digits: Vec<u8> = match spec {
            Spec::Nothing => continue 'format,
            Spec::End => finish!(),
            Spec::Text(s) => s,
            Spec::Number {
                mut value,
                class,
                clear_sign,
            } => {
                if clear_sign {
                    sign = 0;
                }
                prec_slot = prec;
                if prec >= 0 {
                    flags &= !ZEROPAD;
                }
                // The digits are built backwards.
                let mut rev: Vec<u8> = Vec::new();
                // A zero value with an explicit zero precision prints no digits.
                if !(value == 0 && prec == 0) {
                    match class {
                        1 => loop {
                            rev.push((value % 10) as u8 + b'0');
                            value /= 10;
                            if value == 0 {
                                break;
                            }
                        },
                        0 => {
                            let mut last;
                            loop {
                                last = (value & 7) as u8 + b'0';
                                rev.push(last);
                                value >>= 3;
                                if value == 0 {
                                    break;
                                }
                            }
                            // '#': a leading zero unless the first digit already is one.
                            if flags & ALT != 0 && last != b'0' {
                                rev.push(b'0');
                            }
                        }
                        _ => {
                            let table: &[u8; 16] = if upper {
                                b"0123456789ABCDEF"
                            } else {
                                b"0123456789abcdef"
                            };
                            loop {
                                rev.push(table[(value & 0xf) as usize]);
                                value >>= 4;
                                if value == 0 {
                                    break;
                                }
                            }
                        }
                    }
                }
                rev.reverse();
                if class == 1 && flags & GROUP != 0 {
                    insert_thousands_sep(&rev).unwrap_or(rev)
                } else {
                    rev
                }
            }
        };

        // Lay the conversion out: sign, prefix, padding, precision zeros, digits, left padding.
        let len = digits.len() as u32 as i32;
        let mut field = if len < prec_slot { prec_slot } else { len };
        if sign != 0 {
            field += 1;
        } else {
            field += (flags & HASHX) as i32;
        }
        let pad_mode = flags & (ZEROPAD | LEFT);
        if pad_mode == 0 {
            pad(&mut out, b' ', width.wrapping_sub(field));
        }
        if sign != 0 {
            out.push(sign);
        } else if flags & HASHX != 0 {
            out.push(b'0');
            out.push(ch as u8);
        }
        if pad_mode == ZEROPAD {
            pad(&mut out, b'0', width.wrapping_sub(field));
        }
        pad(&mut out, b'0', prec_slot.wrapping_sub(len));
        out.extend_from_slice(&digits);
        if flags & LEFT != 0 {
            pad(&mut out, b' ', width.wrapping_sub(field));
        }
        // The count: the field width.
        let advance = (if field < width { width } else { field }) as u32;
        // A conversion that leaves no room reports the buffer size instead of its own count.
        match (room, left(out.len())) {
            (Some(r), Some(w)) if w <= 0 => written = r,
            _ => written = written.wrapping_add(advance),
        }
    }
}
