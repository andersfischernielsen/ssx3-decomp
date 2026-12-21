//! `wscriptcache_10` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-10`): the subtitle-array constructor and the subtitle text
//! parsers from `src/ealib/seg_2AEDC0.cpp`.
//!
//! The subtitle array/list records, the justification name/value tables (`0x00495290` /
//! `0x004952a8`, copied to Rust snapshots before the lookup loop as the old stack copies did),
//! the allocator slots (`0x00509430` / `0x00509438`) and the parser in/out words stay in guest
//! RAM at their real layouts, reached through the named offsets below. Calls into code that is
//! still register-level stay `call_full` calls by address with whole 64-bit argument lanes (the
//! generated subtitles callees included), so the call logs match the generated bodies'.
//!
//! Accepted Rule 4 bridges (one typed-owned scratch word lent to one call and read back
//! immediately):
//! - `AV_ParseIntField` (0x003a_f560): its old `0x70`-byte frame holds `end` at `frame+0`,
//!   passed as `strtol`'s `endptr` and read back immediately to shrink `*plen`.
//! - `AV_FindToken` (0x003a_f670): its old `0x80`-byte frame holds `text` at `frame+0`, passed
//!   as `AV_SkipWhitespace`'s in/out pointer and read back immediately to match against the word
//!   table.
//!
//! `AV_ParseJustify` and `AV_FindToken` are dispatcher-shaped: they accept their entry and their
//! event-resume loop heads, keep their loop state in a Rust value saved in `Cpu` state across
//! an event unwind, and forward unknown entries to `jump_out`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the two typed-owned scratch words above), stale argument registers for callees that ignore
//! them, and event back-edge delivery timing in the 60 Hz boundary fixtures (native code charges
//! no cycles, so no event is due there). Kernel services: none. Held out of `TYPED`: none.

