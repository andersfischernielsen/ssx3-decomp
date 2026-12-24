//! The float half of the engine: `vfprintf_FloatToStr` (0x41af88) with `vfprintf_RoundDigits`
//! (0x41ae00), `vfprintf_IntToStr` (0x41aee8), `vfprintf_InsertThousandsSep` (0x41c788) and the
//! `%e %E %f %g %G` arm of `_vfprintf_r` (0x41b728).
//!
//! The game's printf does not use `_dtoa_r`: `vfprintf_FloatToStr` makes the digits itself, by
//! `floor`/`fmod` for the integer part and repeated `* 10` on the fraction with a growing error
//! bound, on the soft-double routines (`soft.rs`). That algorithm is ported here, not a
//! correctly rounding digit generator, because its digits (and its rounding, which is half-up on
//! the remainder) are the observable behaviour.

use crate::soft::{
    cmpdf2, divdf3, fixdfsi, floatsidf, floor_ge_one, fmod_pos, ieee754_log10, muldf3, subdf3,
};

const DOUBLE_HALF: u64 = 0x3fe0_0000_0000_0000;
const DOUBLE_EPS: u64 = 0x3c90_0000_0000_0000;
const DOUBLE_TEN: u64 = 0x4024_0000_0000_0000;
const DOUBLE_ONE: u64 = 0x3ff0_0000_0000_0000;
const DOUBLE_MINUS_FOUR: u64 = 0xc010_0000_0000_0000;

/// The static string buffer `vfprintf_FloatToStr` fills (`FTS_BUF`), zero at the start of every
/// call here. A few bytes in front of index 0 exist because `vfprintf_RoundDigits` can touch
/// `s[-1]` (a one-digit buffer whose digit rounds up).
struct Buf {
    v: Vec<u8>,
    /// A byte outside the static buffer's `[0, 168)` was read or written.
    oob: std::cell::Cell<bool>,
}

/// The size of `FTS_BUF` (0x52adf0..0x52ae98).
const BUF_SIZE: i32 = 168;

const BUF_FRONT: i32 = 4;

impl Buf {
    fn new() -> Buf {
        Buf {
            v: vec![0; BUF_FRONT as usize + 16],
            oob: std::cell::Cell::new(false),
        }
    }
    fn get(&self, i: i32) -> u8 {
        if !(0..BUF_SIZE).contains(&i) {
            self.oob.set(true);
        }
        self.v.get((i + BUF_FRONT) as usize).copied().unwrap_or(0)
    }
    fn set(&mut self, i: i32, b: u8) {
        if !(0..BUF_SIZE).contains(&i) {
            self.oob.set(true);
        }
        let at = (i + BUF_FRONT) as usize;
        if at >= self.v.len() {
            self.v.resize(at + 16, 0);
        }
        self.v[at] = b;
    }
    /// The bytes from index 0 up to the first NUL (what the engine's `strlen` sees).
    fn string(&self) -> Vec<u8> {
        self.v[BUF_FRONT as usize..]
            .iter()
            .copied()
            .take_while(|&b| b != 0)
            .collect()
    }
}

/// `int vfprintf_RoundDigits(char *s, int n)` (0x41ae00): round the digit string to `n` digits
/// (the digit at `s[n - 1]` decides: `'5'` or above rounds up, a `'9'` carries leftward); 1, or 0
/// when a carry ripples past the leading digit.
fn round_digits(b: &mut Buf, n: i32) -> i32 {
    let mut i = n.wrapping_sub(1);
    if n <= 0 {
        return 1;
    }
    let mut at = i;
    if (b.get(at) as i8) < b'5' as i8 {
        return 1;
    }
    b.set(at, b'0');
    loop {
        i = i.wrapping_sub(1);
        at = at.wrapping_sub(1);
        if i > 0 && b.get(at) == b'9' {
            b.set(at, b'0');
            continue;
        }
        break;
    }
    let p = i;
    let digit = b.get(p);
    if b.get(p) != b'9' {
        b.set(p, digit.wrapping_add(1));
        return 1;
    }
    0
}

