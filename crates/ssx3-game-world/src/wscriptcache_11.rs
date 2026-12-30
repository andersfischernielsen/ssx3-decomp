//! `wscriptcache_11` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-11`): the subtitle parser hold and the thirteen `AVSubtitle`
//! field setters from `src/ealib/seg_2AEDC0.cpp`.
//!
//! `AV_ParseSubtitles` (0x003a_f7f0) is installed. Its old `0x240`-byte frame held the token
//! pointer/length tables, the per-token column slots, the field-row offsets and the callee-written
//! scan records of `AV_FindToken` / `AV_ParseIntField` / `AV_ParseJustify`; here the tables and
//! slots are Rust arrays and the three callees are replaced by owned value cores in this file
//! ([`find_token_value`], [`parse_int_field_value`], [`parse_justify_value`], with the whitespace
//! skip as [`skip_whitespace_value`]) that read and write the text buffer exactly as the old
//! callees did (delimiter NULled and restored, including the old "not restored when the index
//! equals the shortened length" quirk) and answer by value. Calls into register-level code stay
//! by address: `strlen` (the 13 token lengths), the allocator slot, `AV_SubtitleInit`, the
//! thirteen `AV_SubtitleSet*` setters, `AV_StrICmp` (justification names) and `strtol`. The one
//! guest buffer: `strtol`'s `endptr` word, 0x10 bytes of lent guest memory (`scratch::lend`) for
//! that one libc call, read back immediately (the C ABI of `strtol`, as in `AV_ParseIntField`'s own port).
//!
//! Installed bodies: the thirteen `AV_SubtitleSet*` setters (0x003b03a8..0x003b0408) are
//! straight-line leaf stores into the `RCMP_AV_SUBTITLE` (`AVSubtitle`) record at offsets `+0x00`
//! through `+0x27` (word stores for the position/size/id/frame/justify/shape fields, byte stores
//! for the `A`/`R`/`G`/`B` colour bytes). The record stays in guest RAM at its real layout and is
//! written through the named field offsets below; the incoming value keeps only the low 32 bits
//! (word) or low 8 bits (byte) as the old stores do, and the pointer keeps only its low 32 bits.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, and
//! incidental register leftovers (the setters leave `v0` as the caller had it; `AV_ParseSubtitles`
//! leaves `v0` undefined, as the old body did), stale argument lanes of the by-address calls,
//! and event delivery inside the parser's loops other than at the three main scan heads (native
//! code charges no cycles, so no event is due in the 60 Hz boundary fixtures). Kernel services:
//! none.

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- `AVSubtitle` (`RCMP_AV_SUBTITLE`) layout. -------------------------------------------------

const SUBTITLE_POS_X: u32 = 0x00;
const SUBTITLE_POS_Y: u32 = 0x04;
const SUBTITLE_WIDTH: u32 = 0x08;
const SUBTITLE_HEIGHT: u32 = 0x0c;
const SUBTITLE_STR_ID: u32 = 0x10;
const SUBTITLE_FRAME_NUMBER: u32 = 0x14;
const SUBTITLE_JUSTIFY_X: u32 = 0x18;
const SUBTITLE_JUSTIFY_Y: u32 = 0x1c;
const SUBTITLE_SHAPE_INDEX: u32 = 0x20;
const SUBTITLE_A: u32 = 0x24;
const SUBTITLE_R: u32 = 0x25;
const SUBTITLE_G: u32 = 0x26;
const SUBTITLE_B: u32 = 0x27;

// --- Setters. ---------------------------------------------------------------------------------

/// `void AV_SubtitleSetX(AVSubtitle* self, int x)` (0x3b03a8): store `x` into `mPosX` at `+0x00`.
pub fn av_subtitle_set_x(c: &mut Cpu, self_: u32, x: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_POS_X), x as u64);
}

/// `void AV_SubtitleSetY(AVSubtitle* self, int y)` (0x3b03b0): store `y` into `mPosY` at `+0x04`.
pub fn av_subtitle_set_y(c: &mut Cpu, self_: u32, y: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_POS_Y), y as u64);
}

/// `void AV_SubtitleSetWidth(AVSubtitle* self, int w)` (0x3b03b8): store `w` into `mWidth` at
/// `+0x08`.
pub fn av_subtitle_set_width(c: &mut Cpu, self_: u32, w: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_WIDTH), w as u64);
}

/// `void AV_SubtitleSetHeight(AVSubtitle* self, int h)` (0x3b03c0): store `h` into `mHeight` at
/// `+0x0c`.
pub fn av_subtitle_set_height(c: &mut Cpu, self_: u32, h: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_HEIGHT), h as u64);
}

/// `void AV_SubtitleSetStringId(AVSubtitle* self, int id)` (0x3b03c8): store `id` into `mStrID`
/// at `+0x10`.
pub fn av_subtitle_set_string_id(c: &mut Cpu, self_: u32, id: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_STR_ID), id as u64);
}

/// `void AV_SubtitleSetFrame(AVSubtitle* self, int frame)` (0x3b03d0): store `frame` into
/// `mFrameNumber` at `+0x14`.
pub fn av_subtitle_set_frame(c: &mut Cpu, self_: u32, frame: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_FRAME_NUMBER), frame as u64);
}

/// `void AV_SubtitleSetJustifyX(AVSubtitle* self, int jx)` (0x3b03d8): store `jx` into
/// `mJustifyX` at `+0x18`.
pub fn av_subtitle_set_justify_x(c: &mut Cpu, self_: u32, jx: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_JUSTIFY_X), jx as u64);
}

/// `void AV_SubtitleSetJustifyY(AVSubtitle* self, int jy)` (0x3b03e0): store `jy` into
/// `mJustifyY` at `+0x1c`.
pub fn av_subtitle_set_justify_y(c: &mut Cpu, self_: u32, jy: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_JUSTIFY_Y), jy as u64);
}

