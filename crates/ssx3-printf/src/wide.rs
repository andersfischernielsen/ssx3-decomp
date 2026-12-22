//! The game's UTF-16 formatter as pure Rust: `UStr_vsprintf` (0x3dc450) with its number field
//! (`UStr_FormatNumberField` 0x3dc148, `UStr_FormatUInt` 0x3dbfd8, `UStr_FormatInt` 0x3dc038,
//! `UStr_FormatFloat` 0x3dc068) and the digits `fcvt` (0x418d48, `fcvtbuf` 0x4218d8, `_dtoa_r`
//! 0x422780) gives the float field. No guest memory: the format is a slice of UTF-16 units,
//! the arguments come from a [`WideSource`], the result is a vector of units.
//!
//! The authority for every unit is the game's code: the generated twins, and the typed ports in
//! `ssx3-game-worldpainter/src/quadtree_4.rs` (`UStr_vsprintf`), `quadtree_6.rs`
//! (`UStr_FormatNumberField`, `UStr_FormatFloat`, `UStr_FormatUInt`, `UStr_FormatInt`) and
//! `ssx3-game-sys/src/dtoa.rs` (`fcvt`, `fcvtbuf`, `_dtoa_r`).

/// Where `UStr_vsprintf` takes its arguments from (a guest `va_list`, register slots, or Rust
/// values). Every call consumes one slot, in format order.
pub trait WideSource {
    /// The next slot as `va_arg(ap, int)` (`%c %C %d %i %o %u %x %X %p %P`, a `*` width or
    /// precision): the low 32 bits of the slot.
    fn int(&mut self) -> u32;
    /// The next slot as `va_arg(ap, double)` (`%e %E %f %g %G`): the double's bits.
    fn double(&mut self) -> u64;
    /// The next slot as `%s`'s `u16*`: the units up to, not including, its NUL. `None` for a
    /// null pointer.
    fn wide_string(&mut self) -> Option<Vec<u16>>;
    /// The next slot as `%S`'s `char*`: the bytes up to, not including, its NUL. `None` for a
    /// null pointer.
    fn ascii_string(&mut self) -> Option<Vec<u8>>;
    /// The next slot as `%n`'s `int*`: store `count` through it (32 bits).
    fn store_count(&mut self, count: u32);
}

/// An old-code fault the engine flags instead of reproducing. Production halts on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WideFault {
    /// The old loop reads past the format's terminating NUL (a format ending in `%`, or a
    /// `%` followed by flags, width or precision and then the NUL).
    FormatOverrun,
    /// A number field (digits, sign, prefix and padding) would not fit the old 128-unit field
    /// buffer of `UStr_FormatNumberField`, e.g. a width over 127 or `%f` of a huge value, an
    /// infinity or a NaN. The old body then writes over its own stack frame.
    FieldOverflow,
}

/// What one `UStr_vsprintf` call produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WideFormatted {
    /// Every unit the old body writes to `dst`, in order, without the terminating NUL it
    /// appends.
    pub units: Vec<u16>,
    /// What the old body leaves in `v0`: the address one past the NUL it writes
    /// (`dst + 2 * result`), so `units.len() + 1`. The engine has no `dst`; the guest side adds it.
    pub result: u32,
    /// Set when the engine stopped at an old-code fault; `units` and `result` hold what it had
    /// produced up to there.
    pub fault: Option<WideFault>,
}

use crate::soft;
use std::cmp::Ordering;

/// Units of `UStr_FormatNumberField`'s text buffer (`0x100` bytes; `buf[127]` is the NUL).
const BUF_UNITS: usize = 128;
/// A left-aligned field's padding goes to `dst`, not the buffer, so the old code has no limit;
/// the engine stops at this many pad units (it would otherwise allocate gigabytes).
const LEFT_PAD_LIMIT: usize = 1 << 20;
/// `UStr_FormatFloat` reads `digits[-1]` when the point is more than one digit below the first
/// digit (`%f` of values below 0.1): the byte before `fcvt`'s buffer, the high byte of the malloc
/// chunk's size word (`mem - 4 .. mem`, little endian), which is 0 for any heap block below 16 MB.
const BYTE_BEFORE_DIGITS: u8 = 0;

const SIGN: u64 = 1 << 63;
const MASK52: u64 = (1 << 52) - 1;
const ONE: u64 = 0x3ff0_0000_0000_0000;
const MINUS_ONE: u64 = 0xbff0_0000_0000_0000;
/// `DTR_DECPT_SPECIAL`: the decimal point `_dtoa_r` reports for infinity and NaN.
const DECPT_SPECIAL: i32 = 9999;

const fn digit_table(first_letter: u8) -> [u16; 16] {
    let mut t = [0u16; 16];
    let mut i = 0;
    while i < 16 {
        t[i] = if i < 10 {
            (b'0' + i as u8) as u16
        } else {
            (first_letter + (i - 10) as u8) as u16
        };
        i += 1;
    }
    t
}

/// The digit strings `UStr_vsprintf` copies from `0x495bc0` / `0x495bd8` into its frame.
const LOWER: [u16; 16] = digit_table(b'a');
const UPPER: [u16; 16] = digit_table(b'A');

/// Run `UStr_vsprintf` over `format` (the units up to, not including, its NUL).
pub fn format_wide(format: &[u16], source: &mut dyn WideSource) -> WideFormatted {
    let mut units = Vec::new();
    let fault = run(format, source, &mut units).err();
    WideFormatted {
        result: (units.len() as u32).wrapping_add(1),
        units,
        fault,
    }
}