/// The old body's inlined `StrReverse` of the first `n` characters.
fn reverse_digits(b: &mut Buf, n: i32) {
    let mut last = n.wrapping_sub(1);
    if last <= 0 {
        return;
    }
    let (mut front, mut back) = (0i32, last);
    let mut swaps = 0i32;
    loop {
        let (hi, lo) = (b.get(back), b.get(front));
        swaps = swaps.wrapping_add(1);
        last = last.wrapping_sub(1);
        b.set(front, hi);
        b.set(back, lo);
        front += 1;
        back -= 1;
        if swaps >= last {
            break;
        }
    }
}

/// `char *vfprintf_IntToStr(unsigned value, char *buf, int base)` (0x41aee8) for base 10: the
/// digits of `value`, written at `at` with their NUL.
fn int_to_str(b: &mut Buf, value: u32, at: i32) {
    let negative = value >> 31 != 0;
    let mut v = if negative {
        0u32.wrapping_sub(value)
    } else {
        value
    };
    let mut n = 0i32;
    loop {
        b.set(at + n, b'0' + (v % 10) as u8);
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    if negative {
        b.set(at + n, b'-');
        n += 1;
    }
    b.set(at + n, 0);
    // StrReverse
    let (mut lo, mut hi) = (0i32, n);
    while lo + 1 < hi {
        hi -= 1;
        let (x, y) = (b.get(at + lo), b.get(at + hi));
        b.set(at + lo, y);
        b.set(at + hi, x);
        lo += 1;
    }
}

/// What `vfprintf_FloatToStr` produced: the text (up to its NUL) and whether it stored `'-'`
/// through the sign pointer (a negative number; `Inf`, `-Inf` and `NaN` carry their own text).
pub(crate) struct FloatText {
    pub text: Vec<u8>,
    pub negative: bool,
    /// The old body would have touched a byte outside the 168-byte static buffer.
    pub overflow: bool,
}

/// `char *vfprintf_FloatToStr(double x, int prec, char style, int trim, char *sign)`
/// (0x41af88) with a non-null `sign`.
pub(crate) fn float_to_str(x: u64, prec: i32, style: i32, trim: bool) -> FloatText {
    let fixed = style == b'f' as i32;
    let high = (x >> 32) as u32;
    let fields = high >> 20;
    if fields & 0x7ff == 0x7ff {
        let nan = high & 0xf_ffff != 0 || x as u32 != 0;
        let text: &[u8] = if nan {
            b"NaN"
        } else if fields & 0x800 != 0 {
            b"-Inf"
        } else {
            b"Inf"
        };
        return FloatText {
            text: text.to_vec(),
            negative: false,
            overflow: false,
        };
    }
    let mut b = Buf::new();
    let mut x = x;
    let mut s5 = prec;
    let mut s4 = 0i32;
    let mut negative = false;
    if cmpdf2(x, 0) < 0 {
        negative = true;
        x = subdf3(0, x);
    }
    // The integer digits, least significant first, then reversed.
    let mut s3 = 0i32;
    if cmpdf2(x, DOUBLE_ONE) >= 0 {
        let mut ip = floor_ge_one(x);
        x = subdf3(x, ip);
        while s4 < 163 {
            let m = fmod_pos(ip, DOUBLE_TEN);
            let d = fixdfsi(m);
            b.set(s4, (d as u32).wrapping_add(b'0' as u32) as u8);
            let df = floatsidf(d);
            s4 = s4.wrapping_add(1);
            let t = subdf3(ip, df);
            ip = divdf3(t, DOUBLE_TEN);
            if cmpdf2(ip, DOUBLE_ONE) < 0 {
                break;
            }
        }
        reverse_digits(&mut b, s4);
        s3 = s4;
    }
    // No integer digits: scale into [1, 10) (not for 'f', which writes the '0' before the point).
    if s3 == 0 {
        if fixed {
            s4 = 1;
            b.set(0, b'0');
        } else {
            if cmpdf2(x, 0) != 0 {
                loop {
                    x = muldf3(x, DOUBLE_TEN);
                    let scaled = cmpdf2(x, DOUBLE_ONE) >= 0;
                    if scaled || s3 < -1020 {
                        break;
                    }
                    s3 = s3.wrapping_sub(1);
                }
                s3 = s3.wrapping_sub(1);
            }
            if cmpdf2(x, DOUBLE_ONE) >= 0 {
                s5 = prec.wrapping_add(1);
                x = divdf3(x, DOUBLE_TEN);
            }
        }
    }
    // The index of the rounding digit.
    let mut s1 = if s3 < 0 {
        s5
    } else if fixed {
        s5.wrapping_add(if s3 > 0 { s3 } else { 1 })
    } else {
        s5.wrapping_add(1)
    };
    // The fraction digits.
    let fp = s1.wrapping_add(1);
    let mut eps = DOUBLE_EPS;
    let mut digit;
    loop {
        x = muldf3(x, DOUBLE_TEN);
        let d = fixdfsi(x);
        digit = d as u32;
        let df = floatsidf(d);
        x = subdf3(x, df);
        eps = muldf3(eps, DOUBLE_TEN);
        if s4 >= s1 {
            break;
        }
        if cmpdf2(x, eps) < 0 {
            break;
        }
        let near = subdf3(DOUBLE_ONE, eps);
        if cmpdf2(x, near) > 0 {
            break;
        }
        b.set(s4, digit.wrapping_add(b'0' as u32) as u8);
        s4 = s4.wrapping_add(1);
    }
    // The last digit, rounded up from a remainder of at least 0.5, zeros up to index s1, then the
    // carry through the digits.
    if cmpdf2(x, DOUBLE_HALF) >= 0 {
        digit = digit.wrapping_add(1);
    }
    b.set(s4, digit.wrapping_add(b'0' as u32) as u8);
    s4 = s4.wrapping_add(1);
    if s1 >= s4 {
        loop {
            b.set(s4, b'0');
            s4 = s4.wrapping_add(1);
            if s1 < s4 {
                break;
            }
        }
    }
    if round_digits(&mut b, fp) == 0 {
        b.set(0, b'1');
        s1 = fp;
        s3 = s3.wrapping_add(1);
    }
    // The point.
    if prec == 0 {
        s1 = s1.wrapping_sub(1);
    } else {
        let mut at = 1i32;
        if fixed && s3 >= 1 {
            at = s3;
        }
        let point = at;
        let mut s4 = s1;
        if at < s1 {
            let mut to = s1;
            loop {
                let byte = b.get(to.wrapping_sub(1));
                s4 = s4.wrapping_sub(1);
                let more = at < s4;
                b.set(to, byte);
                to = to.wrapping_sub(1);
                if !more {
                    break;
                }
            }
        }
        b.set(point, b'.');
    }
    // Trailing zeros and a bare point.
    if trim {
        let (last, before) = if s1 != 0 && b.get(s1) != b'0' {
            (b.get(s1), s1.wrapping_sub(1))
        } else {
            if s1 != 0 {
                s1 = s1.wrapping_sub(1);
                while s1 != 0 && b.get(s1) == b'0' {
                    s1 = s1.wrapping_sub(1);
                }
            }
            (b.get(s1), s1.wrapping_sub(1))
        };
        if last == b'.' {
            s1 = before;
        }
    }
    // The end: the NUL for 'f'; otherwise the style, the exponent's sign, its digits.
    if fixed {
        b.set(s1.wrapping_add(1), 0);
        return FloatText {
            text: b.string(),
            negative,
            overflow: b.oob.get(),
        };
    }
    s1 = s1.wrapping_add(1);
    b.set(s1, style as u8);
    if s3 >= 0 {
        let e = s3.wrapping_sub(1);
        s1 = s1.wrapping_add(1);
        if s3 != 0 {
            s3 = e;
        }
        b.set(s1, b'+');
        if s3 < 10 {
            s1 = s1.wrapping_add(1);
            b.set(s1, b'0');
        }
    } else {
        s1 = s1.wrapping_add(1);
        b.set(s1, b'-');
        if s3 >= -9 {
            s1 = s1.wrapping_add(1);
            b.set(s1, b'0');
        }
        s3 = s3.wrapping_neg();
    }
    s1 = s1.wrapping_add(1);
    int_to_str(&mut b, s3 as u32, s1);
    FloatText {
        text: b.string(),
        negative,
        overflow: b.oob.get(),
    }
}

/// `vfprintf_InsertThousandsSep(dst, start, end, &len)` (0x41c788) on the digit string `s`
/// (`start..end`; the byte at `end` is the terminator, read as 0 and counted as a digit position
/// but not copied). `None` when the string has an exponent (`e`/`E`): the helper returns `start`
/// and the caller's length stays. Otherwise the text with a `,` after every three digits left of
/// the point.
pub(crate) fn insert_thousands_sep(s: &[u8]) -> Option<Vec<u8>> {
    let n = s.len();
    let byte = |p: usize| if p < n { s[p] } else { 0 };
    // The scan: 0 plain digits, 1 a '.' seen, 2 an exponent; `point` is the '.' (or `end`).
    let mut state = 0u32;
    let mut point = n;
    let mut p = 0usize;
    let mut ch = byte(p) as i8 as i32;
    loop {
        let mut step = 0;
        let mut had = 0;
        if ch == 0x45 {
            state = 2;
            step = 1;
        } else if ch < 70 {
            had = state;
            if ch == 0x2e {
                step = 2;
            } else {
                p += 1;
            }
        } else if ch == 0x65 {
            state = 2;
            step = 1;
        } else {
            p += 1;
        }
        if step == 2 {
            point = p;
            if had == 0 {
                state = 1;
            }
        }
        if step != 0 {
            p += 1;
        }
        if n < p || state == 2 {
            break;
        }
        ch = byte(p) as i8 as i32;
    }
    if state == 2 {
        return None;
    }
    if n == 0 {
        return Some(Vec::new());
    }
    // Right to left, a comma after each group of three digits left of the point (the terminator
    // counts as the first digit and is not copied).
    let mut rev: Vec<u8> = Vec::with_capacity(n + n / 3 + 2);
    let mut digits = 0u32;
    let mut p = n;
    let mut b = byte(p);
    loop {
        let integer = p <= point;
        if p != n {
            rev.push(b);
        }
        if integer {
            if digits.is_multiple_of(3) {
                let first = digits == 0;
                digits += 1;
                if !first {
                    rev.push(b',');
                }
            } else {
                digits += 1;
            }
        }
        p -= 1;
        if p == 0 {
            break;
        }
        b = byte(p);
    }
    rev.push(byte(0));
    rev.reverse();
    Some(rev)
}

/// The conversion `%e %E %f %g %G` of one double (`float_conversion` of the old body): the
/// precision defaults to 6; `%g` picks `e` or `f` style from `log10|x|` against -4 and the
/// precision and trims zeros; `#` keeps them and turns precision 0 into 1; `'` groups the digits.
pub(crate) fn float_conversion(x: u64, alt: bool, group: bool, prec: i32, style: i32) -> FloatText {
    let mut prec = prec;
    if prec == -1 {
        prec = 6;
    }
    let mut style = style;
    let mut trim = false;
    if style == b'g' as i32 || style == b'G' as i32 {
        // log10|x| (1.0 for zero) is the exponent of the choice.
        let exponent = if cmpdf2(x, 0) == 0 {
            DOUBLE_ONE
        } else {
            let negative = cmpdf2(x, 0) < 0;
            let magnitude = if negative { subdf3(0, x) } else { x };
            ieee754_log10(magnitude)
        };
        let mut exponential = cmpdf2(exponent, DOUBLE_MINUS_FOUR) < 0;
        if !exponential {
            let p = floatsidf(prec);
            exponential = cmpdf2(exponent, p) >= 0;
        }
        style = if exponential {
            if style == b'g' as i32 {
                b'e' as i32
            } else {
                b'E' as i32
            }
        } else {
            b'f' as i32
        };
        trim = true;
    }
    if alt {
        trim = false;
        if prec == 0 {
            prec = 1;
        }
    }
    let mut out = float_to_str(x, prec, style, trim);
    if group {
        if let Some(grouped) = insert_thousands_sep(&out.text) {
            out.text = grouped;
        }
    }
    out
}