use crate::abi::{arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const AV_SUBTITLE_INIT: u32 = 0x003b_0340;
const AV_SUBTITLE_SET_X: u32 = 0x003b_03a8;
const AV_SUBTITLE_SET_Y: u32 = 0x003b_03b0;
const AV_SUBTITLE_SET_WIDTH: u32 = 0x003b_03b8;
const AV_SUBTITLE_SET_HEIGHT: u32 = 0x003b_03c0;
const AV_SUBTITLE_SET_STRING_ID: u32 = 0x003b_03c8;
const AV_SUBTITLE_SET_FRAME: u32 = 0x003b_03d0;
const AV_STR_ICMP: u32 = 0x003a_f378;
const AV_SKIP_WHITESPACE: u32 = 0x003a_f300;
const STRTOL: u32 = 0x0041_e9e0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// Allocator function slot and default flags (`RCMP_rcmp_sys` at `0x00509430`).
const ALLOCATOR_FN: u32 = 0x0050_9430;
const ALLOCATOR_FLAGS: u32 = 0x0050_9438;
/// Subtitle allocation tag `D_00495260`.
const SUBTITLE_ALLOC_TAG: u64 = 0x0049_5260;
/// `RCMP_AV_SUBTITLE_ARRAY` (`SubtitleList`) count field (the base pointer is at `+0x00`).
const LIST_COUNT: u32 = 0x04;
/// A `RCMP_AV_SUBTITLE` record: `count * 0x34` bytes after the `0x10`-byte header.
const SUBTITLE_RECORD_BYTES: u32 = 0x34;
const SUBTITLE_HEADER_BYTES: u32 = 0x10;
/// Justification name/value tables (`D_00495290` / `D_004952A8`).
const JUSTIFY_NAMES_TABLE: u32 = 0x0049_5290;
const JUSTIFY_VALUES_TABLE: u32 = 0x0049_52a8;
const JUSTIFY_NAME_COUNT: u64 = 5;
const NO_JUSTIFY: u64 = 0xffff_ffff_ffff_ffff;

// --- Loop heads and function ranges. -----------------------------------------------------------

const CREATE_SUBTITLES_INIT_HEAD: u32 = 0x003a_f158;
const CREATE_SUBTITLES_GEOMETRY_HEAD: u32 = 0x003a_f198;

const PARSE_INT_SCAN_HEAD: u32 = 0x003a_f5c0;

const PARSE_JUSTIFY_ENTRY: u32 = 0x003a_f428;
const PARSE_JUSTIFY_SCAN_HEAD: u32 = 0x003a_f468;
const PARSE_JUSTIFY_NEXT_NAME_HEAD: u32 = 0x003a_f500;
const PARSE_JUSTIFY_END: u32 = 0x003a_f560;

const FIND_TOKEN_ENTRY: u32 = 0x003a_f670;
const FIND_TOKEN_OUTER_HEAD: u32 = 0x003a_f700;
const FIND_TOKEN_WORD_HEAD: u32 = 0x003a_f718;
const FIND_TOKEN_BYTE_HEAD: u32 = 0x003a_f750;
const FIND_TOKEN_MATCH_HEAD: u32 = 0x003a_f6bc;
const FIND_TOKEN_END: u32 = 0x003a_f7ec;
const FIND_TOKEN_FRAME: u32 = 0x80;
const NO_TOKEN_INDEX: u64 = 0xffff_ffff_ffff_ffff;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a guest stack frame of `bytes` below `sp`; restored only on normal return, as
/// the generated prologue/epilogue does.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = sx((old as u32).wrapping_sub(bytes));
    c.g[SP][0] = base;
    let r = f(c, base as u32);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- AV_CreateSubtitles (0x003af0c8). ----------------------------------------------------------

/// `void AV_CreateSubtitles(SubtitleList* list, int count, int x, int y, int width, int height)`
/// (0x003af0c8): allocate `count` 0x34-byte records (with the old 0x10-byte header holding the
/// count) through the allocator slot, initialise each record, stamp every record's geometry and
/// its index as string id, and clear record 0's frame number. `width` arrives in `t0` and is
/// truncated/sign-extended through its old stack word.
pub fn av_create_subtitles(
    c: &mut Cpu,
    list_full: u64,
    count_full: u64,
    x_full: u64,
    y_full: u64,
    width_full: u64,
    height_full: u64,
) -> R<()> {
    let list = list_full as u32;
    let alloc = c.lw(ALLOCATOR_FN) as u32;
    let flags = c.lw(ALLOCATOR_FLAGS);
    let size = sx((count_full as u32)
        .wrapping_mul(SUBTITLE_RECORD_BYTES)
        .wrapping_add(SUBTITLE_HEADER_BYTES));
    let raw_ptr = call_full(c, alloc, [SUBTITLE_ALLOC_TAG, size, 0, 0, flags, 0, 0, 0])?;
    let raw = raw_ptr as u32;
    let arr = sx(raw.wrapping_add(SUBTITLE_HEADER_BYTES));
    c.sw(raw, count_full);
    if count_full != 0 {
        let mut remaining = sx((count_full as u32).wrapping_sub(1));
        let mut rec = arr;
        loop {
            remaining = sx((remaining as u32).wrapping_sub(1));
            let _ = call_full(c, AV_SUBTITLE_INIT, [rec, 0, 0, 0, 0, 0, 0, 0])?;
            let more = remaining != u64::MAX;
            rec = sx((rec as u32).wrapping_add(SUBTITLE_RECORD_BYTES));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, CREATE_SUBTITLES_INIT_HEAD);
            }
        }
    }
    c.sw(list, arr);
    c.sw(list.wrapping_add(LIST_COUNT), count_full);
    if count_full != 0 {
        let _ = call_full(c, AV_SUBTITLE_SET_FRAME, [arr, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let width = sx(width_full as u32);
    let count = c.lw(list.wrapping_add(LIST_COUNT));
    if count != 0 {
        let mut offset = 0u64;
        let mut k = 0u64;
        loop {
            let base = c.lw(list);
            let at = sx((base as u32).wrapping_add(offset as u32));
            let _ = call_full(c, AV_SUBTITLE_SET_X, [at, x_full, 0, 0, 0, 0, 0, 0])?;
            let base = c.lw(list);
            let at = sx((base as u32).wrapping_add(offset as u32));
            let _ = call_full(c, AV_SUBTITLE_SET_Y, [at, y_full, 0, 0, 0, 0, 0, 0])?;
            let base = c.lw(list);
            let at = sx((base as u32).wrapping_add(offset as u32));
            let _ = call_full(c, AV_SUBTITLE_SET_WIDTH, [at, width, 0, 0, 0, 0, 0, 0])?;
            let base = c.lw(list);
            let at = sx((base as u32).wrapping_add(offset as u32));
            let _ = call_full(
                c,
                AV_SUBTITLE_SET_HEIGHT,
                [at, height_full, 0, 0, 0, 0, 0, 0],
            )?;
            let id = k;
            k = sx((k as u32).wrapping_add(1));
            let base = c.lw(list);
            let at = sx((base as u32).wrapping_add(offset as u32));
            let _ = call_full(c, AV_SUBTITLE_SET_STRING_ID, [at, id, 0, 0, 0, 0, 0, 0])?;
            let count = c.lw(list.wrapping_add(LIST_COUNT));
            let more = k < count;
            offset = sx((offset as u32).wrapping_add(SUBTITLE_RECORD_BYTES));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, CREATE_SUBTITLES_GEOMETRY_HEAD);
            }
        }
    }
    Ok(())
}

// --- AV_ParseJustify (0x003af428). -------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ParseJustifyStage {
    #[default]
    Scan,
    Check,
    NextName,
    Restore,
}

#[derive(Clone, Copy, Default)]
struct ParseJustifyState {
    stage: ParseJustifyStage,
    ra: u64,
    s: u64,
    len: u64,
    i: u64,
    ch: u64,
    names: [u64; 5],
    vals: [u64; 5],
    j: u64,
    result: u64,
}