/// The format cursor: `*fmt++`. The unit at `format.len()` is the NUL; one more is the fault.
struct Reader<'a> {
    format: &'a [u16],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self) -> Result<u16, WideFault> {
        let at = self.pos;
        if at > self.format.len() {
            return Err(WideFault::FormatOverrun);
        }
        self.pos += 1;
        Ok(self.format.get(at).copied().unwrap_or(0))
    }
}

fn is_digit(ch: u16) -> bool {
    ch.wrapping_sub(0x30) < 10
}

/// The number after a `.` or in a width: `n = n * 10 - '0' + ch` in 32 bits, while digits follow.
fn read_number(rd: &mut Reader, ch: &mut u16) -> Result<i32, WideFault> {
    let mut n: i32 = 0;
    loop {
        n = n.wrapping_mul(10).wrapping_add(*ch as i32 - 0x30);
        *ch = rd.take()?;
        if !is_digit(*ch) {
            return Ok(n);
        }
    }
}

fn run(format: &[u16], source: &mut dyn WideSource, out: &mut Vec<u16>) -> Result<(), WideFault> {
    let mut rd = Reader { format, pos: 0 };
    let mut ch = rd.take()?;
    loop {
        while ch != 0 && ch != 0x25 {
            out.push(ch);
            ch = rd.take()?;
        }
        if ch == 0 {
            return Ok(());
        }
        ch = rd.take()?;
        let mut flags: u32 = 0;
        let mut width: i32 = 0;
        let mut prec: i32 = 6;
        loop {
            let bit = match ch {
                0x2d => 0x10,
                0x2b => 0x01,
                0x30 => 0x08,
                0x20 => 0x04,
                0x23 => 0x02,
                _ => break,
            };
            flags |= bit;
            ch = rd.take()?;
        }
        if ch == 0x2a {
            width = source.int() as i32;
            ch = rd.take()?;
        } else if (0x31..=0x39).contains(&ch) {
            width = read_number(&mut rd, &mut ch)?;
        }
        if ch == 0x2e {
            ch = rd.take()?;
            if ch == 0x2a {
                prec = source.int() as i32;
                ch = rd.take()?;
            } else if (0x31..=0x39).contains(&ch) {
                prec = read_number(&mut rd, &mut ch)?;
            }
        }
        match ch {
            // `%c`: the low 16 bits of the slot.
            0x63 => out.push(source.int() as u16),
            // `%C`: the low byte as a signed `char`, sign-extended to a unit.
            0x43 => out.push(source.int() as u8 as i8 as i16 as u16),
            0x64 | 0x69 => {
                let v = soft::floatsidf(source.int() as i32);
                number(out, v, 10, flags, width, prec, &LOWER)?;
            }
            0x6f => {
                let v = soft::floatsidf(source.int() as i32);
                number(out, v, 8, flags | 0x20, width, prec, &LOWER)?;
            }
            0x75 => {
                let v = soft::floatsidf(source.int() as i32);
                number(out, v, 10, flags | 0x20, width, prec, &LOWER)?;
            }
            0x78 | 0x58 => {
                let v = soft::floatsidf(source.int() as i32);
                let digits = if ch == 0x78 { &LOWER } else { &UPPER };
                number(out, v, 16, flags | 0x20, width, prec, digits)?;
            }
            // `%e %E`, `%g %G`: no 0x40, so the field formats the truncated integer.
            0x65 | 0x45 => number(out, source.double(), 10, flags | 0x80, width, prec, &LOWER)?,
            0x67 | 0x47 => number(out, source.double(), 10, flags | 0x100, width, prec, &LOWER)?,
            0x66 => number(out, source.double(), 10, flags | 0x40, width, prec, &LOWER)?,
            0x6e => source.store_count(out.len() as u32),
            // `%p %P`: width forced to 8, zero padded.
            0x70 | 0x50 => {
                let v = soft::floatsidf(source.int() as i32);
                let digits = if ch == 0x70 { &LOWER } else { &UPPER };
                number(out, v, 16, flags | 0x28, 8, prec, digits)?;
            }
            0x73 => match source.wide_string() {
                Some(s) => out.extend_from_slice(&s),
                None => out.extend("(null)".encode_utf16()),
            },
            // `%S`: the `lb` of each byte sign-extends.
            0x53 => match source.ascii_string() {
                Some(s) => out.extend(s.iter().map(|&b| b as i8 as i16 as u16)),
                None => out.extend("(null)".encode_utf16()),
            },
            _ => out.push(ch),
        }
        ch = rd.take()?;
    }
}

// --- The number field (UStr_FormatNumberField 0x3dc148). ---------------------------------------

/// Write `unit` below `*t` in `buf` (`*--text = unit`).
fn push_left(buf: &mut [u16; BUF_UNITS], t: &mut usize, unit: u16) -> Result<(), WideFault> {
    if *t == 0 {
        return Err(WideFault::FieldOverflow);
    }
    *t -= 1;
    buf[*t] = unit;
    Ok(())
}

/// `UStr_Len(text)`: the units up to the first NUL.
fn text_len(buf: &[u16; BUF_UNITS], t: usize) -> usize {
    buf[t..]
        .iter()
        .position(|&u| u == 0)
        .unwrap_or(BUF_UNITS - t)
}