/// `void AV_SubtitleSetShape(AVSubtitle* self, int shape)` (0x3b03e8): store `shape` into
/// `mShapeIndex` at `+0x20`.
pub fn av_subtitle_set_shape(c: &mut Cpu, self_: u32, shape: u32) {
    c.sw(self_.wrapping_add(SUBTITLE_SHAPE_INDEX), shape as u64);
}

/// `void AV_SubtitleSetColor0(AVSubtitle* self, int color)` (0x3b03f0): store the low byte into
/// `mA` at `+0x24`.
pub fn av_subtitle_set_color0(c: &mut Cpu, self_: u32, color: u32) {
    c.sb(self_.wrapping_add(SUBTITLE_A), color as u64);
}

/// `void AV_SubtitleSetColor1(AVSubtitle* self, int color)` (0x3b03f8): store the low byte into
/// `mR` at `+0x25`.
pub fn av_subtitle_set_color1(c: &mut Cpu, self_: u32, color: u32) {
    c.sb(self_.wrapping_add(SUBTITLE_R), color as u64);
}

/// `void AV_SubtitleSetColor2(AVSubtitle* self, int color)` (0x3b0400): store the low byte into
/// `mG` at `+0x26`.
pub fn av_subtitle_set_color2(c: &mut Cpu, self_: u32, color: u32) {
    c.sb(self_.wrapping_add(SUBTITLE_G), color as u64);
}

/// `void AV_SubtitleSetColor3(AVSubtitle* self, int color)` (0x3b0408): store the low byte into
/// `mB` at `+0x27`.
pub fn av_subtitle_set_color3(c: &mut Cpu, self_: u32, color: u32) {
    c.sb(self_.wrapping_add(SUBTITLE_B), color as u64);
}

// --- Guest functions still called by address. --------------------------------------------------

const STRLEN: u32 = 0x0041_6810;
const STRTOL: u32 = 0x0041_e9e0;
const AV_STR_ICMP: u32 = 0x003a_f378;
const AV_SUBTITLE_INIT: u32 = 0x003b_0340;
const AV_SUBTITLE_SET_X_FN: u32 = 0x003b_03a8;
const AV_SUBTITLE_SET_Y_FN: u32 = 0x003b_03b0;
const AV_SUBTITLE_SET_WIDTH_FN: u32 = 0x003b_03b8;
const AV_SUBTITLE_SET_HEIGHT_FN: u32 = 0x003b_03c0;
const AV_SUBTITLE_SET_STRING_ID_FN: u32 = 0x003b_03c8;
const AV_SUBTITLE_SET_FRAME_FN: u32 = 0x003b_03d0;
const AV_SUBTITLE_SET_JUSTIFY_X_FN: u32 = 0x003b_03d8;
const AV_SUBTITLE_SET_JUSTIFY_Y_FN: u32 = 0x003b_03e0;
const AV_SUBTITLE_SET_SHAPE_FN: u32 = 0x003b_03e8;
const AV_SUBTITLE_SET_COLOR0_FN: u32 = 0x003b_03f0;
const AV_SUBTITLE_SET_COLOR1_FN: u32 = 0x003b_03f8;
const AV_SUBTITLE_SET_COLOR2_FN: u32 = 0x003b_0400;
const AV_SUBTITLE_SET_COLOR3_FN: u32 = 0x003b_0408;

// --- Parser data. ------------------------------------------------------------------------------

/// The 13 token spellings (`FRAME`, `STRINGID`, `X`, `Y`, `WIDTH`, `HEIGHT`, `JUSTIFY_X`,
/// `JUSTIFY_Y`, `SHAPE`, `A`, `R`, `G`, `B`) as a table of 13 string pointers.
const TOKEN_TABLE: u32 = 0x0049_5340;
const TOKEN_COUNT: usize = 13;
/// Allocator slot (`D_00509430`) and its flags word (`D_00509438`); the allocation tag.
const ALLOCATOR_FN: u32 = 0x0050_9430;
const ALLOCATOR_FLAGS: u32 = 0x0050_9438;
const ALLOC_TAG: u64 = 0x0049_5260;
const RECORD_BYTES: u32 = 0x34;
const LIST_HEADER_BYTES: u32 = 0x10;
/// Justification names (`RIGHT TOP CENTER LEFT BOTTOM`) and their values.
const JUSTIFY_NAMES_TABLE: u32 = 0x0049_5290;
const JUSTIFY_VALUES_TABLE: u32 = 0x0049_52a8;
const JUSTIFY_NAME_COUNT: u32 = 5;
const NO_VALUE: u64 = u64::MAX;
/// The libc ctype table base (`_ctype_ + 1`); bit 3 marks white space.
const CTYPE_BASE: u32 = 0x0049_9c81;
/// Scan-head addresses of the old body (event delivery points).
const FIRST_TOKEN_SCAN_HEAD: u32 = 0x003a_f930;
const HEADER_SCAN_HEAD: u32 = 0x003a_faa0;
const ROW_SCAN_HEAD: u32 = 0x003a_fbf8;

/// Index of each token in the table.
const T_FRAME: usize = 0;
const T_STRING_ID: usize = 1;
const T_X: usize = 2;
const T_Y: usize = 3;
const T_WIDTH: usize = 4;
const T_HEIGHT: usize = 5;
const T_JUSTIFY_X: usize = 6;
const T_JUSTIFY_Y: usize = 7;
const T_SHAPE: usize = 8;
const T_A: usize = 9;
const T_R: usize = 10;
const T_G: usize = 11;
const T_B: usize = 12;

/// How a column's value is stored in the record: a word (`lw`) or a colour byte (`lbu`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Width {
    Word,
    Byte,
}

