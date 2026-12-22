//! `_mbtowc_r` (0x418958): how the engine steps over the literal runs of a format.

use crate::Charset;

/// The JIS shift-sequence state machine: `[state][class]` action and next-state tables
/// (`JIS_ACTIONS` 0x454af8, `JIS_STATES` 0x454948; 9 classes per row, rows 0..=9; 10 and 11 are
/// the terminal states only terminal actions lead to).
const JIS_ACTIONS: [[u8; 9]; 10] = [
    [5, 0, 0, 0, 0, 0, 6, 0, 0],
    [0, 5, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 4, 4, 0, 0, 0, 0],
    [5, 5, 5, 5, 5, 5, 7, 5, 7],
    [7, 5, 5, 5, 5, 5, 7, 5, 7],
    [5, 2, 2, 2, 2, 2, 7, 2, 2],
    [7, 7, 5, 7, 7, 7, 7, 7, 7],
    [7, 7, 7, 7, 5, 5, 7, 7, 7],
    [7, 7, 5, 7, 7, 7, 7, 7, 7],
    [7, 7, 7, 7, 1, 1, 7, 7, 7],
];
const JIS_STATES: [[u8; 9]; 10] = [
    [1, 10, 10, 10, 10, 10, 10, 10, 10],
    [10, 2, 10, 10, 10, 10, 10, 10, 10],
    [10, 10, 10, 3, 3, 10, 10, 10, 10],
    [6, 4, 4, 4, 4, 4, 11, 4, 11],
    [11, 5, 5, 5, 5, 5, 11, 5, 11],
    [8, 10, 10, 10, 10, 10, 11, 10, 10],
    [11, 11, 7, 11, 11, 11, 11, 11, 11],
    [11, 11, 11, 11, 0, 0, 11, 11, 11],
    [11, 11, 9, 11, 11, 11, 11, 11, 11],
    [11, 11, 11, 11, 10, 10, 11, 11, 11],
];

/// The JIS shift-sequence class of a byte (the column of the state tables).
fn jis_class(ch: u32) -> usize {
    // The class of everything else: printable ASCII is 7, the rest 8.
    let other = |ch: u32| {
        let d = ch.wrapping_sub(0x21) as i32 as i64 as u64;
        if 0x5d < d {
            8
        } else {
            7
        }
    };
    if ch == 0x28 {
        return 2; // '('
    }
    if ch < 41 {
        if ch == 0x1b {
            return 0; // ESC
        }
        if ch >= 28 {
            if ch == 0x24 {
                return 1; // '$'
            }
        } else if ch == 0 {
            return 6;
        }
        other(ch)
    } else {
        if ch == 0x42 {
            return 4; // 'B'
        }
        if ch < 67 {
            if ch == 0x40 {
                return 3; // '@'
            }
        } else if ch == 0x4a {
            return 5; // 'J'
        }
        other(ch)
    }
}

/// `int _mbtowc_r(r, wchar_t *pwc, const char *s, size_t n, mbstate_t *state)`: decode the
/// character at `fmt[pos..]` (bytes past the end read as the NUL terminator). Returns the bytes
/// used (-1 invalid or incomplete, 0 at the end) and the halfword the engine reads back from its
/// `wchar_t` slot (only meaningful when the count is positive). `state` is the JIS shift state
/// (0 or 1), kept by the caller for the whole format.
pub(crate) fn mbtowc(
    charset: Charset,
    fmt: &[u8],
    pos: usize,
    n: u32,
    state: &mut u32,
) -> (i32, u16) {
    let at = |i: usize| fmt.get(i).copied().unwrap_or(0) as u32;
    let single = || {
        let b = at(pos);
        ((b != 0) as i32, b as u16)
    };
    let two = |s: usize| (2, ((at(s) << 8).wrapping_add(at(s + 1))) as u16);
    if n == 0 {
        return (-1, 0);
    }
    match charset {
        Charset::SingleByte => single(),
        Charset::ShiftJis => {
            // lead 0x81..0x9f or 0xe0..0xef, trail 0x40..0x7e or 0x80..0xfc
            let lead = at(pos);
            if !((0x81..=0x9f).contains(&lead) || (0xe0..=0xef).contains(&lead)) {
                return single();
            }
            let trail = at(pos + 1);
            if n < 2 {
                return (-1, 0);
            }
            if (0x40..=0x7e).contains(&trail) || (0x80..=0xfc).contains(&trail) {
                return two(pos);
            }
            (-1, 0)
        }
        Charset::EucJp => {
            // lead and trail both 0xa1..0xfe
            let lead = at(pos);
            if !(0xa1..=0xfe).contains(&lead) {
                return single();
            }
            let trail = at(pos + 1);
            if n < 2 || !(0xa1..=0xfe).contains(&trail) {
                return (-1, 0);
            }
            two(pos)
        }
        Charset::Jis => {
            let mut row: usize = if *state == 0 { 0 } else { 3 };
            let mut i = 0u32;
            let mut start = pos;
            loop {
                let here = pos + i as usize;
                let class = jis_class(at(here));
                let action = JIS_ACTIONS[row][class];
                row = JIS_STATES[row][class] as usize;
                match action {
                    // JIS_ONE_BYTE (0x418c00)
                    0 => {
                        *state = 0;
                        return ((i + 1) as i32, at(start) as u16);
                    }
                    // JIS_TWO_BYTES (0x418c14)
                    1 => {
                        *state = 0;
                        let (_, wc) = two(start);
                        return ((i + 1) as i32, wc);
                    }
                    // JIS_TWO_BYTES_STATE1 (0x418c20)
                    2 => {
                        *state = 1;
                        let (_, wc) = two(start);
                        return ((start - pos + 2) as i32, wc);
                    }
                    // JIS_ADVANCE (0x418c48)
                    3 | 4 => start = here + 1,
                    // JIS_LOOP (0x418c4c)
                    5 => {}
                    // JIS_RESET_ZERO (0x418bf0)
                    6 => {
                        *state = 0;
                        return (i as i32, 0);
                    }
                    // JIS_INVALID (0x418a00), and any action past the table
                    _ => return (-1, 0),
                }
                i += 1;
                if i >= n {
                    return (-1, 0);
                }
            }
        }
    }
}