/// `PAD_LEFT`: when the text is shorter than `width`, `width - len` units of `unit` go in front.
fn pad_left(
    buf: &mut [u16; BUF_UNITS],
    t: &mut usize,
    unit: u16,
    width: i32,
) -> Result<(), WideFault> {
    let len = text_len(buf, *t) as i64;
    if len < width as i64 {
        let count = (width as i64 - len) as usize;
        if count > *t {
            return Err(WideFault::FieldOverflow);
        }
        for _ in 0..count {
            push_left(buf, t, unit)?;
        }
    }
    Ok(())
}

/// `UStr_FormatUInt` (0x3dbfd8): the digits of `v` written backwards from `*t`.
fn format_uint(
    buf: &mut [u16; BUF_UNITS],
    t: &mut usize,
    mut v: u32,
    base: u32,
    digits: &[u16; 16],
) -> Result<(), WideFault> {
    if v == 0 {
        return push_left(buf, t, digits[0]);
    }
    loop {
        push_left(buf, t, digits[(v % base) as usize])?;
        v /= base;
        if v == 0 {
            return Ok(());
        }
    }
}

/// `UStr_FormatNumberField(&dst, value, base, flags, width, prec, digits)`: append the field
/// for the double `val` to `out`.
fn number(
    out: &mut Vec<u16>,
    val: u64,
    base: u32,
    flags: u32,
    width: i32,
    prec: i32,
    digits: &[u16; 16],
) -> Result<(), WideFault> {
    let mut buf = [0u16; BUF_UNITS];
    let mut t = BUF_UNITS - 1;
    if flags & 0x40 != 0 {
        format_float(&mut buf, &mut t, val, prec)?;
    } else if flags & 0x20 != 0 {
        format_uint(&mut buf, &mut t, soft::fixunsdfsi(val), base, digits)?;
    } else {
        // `UStr_FormatInt`: the absolute value of the truncated integer.
        let magnitude = soft::fixdfsi(val).unsigned_abs();
        format_uint(&mut buf, &mut t, magnitude, base, digits)?;
    }
    // The zero padding goes in before the sign: `%05d` of -42 is `-00042`.
    if flags & 0x18 == 0x08 {
        pad_left(&mut buf, &mut t, 0x30, width)?;
    }
    if base == 10 && flags & 0x20 == 0 {
        let cmp = soft::cmpdf2(val, 0);
        if cmp < 0 {
            push_left(&mut buf, &mut t, 0x2d)?;
        }
        if cmp > 0 && flags & 1 != 0 {
            push_left(&mut buf, &mut t, 0x2b)?;
        }
        if cmp == 0 && flags & 1 != 0 {
            push_left(&mut buf, &mut t, 0x20)?;
        }
        if cmp >= 0 && flags & 5 == 4 {
            push_left(&mut buf, &mut t, 0x20)?;
        }
    }
    if base == 8 && flags & 2 != 0 {
        push_left(&mut buf, &mut t, 0x30)?;
    }
    if base == 16 && flags & 2 != 0 {
        push_left(&mut buf, &mut t, 0x78)?;
        push_left(&mut buf, &mut t, 0x30)?;
    }
    if flags & 0x10 == 0 {
        let pad = if flags & 8 != 0 { 0x30 } else { 0x20 };
        pad_left(&mut buf, &mut t, pad, width)?;
    }
    let len = text_len(&buf, t);
    let right_pad = if flags & 0x10 != 0 && (len as i64) < width as i64 {
        (width as i64 - len as i64) as usize
    } else {
        0
    };
    if right_pad > LEFT_PAD_LIMIT {
        return Err(WideFault::FieldOverflow);
    }
    out.extend_from_slice(&buf[t..t + len]);
    out.resize(out.len() + right_pad, 0x20);
    Ok(())
}

// --- The float digits (UStr_FormatFloat 0x3dc068 over fcvt 0x418d48). --------------------------

/// `UStr_FormatFloat(text, v, prec)`: `fcvt(v, prec, &exp, &sign)`, then `exp + prec + 1` units
/// written backwards from `*t`: the digits with a `.` before the last `prec` of them.
fn format_float(
    buf: &mut [u16; BUF_UNITS],
    t: &mut usize,
    val: u64,
    prec: i32,
) -> Result<(), WideFault> {
    let (mut digits, exp) = fcvt_digits(val, prec);
    let total = exp.wrapping_add(prec);
    let count = total.wrapping_add(1);
    if count == 0 {
        return Ok(());
    }
    // One unit per round. A negative count runs the 32-bit counter around: more than any buffer.
    if count < 0 || count as usize > *t {
        return Err(WideFault::FieldOverflow);
    }
    // `fcvtbuf` pads the digits with '0' up to `ndigits` (now bounded by the check above).
    if (digits.len() as i64) < prec as i64 {
        digits.resize(prec as usize, b'0');
    }
    let len = digits.len() as i32;
    let mut k = 0i32;
    for i in 0..count {
        if i == prec {
            push_left(buf, t, 0x2e)?;
        } else {
            let pos = total - k;
            let byte = if len < pos {
                b'0'
            } else if pos >= 1 {
                digits[(pos - 1) as usize]
            } else {
                BYTE_BEFORE_DIGITS
            };
            push_left(buf, t, byte as i8 as i16 as u16)?;
            k += 1;
        }
    }
    Ok(())
}