/// One integer column: token, record offset, width, setter.
#[derive(Clone, Copy)]
struct IntColumn {
    token: usize,
    offset: u32,
    width: Width,
    setter: u32,
}

/// The integer columns in the order the old body tested them.
const INT_COLUMNS: [IntColumn; 11] = [
    IntColumn {
        token: T_FRAME,
        offset: 0x14,
        width: Width::Word,
        setter: AV_SUBTITLE_SET_FRAME_FN,
    },
    IntColumn {
        token: T_STRING_ID,
        offset: 0x10,
        width: Width::Word,
        setter: AV_SUBTITLE_SET_STRING_ID_FN,
    },
    IntColumn {
        token: T_WIDTH,
        offset: 0x08,
        width: Width::Word,
        setter: AV_SUBTITLE_SET_WIDTH_FN,
    },
    IntColumn {
        token: T_HEIGHT,
        offset: 0x0c,
        width: Width::Word,
        setter: AV_SUBTITLE_SET_HEIGHT_FN,
    },
    IntColumn {
        token: T_SHAPE,
        offset: 0x20,
        width: Width::Word,
        setter: AV_SUBTITLE_SET_SHAPE_FN,
    },
    IntColumn {
        token: T_X,
        offset: 0x00,
        width: Width::Word,
        setter: AV_SUBTITLE_SET_X_FN,
    },
    IntColumn {
        token: T_Y,
        offset: 0x04,
        width: Width::Word,
        setter: AV_SUBTITLE_SET_Y_FN,
    },
    IntColumn {
        token: T_A,
        offset: 0x24,
        width: Width::Byte,
        setter: AV_SUBTITLE_SET_COLOR0_FN,
    },
    IntColumn {
        token: T_R,
        offset: 0x25,
        width: Width::Byte,
        setter: AV_SUBTITLE_SET_COLOR1_FN,
    },
    IntColumn {
        token: T_G,
        offset: 0x26,
        width: Width::Byte,
        setter: AV_SUBTITLE_SET_COLOR2_FN,
    },
    IntColumn {
        token: T_B,
        offset: 0x27,
        width: Width::Byte,
        setter: AV_SUBTITLE_SET_COLOR3_FN,
    },
];

/// The two justification columns: token, record offset, setter.
const JUSTIFY_COLUMNS: [(usize, u32, u32); 2] = [
    (T_JUSTIFY_X, 0x18, AV_SUBTITLE_SET_JUSTIFY_X_FN),
    (T_JUSTIFY_Y, 0x1c, AV_SUBTITLE_SET_JUSTIFY_Y_FN),
];

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- Value cores of the old scan callees. ------------------------------------------------------

/// `AV_SkipWhitespace` (0x3af300) on values: the pointer and length after the leading white
/// space (ctype bit 3) within `len` bytes.
fn skip_whitespace_value(c: &mut Cpu, text: u32, len: u32) -> (u32, u32) {
    let count = sx(len);
    let mut skipped: u32 = 0;
    if len != 0 {
        let first = c.lb(text);
        let class = c
            .bus
            .read8(sx((first as u32).wrapping_add(CTYPE_BASE)) as u32);
        if class & 8 != 0 {
            let mut at = text;
            skipped = 1;
            loop {
                let more = sx(skipped) < count;
                at = at.wrapping_add(1);
                if !more {
                    break;
                }
                let ch = c.lb(at);
                let class = c.bus.read8(sx((ch as u32).wrapping_add(CTYPE_BASE)) as u32);
                if class & 8 == 0 {
                    break;
                }
                skipped = skipped.wrapping_add(1);
            }
        }
    }
    (text.wrapping_add(skipped), len.wrapping_sub(skipped))
}

/// `AV_FindToken` (0x3af670) on values: skip white space, then find the first text position at
/// which one of `words` (with lengths `lens`, tried in table order) matches as a prefix. The
/// index of the word, or `0xffff_ffff` for none (also for a null text or an empty remainder).
fn find_token_value(
    c: &mut Cpu,
    text_in: u32,
    len_in: u32,
    words: &[u32; TOKEN_COUNT],
    lens: &[u32; TOKEN_COUNT],
) -> u32 {
    const NONE: u32 = 0xffff_ffff;
    if text_in == 0 {
        return NONE;
    }
    let (text, len) = skip_whitespace_value(c, text_in, len_in);
    if len == 0 {
        return NONE;
    }
    let limit = sx(len);
    let mut i: u32 = 0;
    loop {
        for k in 0..TOKEN_COUNT {
            let word_len = lens[k];
            let mut j: u32 = 0;
            if word_len != 0 && sx(i) < limit {
                let word = words[k];
                if c.lb(word) == c.lb(text.wrapping_add(i)) {
                    j = 1;
                    while j < word_len
                        && sx(i.wrapping_add(j)) < limit
                        && c.lb(word.wrapping_add(j)) == c.lb(text.wrapping_add(i).wrapping_add(j))
                    {
                        j = j.wrapping_add(1);
                    }
                }
            }
            if j == word_len {
                return k as u32;
            }
        }
        i = i.wrapping_add(1);
        if sx(i) >= limit {
            return NONE;
        }
    }
}