/// `int AV_ParseJustify(char* s, int len)` (0x003af428): NUL the first tab/CR inside `s` while
/// remembering it, snapshot the five justification names/values, compare `s` case-insensitively
/// through `AV_StrICmp`, restore the delimiter unless the scan ended at `len`, and return the
/// matching value (sign-extended `lw`) or -1.
pub fn av_parse_justify(c: &mut Cpu) -> R<Option<(u64, u64)>> {
    let head = c.pc;
    let mut st: ParseJustifyState;
    match head {
        PARSE_JUSTIFY_ENTRY => {
            st = ParseJustifyState {
                stage: ParseJustifyStage::Scan,
                ra: c.g[RA][0],
                s: arg64(c, 0),
                len: arg64(c, 1),
                i: 0,
                ch: 9,
                names: [0; 5],
                vals: [0; 5],
                j: 0,
                result: NO_JUSTIFY,
            };
        }
        PARSE_JUSTIFY_SCAN_HEAD => {
            st = *c.state::<ParseJustifyState>();
            st.stage = ParseJustifyStage::Scan;
        }
        PARSE_JUSTIFY_NEXT_NAME_HEAD => {
            st = *c.state::<ParseJustifyState>();
            st.stage = ParseJustifyStage::NextName;
        }
        _ => {
            c.jump_out(head, PARSE_JUSTIFY_ENTRY, PARSE_JUSTIFY_END);
            return Ok(None);
        }
    }
    loop {
        match st.stage {
            ParseJustifyStage::Scan => {
                while st.i < st.len {
                    let addr = (st.s as u32).wrapping_add(st.i as u32);
                    let byte = c.lb(addr);
                    if byte == 9 || byte == 13 {
                        c.sb(addr, 0);
                        st.ch = byte;
                        break;
                    }
                    st.i = sx((st.i as u32).wrapping_add(1));
                    if event_due(c) {
                        *c.state::<ParseJustifyState>() = st;
                        if back_edge_unwinds(c, PARSE_JUSTIFY_SCAN_HEAD) {
                            return Ok(None);
                        }
                    }
                }
                for k in 0..5u32 {
                    st.names[k as usize] = c.lw(JUSTIFY_NAMES_TABLE.wrapping_add(4 * k));
                    st.vals[k as usize] = c.lw(JUSTIFY_VALUES_TABLE.wrapping_add(4 * k));
                }
                st.result = NO_JUSTIFY;
                st.j = 0;
                st.stage = ParseJustifyStage::Check;
            }
            ParseJustifyStage::Check => {
                if st.j < JUSTIFY_NAME_COUNT {
                    let name = st.names[st.j as usize];
                    let s_full = st.s;
                    let cmp = call_full(c, AV_STR_ICMP, [name, s_full, 0, 0, 0, 0, 0, 0])?;
                    if cmp == 0 {
                        st.result = st.vals[st.j as usize];
                        st.stage = ParseJustifyStage::Restore;
                    } else {
                        st.stage = ParseJustifyStage::NextName;
                        if event_due(c) {
                            *c.state::<ParseJustifyState>() = st;
                            if back_edge_unwinds(c, PARSE_JUSTIFY_NEXT_NAME_HEAD) {
                                return Ok(None);
                            }
                        }
                    }
                } else {
                    st.stage = ParseJustifyStage::Restore;
                }
            }
            ParseJustifyStage::NextName => {
                st.j = sx((st.j as u32).wrapping_add(1));
                st.stage = ParseJustifyStage::Check;
            }
            ParseJustifyStage::Restore => {
                let addr = (st.s as u32).wrapping_add(st.i as u32);
                if st.i != st.len {
                    c.sb(addr, st.ch);
                }
                return Ok(Some((st.result, st.ra)));
            }
        }
    }
}

// --- AV_ParseIntField (0x003af560). ------------------------------------------------------------

/// `int AV_ParseIntField(char** pp, int* plen, int* out)` (0x003af560): scan `*pp` for the first
/// tab/LF within `*plen` bytes, NUL it, call `strtol(base 10)` with the old frame's `endptr`
/// scratch word, shrink `*plen` by the bytes consumed, restore the delimiter unless its index
/// equals the shortened length (the old quirk), and store the low word of the value unless the
/// parse consumed nothing. Returns 1 when digits parsed, 0 otherwise.
pub fn av_parse_int_field(c: &mut Cpu, pp_full: u64, plen_full: u64, out_full: u64) -> R<u32> {
    let pp = pp_full as u32;
    let plen = plen_full as u32;
    let out = out_full as u32;
    with_stack(c, 0x70, |c, frame| -> R<u32> {
        let mut i: u64 = 0;
        let mut ch: u64 = 9;
        if c.lw(plen) != 0 {
            let text = c.lw(pp);
            let first = c.lbu(text as u32);
            let diff = sx((first as u32).wrapping_sub(9));
            if diff < 2 {
                ch = first;
                c.sb(text as u32, 0);
            } else {
                let mut limit = c.lw(plen);
                loop {
                    i = sx((i as u32).wrapping_add(1));
                    let more = i < limit;
                    let addr = sx((text as u32).wrapping_add(i as u32));
                    if !more {
                        break;
                    }
                    let byte = c.lbu(addr as u32);
                    let diff = sx((byte as u32).wrapping_sub(9));
                    if diff < 2 {
                        c.sb(addr as u32, 0);
                        ch = byte;
                        break;
                    }
                    limit = c.lw(plen);
                    if event_due(c) {
                        deliver_event_here(c, PARSE_INT_SCAN_HEAD);
                    }
                }
            }
        }
        let pp_text = c.lw(pp);
        let end_ptr = sx(frame);
        let value_full = call_full(c, STRTOL, [pp_text, end_ptr, 10, 0, 0, 0, 0, 0])?;
        let end_word = c.lw(frame);
        let pp_now = c.lw(pp);
        let len_now = c.lw(plen);
        let consumed = sx((end_word as u32).wrapping_sub(pp_now as u32));
        let new_len = sx((len_now as u32).wrapping_sub(consumed as u32));
        let skip_restore = i == new_len;
        c.sw(plen, new_len);
        if !skip_restore {
            let pp_reload = c.lw(pp);
            let at = sx((pp_reload as u32).wrapping_add(i as u32));
            c.sb(at as u32, ch);
        }
        let pp_final = c.lw(pp);
        let end_final = c.lw(frame);
        if end_final == pp_final {
            Ok(0)
        } else {
            let value = sx(value_full as u32);
            c.sw(out, value);
            Ok(1)
        }
    })
}