/// `fcvt` before the padding: `fcvtbuf` runs `_dtoa_r` in mode 2 for `-1 < v < 1` (that many
/// significant digits) and mode 3 otherwise (that many digits after the point); the sign is
/// dropped (`UStr_FormatFloat` never reads it). Returns the digit text and `decpt`.
fn fcvt_digits(v: u64, ndigits: i32) -> (Vec<u8>, i32) {
    let mode = if soft::cmpdf2(v, ONE) < 0 && soft::cmpdf2(v, MINUS_ONE) > 0 {
        2
    } else {
        3
    };
    dtoa_digits(v & !SIGN, mode, ndigits)
}

/// `_dtoa_r(d, mode, ndigits, &decpt, ..)` for mode 2 and 3 and `d` already unsigned. Every
/// path of the old body (the floating-point quick path, the small-integer path, the bigint path)
/// returns the digits of the exact value rounded half-even at the last wanted digit with the
/// trailing zeros removed, so the exact value is computed here on a bigint.
fn dtoa_digits(d: u64, mode: u32, ndigits: i32) -> (Vec<u8>, i32) {
    if (d >> 32) as u32 & 0x7ff0_0000 == 0x7ff0_0000 {
        let text: &[u8] = if d & MASK52 != 0 { b"NaN" } else { b"Infinity" };
        return (text.to_vec(), DECPT_SPECIAL);
    }
    // The zero test is `__cmpdf2(d, 0)`, which flushes denormals.
    if soft::cmpdf2(d, 0) == 0 {
        return (b"0".to_vec(), 1);
    }
    let exp_field = ((d >> 52) & 0x7ff) as i32;
    let m = (d & MASK52) | (1 << 52);
    let e = exp_field - 1075;
    let (k, mut b, s) = decimal_exponent(d, m, e);
    // The digits wanted: mode 2 counts significant digits, mode 3 digits after the point.
    let wanted = if mode == 2 {
        if ndigits > 0 {
            ndigits
        } else {
            1
        }
    } else {
        ndigits.wrapping_add(k).wrapping_add(1)
    };
    if wanted < 0 {
        // "No digits, fcvt style".
        return (Vec::new(), ndigits.wrapping_neg());
    }
    if wanted == 0 {
        let mut five_s = s.clone();
        five_s.mul_small(5);
        if b.cmp(&five_s) != Ordering::Greater {
            return (Vec::new(), ndigits.wrapping_neg());
        }
        return (b"1".to_vec(), k + 2);
    }
    let wanted = wanted as usize;
    let mut digits: Vec<u8> = Vec::new();
    let mut last = 0u8;
    let mut exact = false;
    for i in 1..=wanted {
        last = 0;
        while b.cmp(&s) != Ordering::Less {
            b.sub_assign(&s);
            last += 1;
        }
        digits.push(b'0' + last);
        if b.is_zero() {
            exact = true;
            break;
        }
        if i < wanted {
            b.mul_small(10);
        }
    }
    let mut decpt = k + 1;
    let round_up = if exact {
        false
    } else {
        b.shl(1);
        match b.cmp(&s) {
            Ordering::Greater => true,
            Ordering::Equal => last & 1 != 0,
            Ordering::Less => false,
        }
    };
    if round_up {
        while digits.last() == Some(&b'9') {
            digits.pop();
        }
        match digits.last_mut() {
            Some(last_digit) => *last_digit += 1,
            None => {
                digits.push(b'1');
                decpt += 1;
            }
        }
    } else {
        while digits.last() == Some(&b'0') {
            digits.pop();
        }
    }
    (digits, decpt)
}

/// `k` with `10^k <= v < 10^(k+1)` for `v = m * 2^e`, and `b / s = v / 10^k` (in `[1, 10)`).
fn decimal_exponent(d: u64, m: u64, e: i32) -> (i32, Big, Big) {
    let mut k = f64::from_bits(d).log10().floor() as i32;
    loop {
        let mut b = Big::from_u64(m);
        if e > 0 {
            b.shl(e as u32);
        }
        if k < 0 {
            b.mul_pow10(k.unsigned_abs());
        }
        let mut s = Big::from_u64(1);
        if e < 0 {
            s.shl(e.unsigned_abs());
        }
        if k > 0 {
            s.mul_pow10(k as u32);
        }
        if b.cmp(&s) == Ordering::Less {
            k -= 1;
            continue;
        }
        let mut ten_s = s.clone();
        ten_s.mul_small(10);
        if b.cmp(&ten_s) != Ordering::Less {
            k += 1;
            continue;
        }
        return (k, b, s);
    }
}

/// A natural number, 32-bit limbs, least significant first, no leading zero limbs.
#[derive(Clone, Debug)]
struct Big(Vec<u32>);

impl Big {
    fn from_u64(x: u64) -> Big {
        let mut b = Big(vec![x as u32, (x >> 32) as u32]);
        b.trim();
        b
    }

    fn trim(&mut self) {
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
    }

    fn is_zero(&self) -> bool {
        self.0.is_empty()
    }

    fn mul_small(&mut self, m: u32) {
        let mut carry = 0u64;
        for limb in self.0.iter_mut() {
            let p = *limb as u64 * m as u64 + carry;
            *limb = p as u32;
            carry = p >> 32;
        }
        if carry != 0 {
            self.0.push(carry as u32);
        }
    }

    fn mul_pow10(&mut self, mut n: u32) {
        while n >= 9 {
            self.mul_small(1_000_000_000);
            n -= 9;
        }
        if n > 0 {
            self.mul_small(10u32.pow(n));
        }
    }