/// `AV_ParseIntField` (0x3af560) on values: NUL the first tab/LF within `len` bytes of `text`,
/// `strtol` the field (base 10), shrink the length by the bytes consumed, restore the delimiter
/// unless its index equals the shortened length (the old quirk), and answer the parsed value
/// (its low word) or `current` when nothing parsed.
fn parse_int_field_value(c: &mut Cpu, text: u32, len: u32, current: u32) -> R<u32> {
    let mut i: u32 = 0;
    let mut saved: u64 = 9;
    if len != 0 {
        let first = c.lbu(text);
        if sx((first as u32).wrapping_sub(9)) < 2 {
            saved = first;
            c.sb(text, 0);
        } else {
            loop {
                i = i.wrapping_add(1);
                let more = sx(i) < sx(len);
                let at = text.wrapping_add(i);
                if !more {
                    break;
                }
                let byte = c.lbu(at);
                if sx((byte as u32).wrapping_sub(9)) < 2 {
                    c.sb(at, 0);
                    saved = byte;
                    break;
                }
            }
        }
    }
    // `strtol(text, &end, 10)`: the C ABI's end-pointer word, lent to this one call.
    let (value, end) = lend(c, 0x10, |c, frame| -> R<(u64, u32)> {
        let value = call_full(c, STRTOL, [sx(text), sx(frame), 10, 0, 0, 0, 0, 0])?;
        let end = c.lw(frame) as u32;
        Ok((value, end))
    })?;
    let consumed = end.wrapping_sub(text);
    let new_len = len.wrapping_sub(consumed);
    if sx(i) != sx(new_len) {
        c.sb(text.wrapping_add(i), saved);
    }
    Ok(if end != text { value as u32 } else { current })
}

/// `AV_ParseJustify` (0x3af428) on values: NUL the first tab/CR within `len` bytes of `s`,
/// compare `s` case-insensitively (`AV_StrICmp`) with the five justification names, restore the
/// delimiter unless the scan ran to `len`, and answer the matching value or all ones.
fn parse_justify_value(c: &mut Cpu, s: u64, len: u64) -> R<u64> {
    let mut i: u64 = 0;
    let mut saved: u64 = 9;
    while i < len {
        let at = (s as u32).wrapping_add(i as u32);
        let byte = c.lb(at);
        if byte == 9 || byte == 13 {
            c.sb(at, 0);
            saved = byte;
            break;
        }
        i = sx((i as u32).wrapping_add(1));
    }
    let mut names = [0u64; JUSTIFY_NAME_COUNT as usize];
    let mut values = [0u64; JUSTIFY_NAME_COUNT as usize];
    for k in 0..JUSTIFY_NAME_COUNT {
        names[k as usize] = c.lw(JUSTIFY_NAMES_TABLE.wrapping_add(4 * k));
        values[k as usize] = c.lw(JUSTIFY_VALUES_TABLE.wrapping_add(4 * k));
    }
    let mut result = NO_VALUE;
    for k in 0..JUSTIFY_NAME_COUNT as usize {
        if call_full(c, AV_STR_ICMP, [names[k], s, 0, 0, 0, 0, 0, 0])? == 0 {
            result = values[k];
            break;
        }
    }
    if i != len {
        c.sb((s as u32).wrapping_add(i as u32), saved);
    }
    Ok(result)
}

// --- AV_ParseSubtitles (0x003af7f0). -----------------------------------------------------------