// --- AV_FindToken (0x003af670). ----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum FindTokenStage {
    #[default]
    Outer,
    Word,
    Byte,
    CheckMatch,
    Match,
    IncI,
}

#[derive(Clone, Copy, Default)]
struct FindTokenState {
    stage: FindTokenStage,
    ra: u64,
    caller_sp: u64,
    ps: u64,
    plen: u64,
    words: u64,
    lens: u64,
    nwords: u64,
    out: u64,
    text: u64,
    plen_snapshot: u64,
    i: u64,
    k: u64,
    j: u64,
    word_len: u64,
}

/// `void AV_FindToken(char** ps, int* plen, char** words, unsigned* lens, unsigned nwords,
/// unsigned* outIdx)` (0x003af670): skip leading whitespace through `AV_SkipWhitespace`, then
/// search each text position for a full word match in order, advancing `*ps`, shrinking `*plen`
/// and storing the word index on match, or clearing `*ps`/`*plen` and storing -1 on failure.
pub fn av_find_token(c: &mut Cpu) -> R<Option<(u64, u64)>> {
    let head = c.pc;
    let mut st: FindTokenState;
    match head {
        FIND_TOKEN_ENTRY => {
            let caller_sp = c.g[SP][0];
            let ra = c.g[RA][0];
            let ps = arg64(c, 0);
            let plen = arg64(c, 1);
            let words = arg64(c, 2);
            let lens = arg64(c, 3);
            let nwords = arg64(c, 4);
            let out = arg64(c, 5);
            let base = sx((caller_sp as u32).wrapping_sub(FIND_TOKEN_FRAME));
            c.g[SP][0] = base;
            let base32 = base as u32;
            st = FindTokenState {
                stage: FindTokenStage::Outer,
                ra,
                caller_sp,
                ps,
                plen,
                words,
                lens,
                nwords,
                out,
                text: 0,
                plen_snapshot: 0,
                i: 0,
                k: 0,
                j: 0,
                word_len: 0,
            };
            let first = c.lw(ps as u32);
            let empty = first == 0;
            c.sw(base32, first);
            if empty {
                c.sw(st.ps as u32, 0);
                c.sw(st.plen as u32, 0);
                c.sw(st.out as u32, NO_TOKEN_INDEX);
                c.g[SP][0] = st.caller_sp;
                return Ok(Some((NO_TOKEN_INDEX, st.ra)));
            }
            let _ = call_full(c, AV_SKIP_WHITESPACE, [base, plen, 0, 0, 0, 0, 0, 0])?;
            let len_after = c.lw(plen as u32);
            if len_after == 0 {
                c.sw(st.ps as u32, 0);
                c.sw(st.plen as u32, 0);
                c.sw(st.out as u32, NO_TOKEN_INDEX);
                c.g[SP][0] = st.caller_sp;
                return Ok(Some((NO_TOKEN_INDEX, st.ra)));
            }
            st.plen_snapshot = len_after;
            st.text = c.lw(base32);
            st.i = 0;
            st.k = 0;
            st.j = 0;
            st.stage = FindTokenStage::Outer;
        }
        FIND_TOKEN_OUTER_HEAD => {
            st = *c.state::<FindTokenState>();
            st.stage = FindTokenStage::Outer;
        }
        FIND_TOKEN_WORD_HEAD => {
            st = *c.state::<FindTokenState>();
            st.stage = FindTokenStage::Word;
        }
        FIND_TOKEN_BYTE_HEAD => {
            st = *c.state::<FindTokenState>();
            st.stage = FindTokenStage::Byte;
        }
        FIND_TOKEN_MATCH_HEAD => {
            st = *c.state::<FindTokenState>();
            st.stage = FindTokenStage::Match;
        }
        _ => {
            c.jump_out(head, FIND_TOKEN_ENTRY, FIND_TOKEN_END);
            return Ok(None);
        }
    }
    loop {
        match st.stage {
            FindTokenStage::Outer => {
                st.k = 0;
                if st.nwords == 0 {
                    st.stage = FindTokenStage::IncI;
                    continue;
                }
                st.stage = FindTokenStage::Word;
            }
            FindTokenStage::Word => {
                let lens_addr = (st.lens as u32).wrapping_add((st.k as u32).wrapping_mul(4));
                st.word_len = c.lw(lens_addr);
                st.j = 0;
                if st.word_len == 0 {
                    st.stage = FindTokenStage::CheckMatch;
                    continue;
                }
                let plen_val = c.lw(st.plen as u32);
                if !(st.i < plen_val) {
                    st.stage = FindTokenStage::CheckMatch;
                    continue;
                }
                let words_addr = (st.words as u32).wrapping_add((st.k as u32).wrapping_mul(4));
                let word_ptr = c.lw(words_addr) as u32;
                let text_addr = (st.text as u32).wrapping_add(st.i as u32);
                let text_byte = c.lb(text_addr);
                let word_byte = c.lb(word_ptr);
                if word_byte != text_byte {
                    st.stage = FindTokenStage::CheckMatch;
                    continue;
                }
                st.j = 1;
                st.stage = FindTokenStage::Byte;
            }
            FindTokenStage::Byte => {
                if !(st.j < st.word_len) {
                    st.stage = FindTokenStage::CheckMatch;
                    continue;
                }
                let plen_val = c.lw(st.plen as u32);
                let pos = sx((st.i as u32).wrapping_add(st.j as u32));
                if !(pos < plen_val) {
                    st.stage = FindTokenStage::CheckMatch;
                    continue;
                }
                let words_addr = (st.words as u32).wrapping_add((st.k as u32).wrapping_mul(4));
                let word_ptr = c.lw(words_addr) as u32;
                let text_addr = (st.text as u32).wrapping_add(pos as u32);
                let text_byte = c.lb(text_addr);
                let word_byte = c.lb(word_ptr.wrapping_add(st.j as u32));
                if word_byte == text_byte {
                    st.j = sx((st.j as u32).wrapping_add(1));
                    if event_due(c) {
                        st.stage = FindTokenStage::Byte;
                        *c.state::<FindTokenState>() = st;
                        if back_edge_unwinds(c, FIND_TOKEN_BYTE_HEAD) {
                            return Ok(None);
                        }
                    }
                    st.stage = FindTokenStage::Byte;
                } else {
                    st.stage = FindTokenStage::CheckMatch;
                }
            }
            FindTokenStage::CheckMatch => {
                let lens_addr = (st.lens as u32).wrapping_add((st.k as u32).wrapping_mul(4));
                let len_k = c.lw(lens_addr);
                if st.j == len_k {
                    st.stage = FindTokenStage::Match;
                    if event_due(c) {
                        *c.state::<FindTokenState>() = st;
                        if back_edge_unwinds(c, FIND_TOKEN_MATCH_HEAD) {
                            return Ok(None);
                        }
                    }
                } else {
                    st.k = sx((st.k as u32).wrapping_add(1));
                    if st.k < st.nwords {
                        st.stage = FindTokenStage::Word;
                        if event_due(c) {
                            *c.state::<FindTokenState>() = st;
                            if back_edge_unwinds(c, FIND_TOKEN_WORD_HEAD) {
                                return Ok(None);
                            }
                        }
                    } else {
                        st.stage = FindTokenStage::IncI;
                    }
                }
            }
            FindTokenStage::Match => {
                let consumed = sx((st.i as u32).wrapping_add(st.j as u32));
                let start = sx((st.text as u32).wrapping_add(consumed as u32));
                c.sw(st.ps as u32, start);
                let plen_val = c.lw(st.plen as u32);
                let left = sx((plen_val as u32).wrapping_sub(consumed as u32));
                c.sw(st.plen as u32, left);
                c.sw(st.out as u32, st.k);
                c.g[SP][0] = st.caller_sp;
                return Ok(Some((start, st.ra)));
            }
            FindTokenStage::IncI => {
                st.i = sx((st.i as u32).wrapping_add(1));
                if st.i < st.plen_snapshot {
                    st.stage = FindTokenStage::Outer;
                    if event_due(c) {
                        *c.state::<FindTokenState>() = st;
                        if back_edge_unwinds(c, FIND_TOKEN_OUTER_HEAD) {
                            return Ok(None);
                        }
                    }
                } else {
                    c.sw(st.ps as u32, 0);
                    c.sw(st.plen as u32, 0);
                    c.sw(st.out as u32, NO_TOKEN_INDEX);
                    c.g[SP][0] = st.caller_sp;
                    return Ok(Some((NO_TOKEN_INDEX, st.ra)));
                }
            }
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_av_create_subtitles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_create_subtitles(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    if r.is_ok() {
        c.g[V0][0] = 0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_av_parse_justify(c: &mut Cpu) {
    if let Ok(Some((v, ra))) = av_parse_justify(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_av_parse_int_field(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = av_parse_int_field(c, arg64(c, 0), arg64(c, 1), arg64(c, 2)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_av_find_token(c: &mut Cpu) {
    if let Ok(Some((v, ra))) = av_find_token(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_f0c8, a_av_create_subtitles, "AV_CreateSubtitles"),
    (0x003a_f428, a_av_parse_justify, "AV_ParseJustify"),
    (0x003a_f560, a_av_parse_int_field, "AV_ParseIntField"),
    (0x003a_f670, a_av_find_token, "AV_FindToken"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row
    /// `wscriptcache_10`).
    const GATE: u32 = DATA + 0x43f0;
    const MAGIC: u32 = 0x5e30_0014;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG_ALLOC_HIGH: u32 = F + 0x100;
    const CFG_STRICMP_MATCH: u32 = F + 0x110;
    const CFG_STRICMP_PTR: u32 = F + 0x114;
    const CFG_STRICMP_MUTATE: u32 = F + 0x118;
    const CFG_STRTOL_CONSUMED: u32 = F + 0x120;
    const CFG_STRTOL_VALUE: u32 = F + 0x128;
    const CFG_SKIP: u32 = F + 0x130;
    const J_ALLOC: u32 = F + 0x300;
    const J_STRICMP: u32 = F + 0x340;
    const J_STRTOL: u32 = F + 0x600;
    const J_SKIP: u32 = F + 0x700;
    const LIST: u32 = F + 0x1000;
    const ALLOC_BUF: u32 = F + 0x2000;
    const SUBTEXT: u32 = F + 0x4000;
    const INT_PP: u32 = F + 0x4200;
    const INT_PLEN: u32 = F + 0x4204;
    const INT_OUT: u32 = F + 0x4208;
    const INT_TEXT: u32 = F + 0x4400;
    const TOKEN_TEXT: u32 = F + 0x4800;
    const TOKEN_PS: u32 = F + 0x4900;
    const TOKEN_PLEN: u32 = F + 0x4904;
    const TOKEN_OUT: u32 = F + 0x4908;
    const TOKEN_WORDS: u32 = F + 0x4a00;
    const TOKEN_LENS: u32 = F + 0x4b00;
    const TOKEN_DICT: u32 = F + 0x4c00;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn gate_on(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn fake_allocator(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_allocator),
                ssx3_ee::s13::f_003b0720__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
        for (i, v) in vals.iter().enumerate() {
            put64(c, J_ALLOC + 8 * i as u32, *v);
        }
        let hi = c.bus.read64(CFG_ALLOC_HIGH);
        c.g[V0][0] = sx(ALLOC_BUF) | hi;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_str_icmp(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_str_icmp),
                ssx3_ee::s13::f_003af378__generated,
            );
        }
        let n = c.bus.read32(J_STRICMP);
        let at = J_STRICMP + 0x10 + n * 0x10;
        put64(c, at, c.g[A0][0]);
        put64(c, at + 8, c.g[A1][0]);
        put32(c, J_STRICMP, n.wrapping_add(1));
        if n == 0 && c.bus.read32(CFG_STRICMP_MUTATE) != 0 {
            for i in 0..5u32 {
                put32(c, JUSTIFY_NAMES_TABLE.wrapping_add(4 * i), 0x7abc_0000 | i);
                put32(c, JUSTIFY_VALUES_TABLE.wrapping_add(4 * i), 0x1111_0000 | i);
            }
        }
        let match_idx = c.bus.read32(CFG_STRICMP_MATCH);
        let match_ptr = c.bus.read32(CFG_STRICMP_PTR);
        let hit = match_idx < 5 && (c.g[A0][0] as u32) == match_ptr;
        c.g[V0][0] = sx((!hit) as u32);
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strtol(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_strtol),
                ssx3_ee::s15::f_0041e9e0__generated,
            );
        }
        let n = c.bus.read32(J_STRTOL);
        let at = J_STRTOL + 0x10 + n * 0x20;
        put64(c, at, c.g[A0][0]);
        put64(c, at + 8, c.g[A1][0]);
        put64(c, at + 16, c.g[A2][0]);
        let probe = c.ld(c.g[A0][0] as u32);
        put64(c, at + 24, probe);
        put32(c, J_STRTOL, n.wrapping_add(1));
        let consumed = c.bus.read32(CFG_STRTOL_CONSUMED);
        let end = (c.g[A0][0] as u32).wrapping_add(consumed);
        c.sw(c.g[A1][0] as u32, end as u64);
        c.g[V0][0] = c.bus.read64(CFG_STRTOL_VALUE);
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_skip_whitespace(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_skip_whitespace),
                ssx3_ee::s13::f_003af300__generated,
            );
        }
        let n = c.bus.read32(J_SKIP);
        let at = J_SKIP + 0x10 + n * 0x20;
        put64(c, at, c.g[A0][0]);
        put64(c, at + 8, c.g[A1][0]);
        let pp = c.g[A0][0] as u32;
        let plen = c.g[A1][0] as u32;
        let text = c.lw(pp);
        let len = c.lw(plen);
        put64(c, at + 16, text);
        put64(c, at + 24, len);
        put32(c, J_SKIP, n.wrapping_add(1));
        let skip = c.bus.read32(CFG_SKIP);
        let new_text = (text as u32).wrapping_add(skip);
        let new_len = sx((len as u32).wrapping_sub(skip));
        c.sw(pp, new_text as u64);
        c.sw(plen, new_len);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0720),
                fake_allocator,
                prev_cell(fake_allocator),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AF378),
                fake_str_icmp,
                prev_cell(fake_str_icmp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041E9E0),
                fake_strtol,
                prev_cell(fake_strtol),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AF300),
                fake_skip_whitespace,
                prev_cell(fake_skip_whitespace),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    fn old_create_subtitles(c: &mut Cpu) {
        ssx3_ee::s13::f_003af0c8__generated(c);
    }

    fn new_create_subtitles(c: &mut Cpu) {
        a_av_create_subtitles(c);
    }

    fn old_parse_justify(c: &mut Cpu) {
        ssx3_ee::s13::f_003af428__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_parse_justify(c: &mut Cpu) {
        a_av_parse_justify(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_parse_int_field(c: &mut Cpu) {
        ssx3_ee::s13::f_003af560__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_parse_int_field(c: &mut Cpu) {
        a_av_parse_int_field(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_find_token(c: &mut Cpu) {
        ssx3_ee::s13::f_003af670__generated(c);
    }

    fn new_find_token(c: &mut Cpu) {
        a_av_find_token(c);
    }

    // --- AV_CreateSubtitles (0x003af0c8). ------------------------------------------------------
    // Branches: count 0 (skip init loop, skip SetFrame, skip geometry loop), count 1..3 (init
    // loop, SetFrame, geometry loop with 5 setters per record), allocator returning high pointer
    // bits (low32 truncation), whole-lane x/y/height and sign-extended width, flags incl. high
    // bit. Journal records the allocator's a0..a3 and t0 flags.

    #[test]
    fn av_create_subtitles_boundary() {
        fakes::boundary(
            old_create_subtitles,
            new_create_subtitles,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_f0c8);
                let count = (seed % 4) as u64;
                fill(c, &mut r, LIST, 0x20 / 4);
                fill(c, &mut r, ALLOC_BUF, 0x200 / 4);
                let hi = high_bits(&mut r, seed);
                put64(c, CFG_ALLOC_HIGH, hi);
                put32(c, ALLOCATOR_FN, 0x003b_0720);
                let flags = match seed % 4 {
                    0 => 0u32,
                    1 => 0x2000_0000,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, ALLOCATOR_FLAGS, flags);
                c.g[A0][0] = high_bits(&mut r, seed / 2) | LIST as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
            },
        );
    }

    // --- AV_ParseJustify (0x003af428). ---------------------------------------------------------
    // Branches: empty text (len 0, result -1); exact match with no delimiter (i == len, no
    // restore); match after mismatches; tab/CR delimiter NULled before the lookup and restored
    // when i != len; delimiter at index 0; delimiter at the last index; unknown words; high-bit
    // name pointers (sign-extended argument lane) and high-bit values (sign-extended return);
    // name/value tables mutated by the first fake call (the old body uses its snapshot).

    #[test]
    fn av_parse_justify_boundary() {
        fakes::boundary(old_parse_justify, new_parse_justify, 40, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_f428);
            fill(c, &mut r, SUBTEXT, 0x40 / 4);
            let names: [u32; 5] = [
                0x8000_1000,
                0x8000_1020,
                0x8000_1040,
                0x8000_1060,
                0x8000_1080,
            ];
            let vals: [u32; 5] = [0x1122_3344, 0x8000_0000, 0, 0xffff_ffff, 0xdead_beef];
            for i in 0..5u32 {
                let name_word = names[i as usize].wrapping_add(seed.wrapping_mul(4));
                put32(c, JUSTIFY_NAMES_TABLE.wrapping_add(4 * i), name_word);
                put32(
                    c,
                    JUSTIFY_VALUES_TABLE.wrapping_add(4 * i),
                    vals[i as usize],
                );
            }
            let (text, match_idx): (&[u8], u32) = match seed % 8 {
                0 => (&b""[..], 6),
                1 => (&b"left"[..], 2),
                2 => (&b"RIGHT"[..], 1),
                3 => (&b"le\tft"[..], 6),
                4 => (&b"top\r"[..], 3),
                5 => (&b"\tleft"[..], 4),
                6 => (&b"zzz"[..], 6),
                _ => (&b"left\t"[..], 0),
            };
            for (i, &b) in text.iter().enumerate() {
                c.bus.write8(SUBTEXT + i as u32, b);
            }
            c.bus.write8(SUBTEXT + text.len() as u32, 0);
            let match_ptr = if match_idx < 5 {
                names[match_idx as usize].wrapping_add(seed.wrapping_mul(4))
            } else {
                0
            };
            put32(c, CFG_STRICMP_MATCH, match_idx);
            put32(c, CFG_STRICMP_PTR, match_ptr);
            put32(c, CFG_STRICMP_MUTATE, ((seed / 8) % 2) as u32);
            put32(c, J_STRICMP, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | SUBTEXT as u64;
            c.g[A1][0] = text.len() as u64;
        });
    }

    // --- AV_ParseIntField (0x003af560). --------------------------------------------------------
    // Branches: *plen == 0 skipping the scan (with and without restore); delimiter at index 0
    // (tab and LF); delimiter in the middle with restore, with i == new_len skipping the
    // restore, and with zero consumption; no delimiter scanning to i == len (restore writing at
    // len, and i == new_len skipping it); delimiter at the last index; high-bit strtol return
    // truncated/sign-extended into *out; *out aliasing *plen and *pp. The fake journals a0..a2
    // and the text's first 8 bytes at call time (after the delimiter NUL).

    #[test]
    fn av_parse_int_field_boundary() {
        fakes::boundary(old_parse_int_field, new_parse_int_field, 56, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_f560);
            fill(c, &mut r, INT_TEXT, 0x40 / 4);
            let (text, len, consumed, value, alias): (&[u8], u32, u32, u64, u8) = match seed % 14 {
                0 => (&b""[..], 0, 0, 0, 0),
                1 => (&b"abc"[..], 0, 2, 0x1234, 0),
                2 => (&b"\tabc"[..], 4, 0, 0, 0),
                3 => (&b"\nabc"[..], 4, 0, 0, 0),
                4 => (&b"12\t34"[..], 5, 2, 12, 0),
                5 => (&b"ab\tc"[..], 4, 2, 0x55, 0),
                6 => (&b"ab\tc"[..], 4, 0, 0x66, 0),
                7 => (&b"12\n34"[..], 5, 2, 0x77, 0),
                8 => (&b"abc"[..], 3, 3, 0x88, 0),
                9 => (&b"abc"[..], 3, 0, 0x99, 0),
                10 => (&b"12\t"[..], 3, 2, 0xaa, 0),
                11 => (&b"-7x"[..], 3, 2, 0xdead_beef_ffff_fff9, 0),
                12 => (&b"45\t"[..], 3, 2, 45, 1),
                _ => (&b"7"[..], 1, 1, 7, 2),
            };
            for (i, &b) in text.iter().enumerate() {
                c.bus.write8(INT_TEXT + i as u32, b);
            }
            c.bus.write8(INT_TEXT + text.len() as u32, 0);
            put32(c, INT_PP, INT_TEXT);
            put32(c, INT_PLEN, len);
            put32(c, INT_OUT, 0xdead_beef);
            put32(c, CFG_STRTOL_CONSUMED, consumed);
            put64(c, CFG_STRTOL_VALUE, value);
            put32(c, J_STRTOL, 0);
            let out_ptr = match alias {
                1 => INT_PLEN,
                2 => INT_PP,
                _ => INT_OUT,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | INT_PP as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | INT_PLEN as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 4) | out_ptr as u64;
            c.g[A3][0] = 0;
        });
    }

    // --- AV_FindToken (0x003af670). ------------------------------------------------------------
    // Branches: null *ps; skip leaves *plen == 0; zero words (outer loop); match at (0,0); match
    // at a later position and later word; empty word matching immediately; first-byte mismatch;
    // mid-word mismatch and bounds failure; leading-whitespace skip then match. The fake
    // journals the skip call's whole a0/a1 plus the pre-skip text pointer and length.

    #[test]
    fn av_find_token_boundary() {
        fakes::boundary(old_find_token, new_find_token, 36, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_f670);
            fill(c, &mut r, TOKEN_TEXT, 0x80 / 4);
            fill(c, &mut r, TOKEN_DICT, 0x100 / 4);
            fill(c, &mut r, TOKEN_WORDS, 0x20 / 4);
            fill(c, &mut r, TOKEN_LENS, 0x20 / 4);
            let empty_words: &[&[u8]] = &[];
            let empty_lens: &[u32] = &[];
            let (text, skip, null_ps, words, lens, nwords): (
                &[u8],
                u32,
                bool,
                &[&[u8]],
                &[u32],
                u32,
            ) = match seed % 9 {
                0 => (&b"abc"[..], 0, true, &[&b"a"[..]][..], &[1u32][..], 1),
                1 => (
                    &b"   "[..],
                    3,
                    false,
                    &[&b"a"[..], &b"b"[..]][..],
                    &[1u32, 1][..],
                    2,
                ),
                2 => (&b"abc"[..], 0, false, empty_words, empty_lens, 0),
                3 => (
                    &b"alpha rest"[..],
                    0,
                    false,
                    &[&b"alpha"[..], &b"beta"[..], &b""[..]][..],
                    &[5u32, 4, 0][..],
                    3,
                ),
                4 => (
                    &b"zz beta"[..],
                    0,
                    false,
                    &[&b"alpha"[..], &b"beta"[..], &b""[..]][..],
                    &[5u32, 4, 0][..],
                    2,
                ),
                5 => (
                    &b"xyz"[..],
                    0,
                    false,
                    &[&b"alpha"[..], &b""[..], &b"beta"[..]][..],
                    &[5u32, 0, 4][..],
                    3,
                ),
                6 => (&b"alpz"[..], 0, false, &[&b"alpha"[..]][..], &[5u32][..], 1),
                7 => (&b"alp"[..], 0, false, &[&b"alpha"[..]][..], &[5u32][..], 1),
                _ => (
                    &b"  alpha"[..],
                    2,
                    false,
                    &[&b"alpha"[..]][..],
                    &[5u32][..],
                    1,
                ),
            };
            for (i, &b) in text.iter().enumerate() {
                c.bus.write8(TOKEN_TEXT + i as u32, b);
            }
            c.bus.write8(TOKEN_TEXT + text.len() as u32, 0);
            for (k, w) in words.iter().enumerate() {
                let at = TOKEN_DICT + (k as u32) * 0x20;
                for (i, &b) in w.iter().enumerate() {
                    c.bus.write8(at + i as u32, b);
                }
                c.bus.write8(at + w.len() as u32, 0);
                put32(c, TOKEN_WORDS + 4 * k as u32, at);
                put32(c, TOKEN_LENS + 4 * k as u32, lens[k]);
            }
            put32(c, TOKEN_PS, if null_ps { 0 } else { TOKEN_TEXT });
            put32(c, TOKEN_PLEN, text.len() as u32);
            put32(c, TOKEN_OUT, 0xdead_beef);
            put32(c, CFG_SKIP, skip);
            put32(c, J_SKIP, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | TOKEN_PS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | TOKEN_PLEN as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | TOKEN_WORDS as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 4) | TOKEN_LENS as u64;
            c.g[T0][0] = nwords as u64;
            c.g[T1][0] = high_bits(&mut r, seed / 5) | TOKEN_OUT as u64;
        });
    }
}