    fn shl(&mut self, n: u32) {
        if self.is_zero() {
            return;
        }
        let bits = n % 32;
        if bits != 0 {
            let mut carry = 0u32;
            for limb in self.0.iter_mut() {
                let next = (*limb << bits) | carry;
                carry = *limb >> (32 - bits);
                *limb = next;
            }
            if carry != 0 {
                self.0.push(carry);
            }
        }
        let words = (n / 32) as usize;
        if words > 0 {
            let mut v = vec![0u32; words];
            v.extend_from_slice(&self.0);
            self.0 = v;
        }
    }

    fn cmp(&self, other: &Big) -> Ordering {
        self.0
            .len()
            .cmp(&other.0.len())
            .then_with(|| self.0.iter().rev().cmp(other.0.iter().rev()))
    }

    /// `self -= other`; `other <= self`.
    fn sub_assign(&mut self, other: &Big) {
        let mut borrow = 0i64;
        for (i, limb) in self.0.iter_mut().enumerate() {
            let o = other.0.get(i).copied().unwrap_or(0) as i64;
            let mut v = *limb as i64 - o - borrow;
            borrow = 0;
            if v < 0 {
                v += 1 << 32;
                borrow = 1;
            }
            *limb = v as u32;
        }
        self.trim();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    enum Slot {
        Int(u32),
        Double(f64),
        Wide(Option<&'static str>),
        Ascii(Option<&'static [u8]>),
        Count,
    }

    struct Args {
        slots: VecDeque<Slot>,
        stored: Vec<u32>,
    }

    impl WideSource for Args {
        fn int(&mut self) -> u32 {
            match self.slots.pop_front() {
                Some(Slot::Int(v)) => v,
                _ => panic!("the format asked for an int slot"),
            }
        }
        fn double(&mut self) -> u64 {
            match self.slots.pop_front() {
                Some(Slot::Double(v)) => v.to_bits(),
                _ => panic!("the format asked for a double slot"),
            }
        }
        fn wide_string(&mut self) -> Option<Vec<u16>> {
            match self.slots.pop_front() {
                Some(Slot::Wide(s)) => s.map(|s| s.encode_utf16().collect()),
                _ => panic!("the format asked for a wide string slot"),
            }
        }
        fn ascii_string(&mut self) -> Option<Vec<u8>> {
            match self.slots.pop_front() {
                Some(Slot::Ascii(s)) => s.map(|s| s.to_vec()),
                _ => panic!("the format asked for an ascii string slot"),
            }
        }
        fn store_count(&mut self, count: u32) {
            match self.slots.pop_front() {
                Some(Slot::Count) => self.stored.push(count),
                _ => panic!("the format asked for a count slot"),
            }
        }
    }

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// Run `fmt` over `slots`; every slot must be consumed.
    fn go(fmt: &str, slots: Vec<Slot>) -> (WideFormatted, Vec<u32>) {
        let mut args = Args {
            slots: slots.into(),
            stored: Vec::new(),
        };
        let r = format_wide(&u(fmt), &mut args);
        if r.fault.is_none() {
            assert!(args.slots.is_empty(), "{fmt:?} left slots");
        }
        (r, args.stored)
    }

    /// The text the format produces, asserting no fault.
    fn text(fmt: &str, slots: Vec<Slot>) -> String {
        let (r, _) = go(fmt, slots);
        assert_eq!(r.fault, None, "{fmt:?}");
        assert_eq!(r.result as usize, r.units.len() + 1, "{fmt:?}");
        String::from_utf16(&r.units).unwrap()
    }

    fn i(v: i32) -> Slot {
        Slot::Int(v as u32)
    }

    fn d(v: f64) -> Slot {
        Slot::Double(v)
    }

    #[test]
    fn literals_and_result() {
        let (r, _) = go("abc", vec![]);
        assert_eq!(r.units, u("abc"));
        assert_eq!(r.result, 4);
        assert_eq!(r.fault, None);
        let (r, _) = go("", vec![]);
        assert!(r.units.is_empty());
        assert_eq!(r.result, 1);
    }

    #[test]
    fn percent_and_unknown_conversions() {
        assert_eq!(text("100%%", vec![]), "100%");
        assert_eq!(text("%z", vec![]), "z");
        // `l` is a conversion character of its own (no length modifiers): copied, no slot used.
        assert_eq!(text("%ld", vec![]), "ld");
        // `.0`: `0` is not in `1..9`, so the precision stays 6 and `0` is the conversion.
        assert_eq!(text("%.0d", vec![]), "0d");
        // A lone `.` leaves the precision alone and `d` is the conversion.
        assert_eq!(text("%.d", vec![i(7)]), "7");
    }

    #[test]
    fn chars() {
        assert_eq!(text("%c", vec![i(0x41)]), "A");
        let (r, _) = go("%c", vec![Slot::Int(0x1_2341)]);
        assert_eq!(r.units, vec![0x2341]);
        // `%C` goes through a signed `char`.
        let (r, _) = go("%C", vec![i(0xe9)]);
        assert_eq!(r.units, vec![0xffe9]);
        assert_eq!(text("%C", vec![i(0x41)]), "A");
    }

    #[test]
    fn strings() {
        assert_eq!(text("%s", vec![Slot::Wide(Some("hi"))]), "hi");
        assert_eq!(text("[%s]", vec![Slot::Wide(Some(""))]), "[]");
        assert_eq!(text("%s", vec![Slot::Wide(None)]), "(null)");
        // Width and precision are ignored by `%s`.
        assert_eq!(text("%5.1s", vec![Slot::Wide(Some("ab"))]), "ab");
        // `%S` copies signed bytes.
        let (r, _) = go("%S", vec![Slot::Ascii(Some(&[0x41, 0xff]))]);
        assert_eq!(r.units, vec![0x41, 0xffff]);
        assert_eq!(text("%S", vec![Slot::Ascii(None)]), "(null)");
        assert_eq!(text("%S!", vec![Slot::Ascii(Some(b"ok"))]), "ok!");
    }

    #[test]
    fn count_store() {
        let (r, stored) = go("ab%ncd", vec![Slot::Count]);
        assert_eq!(r.units, u("abcd"));
        assert_eq!(stored, vec![2]);
        let (r, stored) = go(
            "%d%n|%s%n",
            vec![i(12345), Slot::Count, Slot::Wide(None), Slot::Count],
        );
        assert_eq!(r.units, u("12345|(null)"));
        assert_eq!(stored, vec![5, 12]);
    }

    #[test]
    fn decimal_fields() {
        let rows: &[(&str, i32, &str)] = &[
            ("%d", 42, "42"),
            ("%d", -42, "-42"),
            ("%d", 0, "0"),
            ("%i", -7, "-7"),
            ("%d", i32::MIN, "-2147483648"),
            ("%d", i32::MAX, "2147483647"),
            ("%5d", 42, "   42"),
            ("%-5d|", 42, "42   |"),
            ("%05d", 42, "00042"),
            // The zero padding is applied before the sign.
            ("%05d", -42, "-00042"),
            // `-` cancels the zero padding.
            ("%-05d|", 42, "42   |"),
            ("%+d", 5, "+5"),
            // A zero with `+` gets a space, not a plus.
            ("%+d", 0, " 0"),
            ("% d", 5, " 5"),
            ("% d", 0, " 0"),
            ("% d", -5, "-5"),
            ("% +d", 5, "+5"),
            ("%+5d", 3, "   +3"),
            ("%+05d", 3, "+00003"),
            ("%3d", 12345, "12345"),
        ];
        for &(f, v, want) in rows {
            assert_eq!(text(f, vec![i(v)]), want, "{f} {v}");
        }
    }

    #[test]
    fn unsigned_hex_octal_fields() {
        let rows: &[(&str, i32, &str)] = &[
            ("%u", 7, "7"),
            ("%u", 0x7fff_ffff, "2147483647"),
            // The int goes through a double and `__fixunsdfsi`, which gives 0 for a negative.
            ("%u", -1, "0"),
            ("%x", -1, "0"),
            ("%x", i32::MIN, "0"),
            ("%x", 255, "ff"),
            ("%X", 255, "FF"),
            ("%x", 0, "0"),
            ("%x", 0x7fff_ffff, "7fffffff"),
            ("%#x", 255, "0xff"),
            ("%#X", 255, "0xFF"),
            ("%#x", 0, "0x0"),
            ("%o", 8, "10"),
            ("%#o", 8, "010"),
            ("%#o", 0, "00"),
            ("%08x", 255, "000000ff"),
            // Zero padding first, then the prefix on top.
            ("%#08x", 255, "0x000000ff"),
            ("%8x", 255, "      ff"),
            ("%-8x|", 255, "ff      |"),
            ("%+u", 5, "5"),
            ("% u", 5, "5"),
        ];
        for &(f, v, want) in rows {
            assert_eq!(text(f, vec![i(v)]), want, "{f} {v}");
        }
    }

    #[test]
    fn pointer_fields() {
        let rows: &[(&str, i32, &str)] = &[
            ("%p", 0x1234, "00001234"),
            ("%P", 0xabc, "00000ABC"),
            ("%p", 0, "00000000"),
            // The width is forced to 8.
            ("%3p", 5, "00000005"),
            ("%20p", 5, "00000005"),
            ("%#p", 0x1234, "0x00001234"),
            // `-` cancels the zero padding and left-aligns to 8.
            ("%-p|", 0x12, "12      |"),
        ];
        for &(f, v, want) in rows {
            assert_eq!(text(f, vec![i(v)]), want, "{f} {v}");
        }
    }

    #[test]
    fn e_and_g_format_the_truncated_integer() {
        let rows: &[(&str, f64, &str)] = &[
            ("%e", 3.7, "3"),
            ("%e", -3.7, "-3"),
            ("%E", 0.5, "0"),
            ("%g", 1e10, "2147483647"),
            ("%G", -1e10, "-2147483648"),
            ("%+e", 2.0, "+2"),
            ("%5e", 2.5, "    2"),
            ("%-5g|", 2.5, "2    |"),
            ("%05e", -2.5, "-00002"),
        ];
        for &(f, v, want) in rows {
            assert_eq!(text(f, vec![d(v)]), want, "{f} {v}");
        }
        // NaN compares as "greater" (`__cmpdf2` gives 1) and truncates to 0.
        assert_eq!(text("%+e", vec![d(f64::NAN)]), "+0");
    }

    #[test]
    fn float_fields() {
        let rows: &[(&str, f64, &str)] = &[
            ("%f", 1.5, "1.500000"),
            ("%f", -1.5, "-1.500000"),
            ("%.2f", 3.14159, "3.14"),
            ("%f", 0.0, "0.000000"),
            ("%f", -0.0, "0.000000"),
            ("%f", 100.0, "100.000000"),
            // Ties go to the even digit (exact value, half-even).
            ("%.1f", 2.25, "2.2"),
            ("%.1f", 2.75, "2.8"),
            ("%+.1f", 1.25, "+1.2"),
            // Below one `fcvt` counts significant digits (mode 2) and the point comes first.
            ("%f", 0.5, ".500000"),
            ("%.2f", 0.5, ".50"),
            ("%.1f", 0.25, ".2"),
            ("%.1f", 0.75, ".8"),
            // A carry into a new digit.
            ("%.1f", 9.99, "10.0"),
            ("%.1f", 123456789.0, "123456789.0"),
            ("%08.2f", 3.14159, "00003.14"),
            ("%08.2f", -3.14159, "-00003.14"),
            ("%10.2f", 3.14159, "      3.14"),
            ("%-10.2f|", 3.14159, "3.14      |"),
            ("%+f", 2.0, "+2.000000"),
            ("% f", 2.0, " 2.000000"),
        ];
        for &(f, v, want) in rows {
            assert_eq!(text(f, vec![d(v)]), want, "{f} {v}");
        }
    }

    #[test]
    fn float_precision_zero_keeps_the_point() {
        // `%.0f` is not precision 0 (`0` is the conversion there); `%.*f` with 0 is.
        for (v, want) in [
            (2.5, "2."),
            (3.5, "4."),
            (12.5, "12."),
            (0.5, "."),
            (0.0, "0."),
        ] {
            assert_eq!(text("%.*f", vec![i(0), d(v)]), want, "{v}");
        }
        assert_eq!(text("%.0f", vec![]), "0f");
    }

    #[test]
    fn float_large_exponents() {
        let want = format!("1{}.", "0".repeat(22));
        assert_eq!(text("%.*f", vec![i(0), d(1e22)]), want);
        let want = format!("1{}.", "0".repeat(10));
        assert_eq!(text("%.*f", vec![i(0), d(1e10)]), want);
        // 2^53 + 2 and a value just under 2^63: exact digits, not a shortest round trip.
        assert_eq!(
            text("%.*f", vec![i(0), d(9007199254740994.0)]),
            "9007199254740994."
        );
        assert_eq!(
            text("%.1f", vec![d(9223372036854774784.0)]),
            "9223372036854774784.0"
        );
        // 100 digits after the point of one half: the point, the 5, 99 zeros.
        let want = format!(".5{}", "0".repeat(99));
        assert_eq!(text("%.100f", vec![d(0.5)]), want);
    }

    #[test]
    fn float_below_a_tenth_reads_the_byte_before_the_digits() {
        // exp + prec < 0 .. 0 with no point in range: the leftmost unit is `digits[-1]`, a NUL, so
        // the text is empty.
        let (r, _) = go("%f", vec![d(0.05)]);
        assert_eq!(r.fault, None);
        assert!(r.units.is_empty());
        let (r, _) = go("[%.1f]", vec![d(0.01)]);
        assert_eq!(r.units, u("[]"));
        // The sign and the padding are still added in front of the empty text.
        assert_eq!(text("%5f", vec![d(-0.05)]), "    -");
    }

    #[test]
    fn star_width_and_precision() {
        assert_eq!(text("%*d", vec![i(5), i(42)]), "   42");
        // A negative width pads nothing.
        assert_eq!(text("%*d", vec![i(-5), i(42)]), "42");
        assert_eq!(text("%-*d|", vec![i(5), i(42)]), "42   |");
        assert_eq!(text("%.*f", vec![i(2), d(3.14159)]), "3.14");
        assert_eq!(text("%*.*f", vec![i(8), i(2), d(3.14159)]), "    3.14");
        assert_eq!(text("%5.2f|%3d", vec![d(1.0), i(7)]), " 1.00|  7");
    }

    #[test]
    fn digits_wrap_in_32_bits() {
        // 3000000000 wraps around to a negative width: nothing is padded.
        assert_eq!(text("%3000000000d", vec![i(1)]), "1");
        // 4294967302 = 2^32 + 6 wraps to 6.
        assert_eq!(text("%4294967302d", vec![i(1)]), "     1");
    }

    #[test]
    fn field_widths_at_the_buffer_edge() {
        let (r, _) = go("%127d", vec![i(1)]);
        assert_eq!(r.fault, None);
        assert_eq!(r.units.len(), 127);
        assert_eq!(*r.units.last().unwrap(), 0x31);
        let (r, _) = go("ab%128d", vec![i(1)]);
        assert_eq!(r.fault, Some(WideFault::FieldOverflow));
        assert_eq!(r.units, u("ab"));
        let (r, _) = go("%200d", vec![i(1)]);
        assert_eq!(r.fault, Some(WideFault::FieldOverflow));
        // Zero padding to 127 units leaves no room for the sign.
        let (r, _) = go("%0127d", vec![i(-1)]);
        assert_eq!(r.fault, Some(WideFault::FieldOverflow));
        let (r, _) = go("%0126d", vec![i(-1)]);
        assert_eq!(r.fault, None);
        assert_eq!(r.units.len(), 127);
        // A left-aligned field pads in `dst`, not in the buffer.
        let (r, _) = go("%-130d|", vec![i(5)]);
        assert_eq!(r.fault, None);
        assert_eq!(r.units.len(), 131);
        assert_eq!(r.units[0], 0x35);
        assert_eq!(r.units[130], 0x7c);
    }

    #[test]
    fn float_fields_that_do_not_fit() {
        for v in [1e300, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            let (r, _) = go("x%f", vec![d(v)]);
            assert_eq!(r.fault, Some(WideFault::FieldOverflow), "{v}");
            assert_eq!(r.units, u("x"));
        }
        let (r, _) = go("%.200f", vec![d(1.5)]);
        assert_eq!(r.fault, Some(WideFault::FieldOverflow));
        let (r, _) = go("%.126f", vec![d(1.5)]);
        assert_eq!(r.fault, Some(WideFault::FieldOverflow));
        // 1 + point + 125 digits = 127 units fits.
        let (r, _) = go("%.125f", vec![d(1.5)]);
        assert_eq!(r.fault, None);
        assert_eq!(r.units.len(), 127);
    }

    #[test]
    fn format_overrun() {
        let (r, _) = go("abc%", vec![]);
        assert_eq!(r.fault, Some(WideFault::FormatOverrun));
        // The old loop copies the NUL as the "conversion" before it reads on.
        assert_eq!(r.units, vec![0x61, 0x62, 0x63, 0]);
        let (r, _) = go("%", vec![]);
        assert_eq!(r.fault, Some(WideFault::FormatOverrun));
        assert_eq!(r.units, vec![0]);
        for f in ["%5", "%-", "%.", "%.3", "%+05"] {
            let (r, _) = go(f, vec![]);
            assert_eq!(r.fault, Some(WideFault::FormatOverrun), "{f}");
        }
    }

    #[test]
    fn digit_tables() {
        assert_eq!(LOWER.to_vec(), u("0123456789abcdef"));
        assert_eq!(UPPER.to_vec(), u("0123456789ABCDEF"));
    }

    #[test]
    fn digits_of_the_exact_value() {
        // 0.1 is 0.1000000000000000055511151231257827...: 20 digits show it.
        assert_eq!(text("%.20f", vec![d(0.1)]), ".10000000000000000555");
        // 1/3 to 17 digits after the point.
        assert_eq!(text("%.17f", vec![d(1.0 / 3.0)]), ".33333333333333331");
        // Round half even on the exact value, not on the printed one: 0.125 is exact.
        assert_eq!(text("%.2f", vec![d(0.125)]), ".12");
        assert_eq!(text("%.2f", vec![d(0.375)]), ".38");
        assert_eq!(text("%.2f", vec![d(2.675)]), "2.67");
    }

    #[test]
    fn dtoa_special_cases() {
        // Mode 3 with a negative precision: no digits, or one digit past half a unit.
        assert_eq!(dtoa_digits(1234.0f64.to_bits(), 3, -4), (Vec::new(), 4));
        assert_eq!(dtoa_digits(5000.0f64.to_bits(), 3, -4), (Vec::new(), 4));
        assert_eq!(dtoa_digits(5001.0f64.to_bits(), 3, -4), (b"1".to_vec(), 5));
        assert_eq!(dtoa_digits(1234.0f64.to_bits(), 3, -2), (b"12".to_vec(), 4));
        // Mode 2 with a non-positive count asks for one digit.
        assert_eq!(dtoa_digits(0.25f64.to_bits(), 2, 0), (b"2".to_vec(), 0));
        // Denormals are zero for `__cmpdf2`, so zero for the digit generator.
        assert_eq!(dtoa_digits(1, 3, 6), (b"0".to_vec(), 1));
        assert_eq!(dtoa_digits(0, 3, 6), (b"0".to_vec(), 1));
        assert_eq!(
            dtoa_digits(f64::INFINITY.to_bits(), 3, 6),
            (b"Infinity".to_vec(), 9999)
        );
        assert_eq!(
            dtoa_digits(f64::NAN.to_bits() & !SIGN, 3, 6),
            (b"NaN".to_vec(), 9999)
        );
        // The largest and smallest normal doubles have exact digits.
        let (digits, decpt) = dtoa_digits(f64::MAX.to_bits(), 3, 0);
        assert_eq!(decpt, 309);
        assert!(digits.starts_with(b"17976931348623157"));
        let (digits, decpt) = dtoa_digits(f64::MIN_POSITIVE.to_bits(), 2, 17);
        assert_eq!(decpt, -307);
        assert_eq!(digits, b"22250738585072014".to_vec());
    }

    #[test]
    fn bigint_helpers() {
        let mut a = Big::from_u64(u64::MAX);
        a.mul_small(10);
        a.shl(35);
        let mut b = Big::from_u64(1);
        b.shl(35 + 67);
        assert_eq!(a.cmp(&b), Ordering::Greater);
        a.sub_assign(&b);
        // (2^64 - 1) * 10 * 2^35 - 2^102
        let mut want = Big::from_u64(u64::MAX);
        want.mul_small(10);
        want.shl(35);
        let mut two102 = Big::from_u64(1);
        two102.shl(102);
        want.sub_assign(&two102);
        assert_eq!(a.cmp(&want), Ordering::Equal);
        let mut p = Big::from_u64(1);
        p.mul_pow10(20);
        // 10^20 = 0x5_6BC75E2D_63100000
        assert_eq!(p.0, vec![0x6310_0000, 0x6bc7_5e2d, 0x5]);
    }
}