/// `int AV_ParseSubtitles(SubtitleList* list, const char* text, int len)` (0x3af7f0): parse a
/// tab-separated subtitle table. The first line (counted in newlines) that holds a column name
/// is the header; the lines after it (one per newline, `count = newlines - header - 1`) are
/// rows. The header's columns are the token indices `AV_FindToken` finds at the start of each
/// tab-separated field (`slot[token]` = its column). The record array (`count` records of
/// `0x34` bytes behind a `0x10`-byte header holding the count, from the allocator slot) is
/// initialised with `AV_SubtitleInit` and stored in `list` (`+0` records, `+4` count); each row
/// then fills record `row` column by column with the `AV_SubtitleSet*` setters (integers parsed
/// with `strtol`, justifications by name; an unparsed field re-stores the record's current
/// value), and every row end copies the finished record to the next one so unlisted columns
/// carry over. No header or no token at all stores count 0 and a null array. The old index
/// quirk (`row - 1` only when the row is past 0) is kept.
pub fn av_parse_subtitles(c: &mut Cpu, list_full: u64, text_full: u64, len_full: u64) -> R<()> {
    let list = list_full as u32;
    let base = text_full as u32;
    let len = len_full;
    let len32 = len_full as u32;
    let before = |a: u32| sx(a) < len;

    // The token spellings and their lengths.
    let mut words = [0u32; TOKEN_COUNT];
    let mut lens = [0u32; TOKEN_COUNT];
    for (k, w) in words.iter_mut().enumerate() {
        *w = c.lw(TOKEN_TABLE.wrapping_add(4 * k as u32)) as u32;
    }
    for k in 0..TOKEN_COUNT {
        lens[k] = call_full(c, STRLEN, [sx(words[k]), 0, 0, 0, 0, 0, 0, 0])? as u32;
    }

    // Pass 1: count the newlines and find the first line with a column name.
    let mut cont: u32 = 1;
    let mut header: Option<u32> = None;
    let mut newlines: u32 = 0;
    let mut s1: u32 = 0;
    if len != 0 {
        let mut at = base;
        loop {
            let mut byte = c.lb(at);
            if byte == 9 || cont == 1 {
                cont = 0;
                if header.is_none() {
                    let idx = find_token_value(c, at, len32.wrapping_sub(s1), &words, &lens);
                    if idx != 0xffff_ffff {
                        header = Some(newlines);
                    }
                }
                byte = c.lb(at);
            }
            if byte == 0xa {
                newlines = newlines.wrapping_add(1);
                cont = 1;
            }
            s1 = s1.wrapping_add(1);
            at = at.wrapping_add(1);
            if !before(s1) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FIRST_TOKEN_SCAN_HEAD);
            }
        }
    }
    let Some(header) = header else {
        c.sw(list.wrapping_add(4), 0);
        c.sw(list, 0);
        return Ok(());
    };

    // The record array.
    let after_header = newlines.wrapping_sub(header);
    let count = after_header.wrapping_sub(1);
    let size = sx(count
        .wrapping_mul(RECORD_BYTES)
        .wrapping_add(LIST_HEADER_BYTES));
    let alloc = c.lw(ALLOCATOR_FN) as u32;
    let flags = c.lw(ALLOCATOR_FLAGS);
    let raw = call_full(
        c,
        alloc,
        [ALLOC_TAG, size, 0, 0, flags, sx(after_header), 0, 0],
    )?;
    let records = (raw as u32).wrapping_add(LIST_HEADER_BYTES);
    c.sw(raw as u32, sx(count));
    let mut left = sx(after_header.wrapping_sub(2));
    let mut record = records;
    if left != u64::MAX {
        loop {
            left = sx((left as u32).wrapping_sub(1));
            call_full(c, AV_SUBTITLE_INIT, [sx(record), 0, 0, 0, 0, 0, 0, 0])?;
            record = record.wrapping_add(RECORD_BYTES);
            if left == u64::MAX {
                break;
            }
        }
    }
    c.sw(list, sx(records));
    c.sw(list.wrapping_add(4), sx(count));

    // Position at the header line: skip to the newline that ends line `header - 1`.
    let mut column: u32 = 0;
    let mut s1: u32 = 0;
    let mut slot = [0xffff_ffffu32; TOKEN_COUNT];
    let first_is_newline = (c.lb(base) ^ 0xa) < 1;
    let mut seen = first_is_newline as u32;
    if header != seen {
        s1 = 1;
        while before(s1) {
            let byte = c.lb(base.wrapping_add(s1));
            if byte == 0xa {
                seen = seen.wrapping_add(1);
            }
            if header == seen {
                break;
            }
            s1 = s1.wrapping_add(1);
        }
    }
    cont = 1;

    // The header line: one token per tab-separated field.
    if before(s1) {
        loop {
            let at = base.wrapping_add(s1);
            let mut byte = c.lb(at);
            if byte == 9 || cont == 1 {
                cont = 0;
                let idx = find_token_value(c, at, len32.wrapping_sub(s1), &words, &lens);
                if (idx as usize) < TOKEN_COUNT {
                    slot[idx as usize] = column;
                }
                column = column.wrapping_add(1);
                byte = c.lb(at);
            }
            s1 = s1.wrapping_add(1);
            if byte == 0xa {
                cont = 1;
                break;
            }
            if !before(s1) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, HEADER_SCAN_HEAD);
            }
        }
    }

    // The rows.
    column = 0;
    let mut row: u32 = 0;
    if !before(s1) {
        return Ok(());
    }
    loop {
        let at = base.wrapping_add(s1);
        let byte = c.lb(at);
        if byte != 9 && cont != 1 {
            s1 = s1.wrapping_add(1);
            if byte == 0xa {
                row = row.wrapping_add(1);
                copy_row_forward(c, list, row);
                column = 0;
                cont = 1;
            }
        } else {
            if cont == 0 {
                s1 = s1.wrapping_add(1);
            }
            let next_column = column.wrapping_add(1);
            // The field ends at the next tab or line feed (or the end of the text).
            let mut span: u32 = 0;
            if before(s1) {
                let mut probe = base.wrapping_add(s1);
                loop {
                    let b = c.lbu(probe);
                    if sx((b as u32).wrapping_sub(9)) < 2 {
                        break;
                    }
                    span = span.wrapping_add(1);
                    if !before(s1.wrapping_add(span)) {
                        break;
                    }
                    probe = probe.wrapping_add(1);
                }
            }
            let end = s1.wrapping_add(span);
            let mut saved = 0u64;
            if sx(end) != len {
                let at_end = base.wrapping_add(end);
                saved = c.lb(at_end);
                c.sb(at_end, 0);
            }
            cont = 0;
            parse_column(c, list, row, column, &slot, base, s1, len32)?;
            if sx(end) != len {
                c.sb(base.wrapping_add(end), saved);
            }
            column = next_column;
        }
        if !before(s1) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, ROW_SCAN_HEAD);
        }
    }
    Ok(())
}

/// The record index the parse handlers read their current value from: `row - 1` once past row
/// 0, else record 0 (the old compare `-1 < row - 1` on signed registers).
fn current_record(row: u32) -> u32 {
    let prev = sx(row.wrapping_sub(1)) as i64;
    if -1i64 < prev { row.wrapping_sub(1) } else { 0 }
}

