//! Hand-checked cases. Each expected string was derived from the old bodies' algorithm (the
//! float cases by tracing `vfprintf_FloatToStr`, whose digits are not always the correctly
//! rounded ones: `%.1f` of 0.25 is `0.3`). The comparison against the generated twin is the
//! oracle test of `ssx3-game-sys`.

use crate::engine::needs_float;
use crate::float::insert_thousands_sep;
use crate::mbtowc::mbtowc;
use crate::{Charset, CountSize, Locale, Source, format, format_bounded};
use std::collections::VecDeque;

#[derive(Clone)]
enum Slot {
    Int(u64),
    Dbl(f64),
    Str(Option<&'static [u8]>),
    Ptr,
}

#[derive(Default)]
struct Slots {
    slots: VecDeque<Slot>,
    counts: Vec<(u32, CountSize)>,
}

impl Source for Slots {
    fn int(&mut self) -> u64 {
        match self.slots.pop_front() {
            Some(Slot::Int(v)) => v,
            _ => panic!("int slot expected"),
        }
    }
    fn double(&mut self) -> u64 {
        match self.slots.pop_front() {
            Some(Slot::Dbl(v)) => v.to_bits(),
            _ => panic!("double slot expected"),
        }
    }
    fn string(&mut self, max: Option<usize>) -> Option<Vec<u8>> {
        match self.slots.pop_front() {
            Some(Slot::Str(None)) => None,
            Some(Slot::Str(Some(s))) => {
                let mut v: Vec<u8> = s.iter().copied().take_while(|&b| b != 0).collect();
                if let Some(m) = max {
                    v.truncate(m);
                }
                Some(v)
            }
            _ => panic!("string slot expected"),
        }
    }
    fn store_count(&mut self, count: u32, size: CountSize) {
        match self.slots.pop_front() {
            Some(Slot::Ptr) => self.counts.push((count, size)),
            _ => panic!("pointer slot expected"),
        }
    }
}

fn loc() -> Locale {
    Locale {
        charset: Charset::SingleByte,
        mb_cur_max: 1,
        ..Locale::default()
    }
}

fn run_with(locale: &Locale, f: &[u8], slots: Vec<Slot>) -> (Vec<u8>, u32, Vec<(u32, CountSize)>) {
    let mut s = Slots {
        slots: slots.into(),
        counts: Vec::new(),
    };
    let r = format(locale, f, &mut s);
    assert!(s.slots.is_empty(), "unused slots for {:?}", f);
    (r.bytes, r.result, s.counts)
}

fn run(f: &str, slots: Vec<Slot>) -> (String, u32) {
    let (b, r, _) = run_with(&loc(), f.as_bytes(), slots);
    (String::from_utf8(b).unwrap(), r)
}

fn i(v: i64) -> Slot {
    Slot::Int(v as u64)
}

fn d(v: f64) -> Slot {
    Slot::Dbl(v)
}

fn check(f: &str, slots: Vec<Slot>, want: &str) {
    let (got, result) = run(f, slots);
    assert_eq!(got, want, "{f:?}");
    assert_eq!(result as usize, want.len(), "{f:?} result");
}

#[test]
fn literal_text_and_percent() {
    check("hello", vec![], "hello");
    check("", vec![], "");
    check("100%%", vec![], "100%");
    check("a%zb", vec![], "azb");
    check("%3z", vec![], "  z");
}

#[test]
fn format_ending_after_percent() {
    assert_eq!(run("abc%", vec![]), ("abc".to_string(), 3));
    assert_eq!(run("50%", vec![]), ("50".to_string(), 2));
    assert_eq!(run("%5", vec![]), (String::new(), 0));
    assert_eq!(run("x%-", vec![]), ("x".to_string(), 1));
}

#[test]
fn decimal_conversions() {
    check("%d", vec![i(-42)], "-42");
    check("%i", vec![i(7)], "7");
    check(
        "%5d|%-5d|%05d",
        vec![i(42), i(42), i(42)],
        "   42|42   |00042",
    );
    check("%+d % d", vec![i(5), i(5)], "+5  5");
    check("%+d", vec![i(0)], "+0");
    check("%.3d", vec![i(-5)], "-005");
    check("%.3d", vec![i(5)], "005");
    check("%8.3d|", vec![i(5)], "     005|");
    check("%-05d|", vec![i(42)], "42   |");
    check("%05d", vec![i(-42)], "-0042");
    check("%.0d|", vec![i(0)], "|");
    check("%d", vec![Slot::Int(0xffff_ffff)], "-1");
    check("%ld", vec![i(i64::MIN)], "-9223372036854775808");
    check("%lld", vec![i(i64::MAX)], "9223372036854775807");
    check("%qd", vec![i(-1)], "-1");
    check("%D", vec![i(-5)], "-5");
    check("%hd", vec![Slot::Int(0x12345)], "9029");
    check("%hd", vec![Slot::Int(0xffff)], "-1");
    check("%hu", vec![Slot::Int(0xfff1)], "65521");
}

#[test]
fn unsigned_octal_hex() {
    check("%u", vec![Slot::Int(0xffff_ffff)], "4294967295");
    check("%u", vec![i(-1)], "4294967295");
    check("%lu", vec![i(-1)], "18446744073709551615");
    check("%U", vec![i(-1)], "18446744073709551615");
    check(
        "%x %X %#x %#o %o",
        vec![i(255), i(255), i(255), i(8), i(8)],
        "ff FF 0xff 010 10",
    );
    check("%o", vec![i(-1)], "37777777777");
    check("%#o|%#x|%#X", vec![i(0), i(0), i(255)], "0|0|0XFF");
    check("%lx", vec![i(-1)], "ffffffffffffffff");
    check("%x", vec![i(-1)], "ffffffff");
    check("%#.0o|", vec![i(0)], "|");
    check(
        "%#10x|%-#10x|%#010x",
        vec![i(255), i(255), i(255)],
        "      0xff|0xff      |0x000000ff",
    );
    check("%O", vec![i(8)], "10");
}

#[test]
fn pointers() {
    check("%p", vec![Slot::Int(0x1234_abcd)], "0x1234abcd");
    // The pointer slot is loaded sign-extended.
    check("%p", vec![Slot::Int(0x8000_0000)], "0xffffffff80000000");
    check("%p", vec![Slot::Int(0)], "0x0");
}

#[test]
fn characters_and_strings() {
    check("%c%c", vec![i(65), i(0x142)], "AB");
    check("%5c|%-3c|", vec![i(120), i(121)], "    x|y  |");
    let (b, r, _) = run_with(&loc(), b"%c", vec![i(0)]);
    assert_eq!((b, r), (vec![0u8], 1));
    check(
        "%s|%10s|%-10s|%.2s",
        vec![
            Slot::Str(Some(b"abc")),
            Slot::Str(Some(b"abc")),
            Slot::Str(Some(b"abc")),
            Slot::Str(Some(b"abc")),
        ],
        "abc|       abc|abc       |ab",
    );
    check(
        "%s|%.3s|%.9s|%.0s|",
        vec![
            Slot::Str(None),
            Slot::Str(None),
            Slot::Str(None),
            Slot::Str(None),
        ],
        "(null)|(nu|(null)||",
    );
    check("%05s", vec![Slot::Str(Some(b"ab"))], "000ab");
    check("%+s", vec![Slot::Str(Some(b"ab"))], "ab");
    check("%.5s", vec![Slot::Str(Some(b"a\0bcdef"))], "a");
}

#[test]
fn star_width_and_precision() {
    check("%*d|", vec![i(5), i(42)], "   42|");
    check("%*d|", vec![i(-5), i(42)], "42   |");
    check("%.*d", vec![i(3), i(5)], "005");
    check("%.*d", vec![i(-3), i(5)], "5");
    check("%*.*d", vec![i(6), i(3), i(5)], "   005");
    check("%.*s", vec![i(1), Slot::Str(Some(b"xyz"))], "x");
}

#[test]
fn grouping() {
    check("%'d", vec![i(1234567)], "1,234,567");
    check("%'d", vec![i(123)], "123");
    check("%'d", vec![i(1000)], "1,000");
    check("%'d", vec![i(-1000)], "-1,000");
    check("%'u", vec![i(1000000)], "1,000,000");
    check("%'x", vec![i(0x1000)], "1000");
    assert_eq!(insert_thousands_sep(b"1234567").unwrap(), b"1,234,567");
    assert_eq!(insert_thousands_sep(b"123456").unwrap(), b"123,456");
    assert_eq!(insert_thousands_sep(b"1234.5678").unwrap(), b"1,234.5678");
    assert_eq!(insert_thousands_sep(b"1.5e+10"), None);
    assert_eq!(insert_thousands_sep(b""), Some(Vec::new()));
}

#[test]
fn count_stores() {
    let (b, r, c) = run_with(&loc(), b"abc%n", vec![Slot::Ptr]);
    assert_eq!((b, r, c), (b"abc".to_vec(), 3, vec![(3, CountSize::Int)]));
    let (_, _, c) = run_with(&loc(), b"ab%hn", vec![Slot::Ptr]);
    assert_eq!(c, vec![(2, CountSize::Short)]);
    let (_, _, c) = run_with(&loc(), b"abcd%ln", vec![Slot::Ptr]);
    assert_eq!(c, vec![(4, CountSize::Long)]);
    let (_, _, c) = run_with(&loc(), b"a%lln", vec![Slot::Ptr]);
    assert_eq!(c, vec![(1, CountSize::Long)]);
    let (_, _, c) = run_with(&loc(), b"%qn", vec![Slot::Ptr]);
    assert_eq!(c, vec![(0, CountSize::Long)]);
    let (b, r, c) = run_with(&loc(), b"%5d%n", vec![i(1), Slot::Ptr]);
    assert_eq!(
        (b.as_slice(), r, c),
        (&b"    1"[..], 5, vec![(5, CountSize::Int)])
    );
}

#[test]
fn float_dispatch_scan() {
    assert!(!needs_float(b""));
    assert!(!needs_float(b"abc %d %s"));
    assert!(needs_float(b"%f"));
    assert!(needs_float(b"x%5.2f"));
    assert!(needs_float(b"%-+08.3e"));
    assert!(needs_float(b"%G"));
    assert!(needs_float(b"%Lf"));
    assert!(needs_float(b"%%f"));
    // 'l' ends the scan of the flags: `%lf` stays in the integer engine, which prints the 'f'.
    assert!(!needs_float(b"%lf"));
    check("%lf", vec![], "f");
}

#[test]
fn float_basics() {
    check("%f", vec![d(1.5)], "1.500000");
    check("%f", vec![d(-2.5)], "-2.500000");
    check("%f", vec![d(0.0)], "0.000000");
    check("%f", vec![d(-0.0)], "0.000000");
    check("%+f", vec![d(1.5)], "+1.500000");
    check("% f", vec![d(1.5)], " 1.500000");
    check("%+f", vec![d(-1.5)], "-1.500000");
    check("%.2f", vec![d(0.5)], "0.50");
    check("%.1f", vec![d(0.25)], "0.3");
    check("%5.1f", vec![d(3.14159)], "  3.1");
    check("%08.3f", vec![d(3.14159)], "0003.142");
    check("%-8.3f|", vec![d(3.14159)], "3.142   |");
    check("%e", vec![d(1.5)], "1.500000e+00");
    check("%E", vec![d(1.5)], "1.500000E+00");
    check("%e", vec![d(0.0)], "0.000000e+00");
    check("%.2e", vec![d(12345.0)], "1.23e+04");
    check("%'f", vec![d(1234567.5)], "1,234,567.500000");
}

#[test]
fn float_g() {
    check("%g", vec![d(0.5)], "0.5");
    check("%g", vec![d(100.0)], "100");
    check("%g", vec![d(1234.5)], "1234.5");
    check("%g", vec![d(0.0)], "0");
}

#[test]
fn float_classes() {
    check("%f", vec![d(f64::INFINITY)], "Inf");
    check("%f", vec![d(f64::NEG_INFINITY)], "-Inf");
    check("%e", vec![d(f64::NAN)], "NaN");
    check("%g", vec![d(f64::INFINITY)], "Inf");
    check("%8f|", vec![d(f64::NAN)], "     NaN|");
    // A denormal is flushed to zero by the soft-double compare.
    check("%f", vec![d(f64::from_bits(1))], "0.000000");
    check("%f", vec![d(f64::MIN_POSITIVE / 4.0)], "0.000000");
}

#[test]
fn float_argument_order() {
    check(
        "%d %f %s",
        vec![i(1), d(2.5), Slot::Str(Some(b"z"))],
        "1 2.500000 z",
    );
}

fn loc_max(n: u32) -> Locale {
    Locale {
        mb_cur_max: n,
        ..Locale::default()
    }
}

#[test]
fn multibyte_runs() {
    let sjis = |max| Locale {
        charset: Charset::ShiftJis,
        mb_cur_max: max,
        ..Locale::default()
    };
    let (b, r, _) = run_with(&sjis(2), &[0x82, 0xa0, b'%', b'd'], vec![i(7)]);
    assert_eq!((b, r), (vec![0x82, 0xa0, b'7'], 3));
    let (b, r, _) = run_with(&sjis(2), &[b'a', 0x82, 0x25, b'd'], vec![]);
    assert_eq!((b, r), (vec![b'a'], 1));
    let (b, r, _) = run_with(&sjis(1), &[0x82, 0xa0], vec![]);
    assert_eq!((b, r), (vec![], 0));
    let (b, r, _) = run_with(&loc_max(0), b"abc", vec![]);
    assert_eq!((b, r), (vec![], 0));
    let euc = Locale {
        charset: Charset::EucJp,
        mb_cur_max: 2,
        ..Locale::default()
    };
    let (b, r, _) = run_with(&euc, &[0xa4, 0xa2, b'%', b'd'], vec![i(7)]);
    assert_eq!((b, r), (vec![0xa4, 0xa2, b'7'], 3));
    let (b, r, _) = run_with(&euc, &[0xa4, 0x41, b'%', b'd'], vec![]);
    assert_eq!((b, r), (vec![], 0));
    let jis = Locale {
        charset: Charset::Jis,
        mb_cur_max: 8,
        ..Locale::default()
    };
    let (b, r, _) = run_with(&jis, b"ab%dc", vec![i(5)]);
    assert_eq!((b, r), (b"ab5c".to_vec(), 4));
}

#[test]
fn jis_shift_sequence() {
    // ESC $ B starts two-byte mode: the escape and the first character are one call.
    let mut state = 0;
    let got = mbtowc(
        Charset::Jis,
        &[0x1b, b'$', b'B', 0x30, 0x21, b'x'],
        0,
        8,
        &mut state,
    );
    assert_eq!(got, (5, 0x3021));
    assert_eq!(state, 1);
    let mut state = 0;
    assert_eq!(
        mbtowc(
            Charset::Jis,
            &[0x1b, b'$', b'B', 0x30, 0x21],
            0,
            3,
            &mut state
        )
        .0,
        -1
    );
    let mut state = 0;
    assert_eq!(mbtowc(Charset::Jis, b"", 0, 8, &mut state), (0, 0));
}

#[test]
fn overrun_past_the_format_end() {
    let jis = Locale {
        charset: Charset::Jis,
        mb_cur_max: 2,
        ..Locale::default()
    };
    let mut s = Slots::default();
    let r = format(&jis, b"\x1b", &mut s);
    assert!(r.overrun);
    let r = format(&jis, b"ab", &mut s);
    assert!(!r.overrun);
    assert_eq!(r.bytes, b"ab");
    // A lead byte at the very end is an invalid decode, not an overrun.
    let sjis = Locale {
        charset: Charset::ShiftJis,
        mb_cur_max: 2,
        ..Locale::default()
    };
    let r = format(&sjis, &[b'a', 0x82], &mut s);
    assert!(!r.overrun);
}

fn bounded(f: &str, slots: Vec<Slot>, room: u32) -> (String, u32, usize) {
    let mut s = Slots {
        slots: slots.into(),
        counts: Vec::new(),
    };
    let r = format_bounded(&loc(), f.as_bytes(), &mut s, room);
    (String::from_utf8(r.bytes).unwrap(), r.result, s.slots.len())
}

#[test]
fn bounded_room() {
    // Plenty of room: as `format`.
    assert_eq!(bounded("ab%d", vec![i(5)], 10), ("ab5".to_string(), 3, 0));
    // A literal run counts in full; the conversion after it has no room: it ends the format and
    // consumes nothing.
    assert_eq!(
        bounded("abcdef%d", vec![i(5)], 3),
        ("abc".to_string(), 6, 1)
    );
    // A conversion that exactly fills the room reports the room, not its count.
    assert_eq!(
        bounded("%5d%d", vec![i(1), i(2)], 5),
        ("    1".to_string(), 5, 1)
    );
    // A conversion that overflows the room reports the room.
    assert_eq!(bounded("%10d", vec![i(1)], 4), ("    ".to_string(), 4, 0));
    // Room 0: the first conversion ends the format.
    assert_eq!(bounded("x%d", vec![i(1)], 0), (String::new(), 1, 1));
    // Room left after a conversion: it counts normally.
    assert_eq!(
        bounded("%d%d", vec![i(1), i(2)], 3),
        ("12".to_string(), 2, 0)
    );
}

#[test]
fn digit_overflow_flag() {
    let mut s = Slots {
        slots: vec![d(1.5)].into(),
        counts: Vec::new(),
    };
    assert!(!format(&loc(), b"%f", &mut s).digit_overflow);
    let mut s = Slots {
        slots: vec![d(1.5)].into(),
        counts: Vec::new(),
    };
    assert!(format(&loc(), b"%.200f", &mut s).digit_overflow);
}