/// One field of a row (`column`), `s1` bytes into the text: whichever token's slot equals the
/// column gets its value parsed and stored in the row's record through the setter.
#[allow(clippy::too_many_arguments)]
fn parse_column(
    c: &mut Cpu,
    list: u32,
    row: u32,
    column: u32,
    slot: &[u32; TOKEN_COUNT],
    base: u32,
    s1: u32,
    len32: u32,
) -> R<()> {
    let text = base.wrapping_add(s1);
    let remaining = len32.wrapping_sub(s1);
    let target = |c: &mut Cpu| {
        let records = c.lw(list) as u32;
        sx(records.wrapping_add(row.wrapping_mul(RECORD_BYTES)))
    };
    let current = |c: &mut Cpu, offset: u32| {
        let records = c.lw(list) as u32;
        records
            .wrapping_add(current_record(row).wrapping_mul(RECORD_BYTES))
            .wrapping_add(offset)
    };
    for col in INT_COLUMNS {
        if slot[col.token] != column {
            continue;
        }
        let at = current(c, col.offset);
        let now = match col.width {
            Width::Word => c.lw(at) as u32,
            Width::Byte => c.lbu(at) as u32,
        };
        let value = parse_int_field_value(c, text, remaining, now)?;
        let rec = target(c);
        call_full(c, col.setter, [rec, sx(value), 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    for (token, offset, setter) in JUSTIFY_COLUMNS {
        if slot[token] != column {
            continue;
        }
        let parsed = parse_justify_value(c, sx(text), sx(remaining))?;
        let value = if parsed == NO_VALUE {
            let at = current(c, offset);
            c.lw(at)
        } else {
            parsed
        };
        let rec = target(c);
        call_full(c, setter, [rec, value, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    Ok(())
}

/// Row end: copy record `row - 1` over record `min(row, count - 1)` so columns the next row
/// does not list carry over (the source can lie past the array's last record; its bytes are
/// copied as they are).
fn copy_row_forward(c: &mut Cpu, list: u32, row: u32) {
    let count = c.lw(list.wrapping_add(4));
    let records = c.lw(list) as u32;
    let last = sx((count as u32).wrapping_sub(1));
    let dest_row = if sx(row) < last { sx(row) } else { last };
    let source = records
        .wrapping_add(row.wrapping_mul(RECORD_BYTES))
        .wrapping_sub(RECORD_BYTES);
    let dest = (dest_row as u32)
        .wrapping_mul(RECORD_BYTES)
        .wrapping_add(records);
    let mut bytes = [0u8; RECORD_BYTES as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(source.wrapping_add(i as u32));
    }
    for (i, b) in bytes.iter().enumerate() {
        c.bus.write8(dest.wrapping_add(i as u32), *b);
    }
}

// --- Adapters. --------------------------------------------------------------------------------

fn a_av_subtitle_set_x(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_x)
}

fn e_av_subtitle_set_x(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_x(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_y(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_y)
}

fn e_av_subtitle_set_y(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_y(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_width(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_width)
}

fn e_av_subtitle_set_width(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_width(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_height(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_height)
}

fn e_av_subtitle_set_height(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_height(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_string_id(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_string_id)
}

fn e_av_subtitle_set_string_id(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_string_id(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_frame(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_frame)
}

fn e_av_subtitle_set_frame(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_frame(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_justify_x(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_justify_x)
}

fn e_av_subtitle_set_justify_x(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_justify_x(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_justify_y(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_justify_y)
}

fn e_av_subtitle_set_justify_y(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_justify_y(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_shape(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_shape)
}

fn e_av_subtitle_set_shape(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_shape(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_color0(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_color0)
}

fn e_av_subtitle_set_color0(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_color0(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_color1(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_color1)
}

fn e_av_subtitle_set_color1(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_color1(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_color2(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_color2)
}

fn e_av_subtitle_set_color2(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_color2(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_subtitle_set_color3(c: &mut Cpu) {
    adapt(c, e_av_subtitle_set_color3)
}

fn e_av_subtitle_set_color3(c: &mut Cpu, a: &Args) -> Done {
    av_subtitle_set_color3(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_av_parse_subtitles(c: &mut Cpu) {
    adapt(c, e_av_parse_subtitles)
}

fn e_av_parse_subtitles(c: &mut Cpu, a: &Args) -> Done {
    av_parse_subtitles(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_f7f0, a_av_parse_subtitles, "AV_ParseSubtitles"),
    (0x003b_03a8, a_av_subtitle_set_x, "AV_SubtitleSetX"),
    (0x003b_03b0, a_av_subtitle_set_y, "AV_SubtitleSetY"),
    (0x003b_03b8, a_av_subtitle_set_width, "AV_SubtitleSetWidth"),
    (
        0x003b_03c0,
        a_av_subtitle_set_height,
        "AV_SubtitleSetHeight",
    ),
    (
        0x003b_03c8,
        a_av_subtitle_set_string_id,
        "AV_SubtitleSetStringId",
    ),
    (0x003b_03d0, a_av_subtitle_set_frame, "AV_SubtitleSetFrame"),
    (
        0x003b_03d8,
        a_av_subtitle_set_justify_x,
        "AV_SubtitleSetJustifyX",
    ),
    (
        0x003b_03e0,
        a_av_subtitle_set_justify_y,
        "AV_SubtitleSetJustifyY",
    ),
    (0x003b_03e8, a_av_subtitle_set_shape, "AV_SubtitleSetShape"),
    (
        0x003b_03f0,
        a_av_subtitle_set_color0,
        "AV_SubtitleSetColor0",
    ),
    (
        0x003b_03f8,
        a_av_subtitle_set_color1,
        "AV_SubtitleSetColor1",
    ),
    (
        0x003b_0400,
        a_av_subtitle_set_color2,
        "AV_SubtitleSetColor2",
    ),
    (
        0x003b_0408,
        a_av_subtitle_set_color3,
        "AV_SubtitleSetColor3",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, elf_image, fill, put_c_str};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `wscriptcache_11`).
    const GATE: u32 = DATA + 0x4400;
    const MAGIC: u32 = 0x5e30_0015;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const OBJECT: u32 = F + 0x100;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pointer_high(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare_store(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        // Random surrounding words catch a wrong offset or store width; the pointer keeps the
        // object's low 32 bits with varying high halves, and the value is a whole random word.
        fill(c, &mut r, OBJECT, 0x40 / 4);
        c.g[A0][0] = pointer_high(&mut r, seed) | OBJECT as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    // --- AV_SubtitleSetX. ---------------------------------------------------------------------
    // Branches: none (straight-line word store at +0x00); high pointer bits ignored, whole-random
    // value truncated to its low word, surrounding object words untouched.

    #[test]
    fn av_subtitle_set_x_boundary() {
        const ENTRY: u32 = 0x003b_03a8;
        fakes::boundary_mapped(
            a_av_subtitle_set_x,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetY. ---------------------------------------------------------------------
    // Branches: none (straight-line word store at +0x04).

    #[test]
    fn av_subtitle_set_y_boundary() {
        const ENTRY: u32 = 0x003b_03b0;
        fakes::boundary_mapped(
            a_av_subtitle_set_y,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetWidth. -----------------------------------------------------------------
    // Branches: none (straight-line word store at +0x08).

    #[test]
    fn av_subtitle_set_width_boundary() {
        const ENTRY: u32 = 0x003b_03b8;
        fakes::boundary_mapped(
            a_av_subtitle_set_width,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetHeight. ----------------------------------------------------------------
    // Branches: none (straight-line word store at +0x0c).

    #[test]
    fn av_subtitle_set_height_boundary() {
        const ENTRY: u32 = 0x003b_03c0;
        fakes::boundary_mapped(
            a_av_subtitle_set_height,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetStringId. --------------------------------------------------------------
    // Branches: none (straight-line word store at +0x10).

    #[test]
    fn av_subtitle_set_string_id_boundary() {
        const ENTRY: u32 = 0x003b_03c8;
        fakes::boundary_mapped(
            a_av_subtitle_set_string_id,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetFrame. -----------------------------------------------------------------
    // Branches: none (straight-line word store at +0x14).

    #[test]
    fn av_subtitle_set_frame_boundary() {
        const ENTRY: u32 = 0x003b_03d0;
        fakes::boundary_mapped(
            a_av_subtitle_set_frame,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetJustifyX. --------------------------------------------------------------
    // Branches: none (straight-line word store at +0x18).

    #[test]
    fn av_subtitle_set_justify_x_boundary() {
        const ENTRY: u32 = 0x003b_03d8;
        fakes::boundary_mapped(
            a_av_subtitle_set_justify_x,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetJustifyY. --------------------------------------------------------------
    // Branches: none (straight-line word store at +0x1c).

    #[test]
    fn av_subtitle_set_justify_y_boundary() {
        const ENTRY: u32 = 0x003b_03e0;
        fakes::boundary_mapped(
            a_av_subtitle_set_justify_y,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetShape. -----------------------------------------------------------------
    // Branches: none (straight-line word store at +0x20).

    #[test]
    fn av_subtitle_set_shape_boundary() {
        const ENTRY: u32 = 0x003b_03e8;
        fakes::boundary_mapped(
            a_av_subtitle_set_shape,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetColor0. ----------------------------------------------------------------
    // Branches: none (straight-line byte store to mA at +0x24); only the low byte of the value
    // changes, the other three colour bytes and surrounding words stay random.

    #[test]
    fn av_subtitle_set_color0_boundary() {
        const ENTRY: u32 = 0x003b_03f0;
        fakes::boundary_mapped(
            a_av_subtitle_set_color0,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetColor1. ----------------------------------------------------------------
    // Branches: none (straight-line byte store to mR at +0x25).

    #[test]
    fn av_subtitle_set_color1_boundary() {
        const ENTRY: u32 = 0x003b_03f8;
        fakes::boundary_mapped(
            a_av_subtitle_set_color1,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetColor2. ----------------------------------------------------------------
    // Branches: none (straight-line byte store to mG at +0x26).

    #[test]
    fn av_subtitle_set_color2_boundary() {
        const ENTRY: u32 = 0x003b_0400;
        fakes::boundary_mapped(
            a_av_subtitle_set_color2,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SubtitleSetColor3. ----------------------------------------------------------------
    // Branches: none (straight-line byte store to mB at +0x27).

    #[test]
    fn av_subtitle_set_color3_boundary() {
        const ENTRY: u32 = 0x003b_0408;
        fakes::boundary_mapped(
            a_av_subtitle_set_color3,
            64,
            &|c, seed| prepare_store(c, seed, ENTRY),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_ParseSubtitles (0x3af7f0). ---------------------------------------------------------
    // Fixture shapes (seed % 13): empty text (count 0, null array); text with no column name;
    // all 13 columns with three rows (every integer column, both justifications by name,
    // colour bytes); a column subset; a junk first line, a space-led header and values; bad
    // integer fields, unknown and lower-case justification names; a duplicated column and an
    // unknown one; CRLF line ends; a last row without a line end (count 0, rows written past
    // the array, a field ending at the text end); more rows than the first-column header
    // lists; a tab-led header; header only; a leading blank line. The typed side runs the value
    // cores, the old side the real `AV_FindToken` / `AV_ParseIntField` / `AV_ParseJustify`
    // generated bodies; `strlen`, `strtol`, `AV_StrICmp`, `AV_SubtitleInit` and the setters run
    // real code on both sides (registered in a child process), so the RAM compare covers the
    // parsed records and the text buffer (NULs written and restored). The compared calls are the
    // allocator, the record initialisers and the setters with their arguments.

    const PARSE_LIST: u32 = F + 0x200;
    const PARSE_TEXT: u32 = F + 0x1000;
    const PARSE_RECORDS: u32 = F + 0x2_0000;
    const PARSE_NAMES: u32 = F + 0x2_8000;
    const PARSE_SETTERS: std::ops::RangeInclusive<u32> = 0x003b_03a8..=0x003b_0408;

    fn parse_text(shape: u32, seed: u32) -> Vec<u8> {
        let all = "FRAME\tSTRINGID\tX\tY\tWIDTH\tHEIGHT\tJUSTIFY_X\tJUSTIFY_Y\tSHAPE\tA\tR\tG\tB\n";
        let n = seed / 13;
        match shape {
            0 => Vec::new(),
            1 => b"hello world\n\t \n\x01\x02\tend\nno keywords here\n".to_vec(),
            2 => format!(
                "{all}{}\t{}\t{}\t{}\t{}\t{}\tCENTER\tTOP\t{}\t{}\t{}\t{}\t{}\n\
                 {}\t{}\t-4\t9\t77\t66\tRIGHT\tLEFT\t3\t1\t2\t3\t4\n\
                 {}\t0\t5\t5\t5\t5\tBOTTOM\tCENTER\t0\t255\t255\t255\t255\n",
                n % 1000,
                n % 97,
                100 + n % 40,
                50 + n % 30,
                200 + n % 20,
                60,
                n % 5,
                255,
                n % 256,
                (n / 3) % 256,
                (n / 7) % 256,
                n + 1,
                n % 11,
                n + 2
            )
            .into_bytes(),
            3 => format!("FRAME\tX\tB\n{}\t7\t9\n{}\t8\t10\n", n, n + 1).into_bytes(),
            4 => format!(
                "junk line\n  FRAME\t STRINGID\n {}\t {}\n{}\t10\n",
                n,
                n % 9,
                n + 5
            )
            .into_bytes(),
            5 => format!(
                "FRAME\tJUSTIFY_X\tJUSTIFY_Y\tA\nabc\tleft\tNOPE\t999\n{}\tRIGHT\tbottom\t-5\n\tcenter\ttop\t\n",
                n
            )
            .into_bytes(),
            6 => format!("FRAME\tFRAME\tZZZ\tX\n1\t{}\t3\t4\n5\t6\t7\t8\n", n).into_bytes(),
            7 => format!("FRAME\tJUSTIFY_X\r\n{}\tCENTER\r\n2\tLEFT\r\n", n).into_bytes(),
            8 => format!("FRAME\tSTRINGID\n{}\t{}", n, n % 7).into_bytes(),
            9 => {
                let mut v = b"FRAME\tSTRINGID\n".to_vec();
                for i in 0..8 {
                    v.extend_from_slice(format!("{}\t{}\n", n + i, i).as_bytes());
                }
                v
            }
            10 => format!("\tFRAME\tX\n{}\t{}\n", n, n + 1).into_bytes(),
            11 => b"FRAME\n".to_vec(),
            _ => format!("\nFRAME\tX\n{}\t{}\n7\t8\n", n, n + 1).into_bytes(),
        }
    }

    fn parse_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE
            .get_or_init(|| {
                ssx3_game_base::ports::ranges()
                    .iter()
                    .filter(|e| {
                        [STRLEN, STRTOL, AV_STR_ICMP, AV_SUBTITLE_INIT].contains(&e.start)
                            || (PARSE_SETTERS.contains(&e.start) && e.start % 8 == 0)
                    })
                    .copied()
                    .collect()
            })
            .as_slice()
    }

    fn parse_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        // Lanes the typed side leaves zero (stale argument registers of the old body) are
        // zeroed on both sides.
        let keep = |n: usize| {
            let mut m = *r;
            for lane in m.iter_mut().skip(n) {
                *lane = 0;
            }
            m
        };
        match r[0] as u32 {
            t if PARSE_SETTERS.contains(&t) && t % 8 == 0 => fakes::Map::As(keep(3)),
            AV_SUBTITLE_INIT => fakes::Map::As(keep(2)),
            t if (fakes::FAKE..fakes::FAKE + 0x100).contains(&t) => fakes::Map::As(keep(6)),
            _ => fakes::Map::Drop(0),
        }
    }

    /// The strings `names`, and the table of pointers to them at `table`.
    fn put_names(c: &mut Cpu, table: u32, strings: u32, names: &[&str]) {
        for (i, name) in names.iter().enumerate() {
            let at = strings + 0x10 * i as u32;
            put_c_str(c, at, name);
            c.bus.write32(table + 4 * i as u32, at);
        }
    }

    fn setup_parse(c: &mut Cpu, seed: u32) {
        ssx3_ee_rt::funcs::register_functions(parse_table());
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x003a_f7f0, 0);
        elf_image(c);
        let tokens = [
            "FRAME",
            "STRINGID",
            "X",
            "Y",
            "WIDTH",
            "HEIGHT",
            "JUSTIFY_X",
            "JUSTIFY_Y",
            "SHAPE",
            "A",
            "R",
            "G",
            "B",
        ];
        put_names(c, TOKEN_TABLE, PARSE_NAMES, &tokens);
        let justify = ["RIGHT", "TOP", "CENTER", "LEFT", "BOTTOM"];
        put_names(c, JUSTIFY_NAMES_TABLE, PARSE_NAMES + 0x100, &justify);
        let text = parse_text(seed % 13, seed);
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(PARSE_TEXT + i as u32, *b);
        }
        c.bus.write8(PARSE_TEXT + text.len() as u32, 0);
        for i in 0..64 * 0x34 / 4 {
            c.bus.write32(PARSE_RECORDS + 4 * i as u32, 0xDEAD_BEEF);
        }
        c.bus.write32(fakes::LOG_RESULTS, PARSE_RECORDS);
        c.bus.write32(PARSE_LIST, 0xA5A5_A5A5);
        c.bus.write32(PARSE_LIST + 4, 0x5A5A_5A5A);
        c.bus.write32(ALLOCATOR_FN, fakes::FAKE);
        c.bus.write32(ALLOCATOR_FLAGS, r.next_u32());
        c.pc = 0x003a_f7f0;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[A0][0] = pointer_high(&mut r, seed) | PARSE_LIST as u64;
        c.g[A1][0] = pointer_high(&mut r, seed / 2) | PARSE_TEXT as u64;
        c.g[A2][0] = text.len() as u64;
    }

    fn in_child(test: &str, env: &str) {
        let name = format!(
            "{}::{}",
            module_path!().split_once("::").map_or("", |p| p.1),
            test
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(env, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    #[test]
    fn av_parse_subtitles_boundary() {
        const CHILD_ENV: &str = "SSX3_WORLD_WSCRIPTCACHE_11_PARSE_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary_mapped(
                a_av_parse_subtitles,
                156,
                &|c, seed| setup_parse(c, seed),
                parse_map,
                &[],
            );
            return;
        }
        in_child("av_parse_subtitles_boundary", CHILD_ENV);
    }
}
