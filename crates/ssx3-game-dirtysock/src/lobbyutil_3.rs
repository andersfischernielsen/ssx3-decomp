//! `lobbyutil_3` (dirtysock, `src/dirtysock/lobbyutil.cpp`), native (`docs/plans/single-loop.md`,
//! cluster n21, list `list-n21-dirtysock-lobbyutil-3`): the three UTF-8 conversion loops, the
//! hexadecimal parser and range parser, and the memory-range MD5 hasher.
//!
//! Calls to every other function stay `gcall`s by address (same-file functions included) so the
//! call logs match the generated twins' argument lanes.
//!
//! Native since n47 (formerly held under Rule 4):
//!
//! - `Utf8TranslateTo8Bit` (0x003efba0): decodes with the owned core
//!   `lobbyutil_2::utf8_decode_code_pt_value` and maps with the typed
//!   `lobbyutil_2::utf8_translate_code_pt`, both by direct calls; the decoded code unit is a Rust
//!   local. The old body read the decoder's stack word back even when the decoder did not store
//!   (a lead byte of four or more bytes): that read is a stale stack word (0 on the first
//!   iteration, the previous unit afterwards); the typed local starts at 0 and keeps the
//!   previous unit the same way, and the fixtures zero the old word.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! event back-edge delivery
//! in the 60 Hz boundary fixtures (native code charges no cycles), and stale argument registers
//! for callees that ignore them. Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::Unwound;
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::lobbyutil_2::{
    DecodedCodePt, utf8_decode_code_pt_value, utf8_get_seq_len, utf8_translate_code_pt,
};
use crate::lobbyutil_5::Md5;
use crate::tags_2::poll;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_PARSE_HEX_RANGE: u32 = 0x003e_fcd8;

// --- Entries, loop heads and old frame offsets. ------------------------------------------------

const UTF8_DECODE_TO_UCS2: u32 = 0x003e_fa48;
const UTF8_ENCODE_FROM_8_BIT: u32 = 0x003e_faf8;
#[allow(dead_code)]
const UTF8_TRANSLATE_TO_8_BIT: u32 = 0x003e_fba0;
const LOBBY_HASH_MEMORY_RANGES: u32 = 0x003e_fd30;

const UTF8_DECODE_TO_UCS2_HEAD: u32 = 0x003e_fa90;
const UTF8_ENCODE_FROM_8_BIT_HEAD: u32 = 0x003e_fb40;
#[allow(dead_code)]
const UTF8_TRANSLATE_TO_8_BIT_HEAD: u32 = 0x003e_fbf8;
const LOBBY_HEX_ENTRY: u32 = 0x003e_fc68;
const LOBBY_HEX_NEXT_BYTE: u32 = 0x003e_fc70;
const LOBBY_HEX_END: u32 = 0x003e_fcd8;

const LOBBY_HASH_MINIMUM_GP: u32 = 0x19a8;
const LOBBY_HASH_LIMIT_GP: u32 = 0x19ac;
const LOBBY_HASH_NEXT_RANGE: u32 = 0x003e_fd88;

// --- Utf8DecodeToUCS2 (0x003efa48). ------------------------------------------------------------

/// `int Utf8DecodeToUCS2(uint16_t* dst, int max_chars, const char* src)` (0x3efa48): decode the
/// NUL-terminated UTF-8 string into the terminated UCS-2 buffer, at most `max_chars - 1` code
/// units (`max_chars <= 1` writes only the terminator). Each decoded sequence adds its consumed
/// byte count to the input offset and, unless its count is greater than 3 (the SDK's 4-byte
/// lead width is 5), advances the output count. Writes the zero terminator at `dst + 2 * count`
/// and returns the number of UCS-2 words including the terminator.
pub fn utf8_decode_to_ucs2(c: &mut Cpu, dst: u32, capacity: u32, src: u32) -> R<u32> {
    let mut out_count: u32 = 0;
    let mut src_offset: u32 = 0;
    let limit = sx(capacity.wrapping_sub(1)) as i64;
    if c.lb(src) != 0 && limit > 0 {
        loop {
            let out_word = dst.wrapping_add(out_count.wrapping_mul(2));
            let in_ptr = src.wrapping_add(src_offset);
            let consumed = crate::lobbyutil_2::call_utf8_decode_code_pt(c, out_word, in_ptr)?;
            src_offset = src_offset.wrapping_add(consumed);
            if !(3i64 < sx(consumed) as i64) {
                out_count = out_count.wrapping_add(1);
            }
            let next = src.wrapping_add(src_offset);
            if c.lb(next) == 0 {
                break;
            }
            if !((sx(out_count) as i64) < limit) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, UTF8_DECODE_TO_UCS2_HEAD);
            }
        }
    }
    let term = dst.wrapping_add(out_count.wrapping_mul(2));
    c.sh(term, 0);
    Ok(out_count.wrapping_add(1))
}

/// Owned core of [`utf8_decode_to_ucs2`]: the decoded units (without the terminator) for the
/// NUL-terminated UTF-8 string at `src`, at most `capacity - 1` of them (`capacity <= 1`: none).
/// The same loop, over a Rust vector instead of a guest buffer (no stores, no events: the
/// register-level body only delivers events at its back edge).
pub fn utf8_decode_to_ucs2_value(c: &mut Cpu, capacity: u32, src: u32) -> Vec<u16> {
    utf8_decode_units(c, capacity, &|c, i| c.lbu(src.wrapping_add(i)) as u32)
}

/// [`utf8_decode_to_ucs2_value`] over owned bytes (reads past the end give NUL).
pub fn utf8_decode_to_ucs2_bytes(c: &mut Cpu, capacity: u32, text: &[u8]) -> Vec<u16> {
    utf8_decode_units(c, capacity, &|_, i| {
        text.get(i as usize).copied().unwrap_or(0) as u32
    })
}

fn utf8_decode_units(
    c: &mut Cpu,
    capacity: u32,
    byte_at: &dyn Fn(&mut Cpu, u32) -> u32,
) -> Vec<u16> {
    let mut units: Vec<u16> = Vec::new();
    let mut src_offset: u32 = 0;
    let limit = sx(capacity.wrapping_sub(1)) as i64;
    if (byte_at(c, 0) as u8) != 0 && limit > 0 {
        loop {
            let first = byte_at(c, src_offset);
            let b1 = byte_at(c, src_offset.wrapping_add(1));
            let b2 = byte_at(c, src_offset.wrapping_add(2));
            let (width, unit): (u64, Option<u16>) = if first & 0x80 == 0 {
                (1, Some((first & 0xff) as u16))
            } else if first & 0xe0 == 0xc0 {
                (2, Some((((first & 0x1f) << 6) | (b1 & 0x3f)) as u16))
            } else if first & 0xf0 == 0xe0 {
                (
                    3,
                    Some((((first & 0x0f) << 12) | ((b1 & 0x3f) << 6) | (b2 & 0x3f)) as u16),
                )
            } else {
                (utf8_get_seq_len(c, first & 0xff), None)
            };
            match unit {
                Some(unit) => units.push(unit),
                // Nothing is stored. A width above 3 (a real four-byte lead) does not count
                // the slot; a stray continuation byte (width 2) counts a slot the old buffer
                // never wrote (undefined old read: a zero unit here).
                None => {
                    if !(3i64 < sx(width as u32) as i64) {
                        units.push(0);
                    }
                }
            }
            src_offset = src_offset.wrapping_add(width as u32);
            if (byte_at(c, src_offset) as u8) == 0 {
                break;
            }
            if !((units.len() as i64) < limit) {
                break;
            }
        }
    }
    units
}

// --- Utf8EncodeFrom8Bit (0x003efaf8). ----------------------------------------------------------

/// `int Utf8EncodeFrom8Bit(char* dst, int max_bytes, const char* src, const uint16_t* table)`
/// (0x3efaf8): encode the NUL-terminated single-byte string through the byte-to-UCS-2 table
/// into UTF-8, at most `max_bytes - 2` bytes (`max_bytes <= 2` writes only the terminator). Writes
/// the zero terminator at `dst + count` and returns the byte count including the terminator.
pub fn utf8_encode_from_8_bit(
    c: &mut Cpu,
    dst: u32,
    capacity: u32,
    src: u32,
    table: u32,
) -> R<u32> {
    let mut out_count: u32 = 0;
    let limit = sx(capacity.wrapping_sub(2)) as i64;
    if c.lb(src) != 0 && limit > 0 {
        let mut cursor = src;
        let mut byte = c.lbu(cursor) as u32;
        loop {
            let dst_cursor = dst.wrapping_add(out_count);
            cursor = cursor.wrapping_add(1);
            let entry = table.wrapping_add(byte.wrapping_mul(2));
            let code_unit = c.lhu(entry) as u32;
            let written =
                crate::lobbyutil_2::call_utf8_encode_from_ucs2_code_pt(c, dst_cursor, code_unit)?;
            let next = c.lbu(cursor) as u32;
            out_count = out_count.wrapping_add(written);
            if next == 0 {
                break;
            }
            if !((sx(out_count) as i64) < limit) {
                break;
            }
            byte = next;
            if event_due(c) {
                deliver_event_here(c, UTF8_ENCODE_FROM_8_BIT_HEAD);
            }
        }
    }
    let term = dst.wrapping_add(out_count);
    c.sb(term, 0);
    Ok(out_count.wrapping_add(1))
}

// --- Utf8TranslateTo8Bit (0x003efba0). ---------------------------------------------------------

/// `int Utf8TranslateTo8Bit(char* dst, int max_bytes, const char* src, int repl, const void*
/// table)` (0x3efba0). Writes the terminator at `dst + count` and returns `count + 1`.
pub fn utf8_translate_to_8_bit(
    c: &mut Cpu,
    dst: u32,
    capacity: u32,
    src: u32,
    replacement: u32,
    table: u32,
) -> R<u32> {
    let repl = (replacement as u8 as i8) as i32 as u32;
    let mut out_count: u32 = 0;
    let mut src_offset: u32 = 0;
    let limit = sx(capacity.wrapping_sub(1)) as i64;
    if c.lb(src) != 0 && limit > 0 {
        // The code unit of the previous sequence stays when a lead byte stores none.
        let mut code_unit: u32 = 0;
        loop {
            let consumed = match utf8_decode_code_pt_value(c, src.wrapping_add(src_offset)) {
                DecodedCodePt::Unit { width, unit } => {
                    code_unit = unit as u32;
                    width as u32
                }
                DecodedCodePt::Long { lead } => utf8_get_seq_len(c, lead) as u32,
            };
            src_offset = src_offset.wrapping_add(consumed);
            let out_ptr = dst.wrapping_add(out_count);
            let written = utf8_translate_code_pt(c, out_ptr, table, code_unit, repl) as u32;
            out_count = out_count.wrapping_add(written);
            let next = src.wrapping_add(src_offset);
            if c.lb(next) == 0 {
                break;
            }
            if !((sx(out_count) as i64) < limit) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, UTF8_TRANSLATE_TO_8_BIT_HEAD);
            }
        }
    }
    let term = dst.wrapping_add(out_count);
    c.sb(term, 0);
    Ok(out_count.wrapping_add(1))
}

// --- Lobby_ParseHex (0x003efc68). ---------------------------------------------------------------

/// `const char* Lobby_ParseHex(const char* text, uint32_t* out)` (0x3efc68): accumulate the
/// hex digits (`0-9`, `a-f`, `A-F`) into `*out` and return the first unread character. The old
/// body is a dispatcher loop whose back-edge head `0x3efc70` increments the cursor and resumes
/// with the accumulator in `v1`; `advance` selects that resume path.
pub fn lobby_parse_hex(c: &mut Cpu, cursor: u32, out: u32, acc: u32, advance: bool) -> R<u32> {
    let mut a0 = cursor;
    let mut v1 = acc;
    if advance {
        a0 = a0.wrapping_add(1);
    }
    while let Some(value) = push_hex_digit(c, a0, v1) {
        v1 = value;
        c.g[A0][0] = sx(a0);
        c.g[V1][0] = sx(v1);
        if back_edge_unwinds(c, LOBBY_HEX_NEXT_BYTE) {
            return Err(Unwound);
        }
        a0 = a0.wrapping_add(1);
    }
    c.sw(out, v1 as u64);
    Ok(a0)
}

/// `value` with the hex digit at `at` behind it, if there is one.
fn push_hex_digit(c: &mut Cpu, at: u32, value: u32) -> Option<u32> {
    let digit = char::from(c.lbu(at) as u8).to_digit(16)?;
    Some(value << 4 | digit)
}

/// The number at `at`, and where it ends ([`lobby_parse_hex`]).
fn hex_number(c: &mut Cpu, mut at: u32) -> (u32, u32) {
    let mut number = 0;
    while let Some(value) = push_hex_digit(c, at, number) {
        number = value;
        poll(c, LOBBY_HEX_NEXT_BYTE);
        at = at.wrapping_add(1);
    }
    (number, at)
}

// --- Lobby_ParseHexRange (0x003efcd8). ---------------------------------------------------------

/// `const char* Lobby_ParseHexRange(const char* text, uint32_t* start, uint32_t* end)`
/// (0x3efcd8): parse `start` at `text`; when a `:` follows, parse `end` after it and return the
/// character after a following `,` (or after `end` when the delimiter is not a comma). Returns 0
/// when there is no colon.
pub fn lobby_parse_hex_range(c: &mut Cpu, cursor: u32, start_out: u32, end_out: u32) -> R<u32> {
    let first = call_lobby_parse_hex(c, cursor, start_out)?;
    if c.lb(first) as u8 != b':' {
        return Ok(0);
    }
    let next = first.wrapping_add(1);
    let second = call_lobby_parse_hex(c, next, end_out)?;
    let after = c.lb(second) as u32;
    if after ^ (b',' as u32) == 0 {
        Ok(second.wrapping_add(1))
    } else {
        Ok(second)
    }
}

/// The numbers of a range at `at` and where the next range is ([`lobby_parse_hex_range`]).
/// Without a colon there is no end and no next range.
fn hex_range(c: &mut Cpu, at: u32) -> (u32, Option<u32>, u32) {
    let (start, colon) = hex_number(c, at);
    if c.lbu(colon) as u8 != b':' {
        return (start, None, 0);
    }
    let (end, comma) = hex_number(c, colon.wrapping_add(1));
    let more = c.lbu(comma) as u8 == b',';
    (start, Some(end), comma.wrapping_add(more.into()))
}

// --- Lobby_HashMemoryRanges (0x003efd30). ------------------------------------------------------

/// `void Lobby_HashMemoryRanges(const char* ranges, int len, void* out, int out_size)`
/// (0x3efd30): write the digest of the text `ranges`, of the memory that its `start:end` ranges
/// name and of the text again. A range counts if it is inside the program and not empty; the
/// first one with a 0 is the last. A last range without an end has that of the one before it, or
/// 0, where the original used an unset word.
pub fn lobby_hash_memory_ranges(
    c: &mut Cpu,
    ranges: u32,
    length: u64,
    out: u32,
    out_size: u64,
) -> R<u32> {
    let mut digest = Md5::new(c);
    digest.update(c, ranges, length)?;
    let mut next = ranges;
    let mut last_end = 0;
    while next != 0 {
        let (start, end, after) = hex_range(c, next);
        let end = end.unwrap_or(last_end);
        if start == 0 || end == 0 {
            break;
        }
        let [first, limit] = [LOBBY_HASH_MINIMUM_GP, LOBBY_HASH_LIMIT_GP].map(|offset| {
            let gp = c.g[GP][0] as u32;
            c.lw(gp.wrapping_add(offset)) as u32
        });
        if first <= start && start < end && end < limit {
            digest.update(c, start, sx(end.wrapping_sub(start)))?;
        }
        last_end = end;
        next = after;
        if next != 0 {
            poll(c, LOBBY_HASH_NEXT_RANGE);
        }
    }
    digest.update(c, ranges, length)?;
    digest.finish(c, out, out_size)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_utf8_decode_to_ucs2(c: &mut Cpu) {
    adapt(c, e_utf8_decode_to_ucs2)
}

fn e_utf8_decode_to_ucs2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(utf8_decode_to_ucs2(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_utf8_encode_from_8_bit(c: &mut Cpu) {
    adapt(c, e_utf8_encode_from_8_bit)
}

fn e_utf8_encode_from_8_bit(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(utf8_encode_from_8_bit(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_utf8_translate_to_8_bit(c: &mut Cpu) {
    adapt(c, e_utf8_translate_to_8_bit)
}

fn e_utf8_translate_to_8_bit(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(utf8_translate_to_8_bit(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_lobby_parse_hex(c: &mut Cpu) {
    match c.pc {
        LOBBY_HEX_ENTRY => {
            let ra = c.g[RA][0];
            let r = lobby_parse_hex(c, arg(c, 0), arg(c, 1), 0, false);
            done_u32(c, ra, r);
        }
        LOBBY_HEX_NEXT_BYTE => {
            let ra = c.g[RA][0];
            // The resume head: the cursor and `out` are still in a0 and a1, the accumulator in v1.
            let r = lobby_parse_hex(c, arg(c, 0), arg(c, 1), c.g[V1][0] as u32, true);
            done_u32(c, ra, r);
        }
        pc => c.jump_out(pc, LOBBY_HEX_ENTRY, LOBBY_HEX_END),
    }
}

fn a_lobby_parse_hex_range(c: &mut Cpu) {
    adapt(c, e_lobby_parse_hex_range)
}

fn e_lobby_parse_hex_range(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_parse_hex_range(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_lobby_hash_memory_ranges(c: &mut Cpu) {
    adapt(c, e_lobby_hash_memory_ranges)
}

fn e_lobby_hash_memory_ranges(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_hash_memory_ranges(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
        a.d(3),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// Lobby_HashMemoryRanges called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_hash_memory_ranges(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003efd30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_hash_memory_ranges)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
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
        let r =
            lobby_hash_memory_ranges(c, x0, ssx3_ee_rt::cpu::sx(x1), x2, ssx3_ee_rt::cpu::sx(x3));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Lobby_ParseHex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_parse_hex(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003efc68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_parse_hex)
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
        match c.pc {
            LOBBY_HEX_ENTRY => {
                let ra = c.g[RA][0];
                let r = lobby_parse_hex(c, x0, x1, 0, false);
                done_u32(c, ra, r);
            }
            LOBBY_HEX_NEXT_BYTE => {
                let ra = c.g[RA][0];
                // The resume head: the cursor and `out` are still in a0 and a1, the accumulator in v1.
                let r = lobby_parse_hex(c, x0, x1, c.g[V1][0] as u32, true);
                done_u32(c, ra, r);
            }
            pc => c.jump_out(pc, LOBBY_HEX_ENTRY, LOBBY_HEX_END),
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        UTF8_DECODE_TO_UCS2,
        a_utf8_decode_to_ucs2,
        "Utf8DecodeToUCS2",
    ),
    (
        UTF8_ENCODE_FROM_8_BIT,
        a_utf8_encode_from_8_bit,
        "Utf8EncodeFrom8Bit",
    ),
    (
        UTF8_TRANSLATE_TO_8_BIT,
        a_utf8_translate_to_8_bit,
        "Utf8TranslateTo8Bit",
    ),
    (LOBBY_HEX_ENTRY, a_lobby_parse_hex, "Lobby_ParseHex"),
    (
        LOBBY_PARSE_HEX_RANGE,
        a_lobby_parse_hex_range,
        "Lobby_ParseHexRange",
    ),
    (
        LOBBY_HASH_MEMORY_RANGES,
        a_lobby_hash_memory_ranges,
        "Lobby_HashMemoryRanges",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, SP as STACK};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyutil_3`).
    const GATE: u32 = DATA + 0x2840;
    const MAGIC: u32 = 0x5e21_0015;

    // Fixture data: DATA + 0x10000 .. 0x40000.
    const RES: u32 = DATA + 0x10000;
    const OUT: u32 = DATA + 0x20000;
    const IN: u32 = DATA + 0x21000;
    const TABLE: u32 = DATA + 0x22000;
    const MAP: u32 = DATA + 0x22200;
    const HEX_START: u32 = DATA + 0x25000;
    const HEX_END: u32 = DATA + 0x25004;

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    fn write_bytes(c: &mut Cpu, addr: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
    }

    fn fill_byte(c: &mut Cpu, addr: u32, len: u32, value: u8) {
        for i in 0..len {
            c.bus.write8(addr + i, value);
        }
    }

    fn common(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RES, 0);
    }

    // --- Utf8DecodeToUCS2. ---------------------------------------------------------------------

    // Branches: empty source; non-positive limit (max_chars 0, 1, 0xffffffff); 1-, 2- and 3-byte
    // sequences (consumed <= 3 advances the output count); the 4-byte lead (`0xf0`) whose SDK
    // width is 5 (consumed > 3 leaves the output count unchanged) both ending there and
    // continuing to the next real character; loop stop by NUL; loop stop by full output buffer.
    // Event back-edge delivery is not reached at 60 Hz.
    fn setup_utf8_decode_to_ucs2(c: &mut Cpu, seed: u32) {
        common(c, seed, UTF8_DECODE_TO_UCS2);
        fill_byte(c, OUT, 64, 0xcd);
        let case = seed % 12;
        let (input, capacity): (&[u8], u32) = match case {
            0 => (b"\0", 96),
            1 => (b"A\0", 0),
            2 => (b"A\0", 1),
            3 => (b"A\0", 2),
            4 => (b"\xc2\xa2\0", 96),
            5 => (b"\xe2\x82\xac\0", 96),
            6 => (b"\xf0\x9f\x99\x82A\0", 96),
            7 => (b"\xf0\x9f\x99\x82AB\0", 96),
            8 => (b"AB\0", 2),
            9 => (b"AB\0", 3),
            10 => (b"ABC\0", 96),
            _ => (b"A\0", 0xffff_ffff),
        };
        write_bytes(c, IN, input);
        c.g[A0][0] = sx(OUT);
        c.g[A1][0] = sx(capacity);
        c.g[A2][0] = sx(IN);
    }

    v0_pair!(typed_utf8_decode_to_ucs2, a_utf8_decode_to_ucs2);

    #[test]
    fn utf8_decode_to_ucs2_boundary() {
        fakes::boundary(typed_utf8_decode_to_ucs2, 64, &setup_utf8_decode_to_ucs2);
    }

    // --- Utf8EncodeFrom8Bit. -------------------------------------------------------------------

    // Branches: empty source; non-positive limit (max_bytes 0, 1, 2); table entries encoding to 1
    // byte (`0x7f`), 2 bytes (`0x80`) and 3 bytes (`0x800`, `0xffff`); loop stop by NUL; loop stop
    // by the `max_bytes - 2` output limit after 1- and 2-byte writes. Event back-edge delivery is
    // not reached at 60 Hz.
    fn setup_utf8_encode_from_8_bit(c: &mut Cpu, seed: u32) {
        common(c, seed, UTF8_ENCODE_FROM_8_BIT);
        fill_byte(c, OUT, 64, 0xcd);
        for &(byte, code) in &[
            (b'A', 0x007fu16),
            (b'B', 0x0080),
            (b'C', 0x0800),
            (b'D', 0xffff),
        ] {
            c.bus.write16(TABLE + byte as u32 * 2, code);
        }
        let case = seed % 8;
        let (input, capacity): (&[u8], u32) = match case {
            0 => (b"\0", 96),
            1 => (b"A\0", 0),
            2 => (b"A\0", 2),
            3 => (b"A\0", [3, 4, 5][(seed / 8 % 3) as usize]),
            4 => (b"BC\0", [96, 5, 4, 3][(seed / 8 % 4) as usize]),
            5 => (b"ABCD\0", 96),
            6 => (b"AAAA\0", [4, 5, 3][(seed / 8 % 3) as usize]),
            _ => (b"BC\0", 4),
        };
        write_bytes(c, IN, input);
        c.g[A0][0] = sx(OUT);
        c.g[A1][0] = sx(capacity);
        c.g[A2][0] = sx(IN);
        c.g[A3][0] = sx(TABLE);
    }

    v0_pair!(typed_utf8_encode_from_8_bit, a_utf8_encode_from_8_bit);

    #[test]
    fn utf8_encode_from_8_bit_boundary() {
        fakes::boundary(
            typed_utf8_encode_from_8_bit,
            64,
            &setup_utf8_encode_from_8_bit,
        );
    }

    // --- Utf8TranslateTo8Bit. ----------------------------------------------

    // Branches: empty source; non-positive limit (max_bytes 0, 1); ASCII table map hit ('A' ->
    // 0x31), 2-byte sequence through row 2 (U+00A2 -> 0xf3), row hit with the unmapped sentinel
    // (0x42 -> 0xff), no row match ('Z', replacement 0 and 0xff), loop stop by NUL and by the
    // `max_bytes - 1` output limit, and multi-character loop back edges. Event back-edge delivery
    // is not reached at 60 Hz.
    fn setup_utf8_translate_to_8_bit(c: &mut Cpu, seed: u32) {
        common(c, seed, UTF8_TRANSLATE_TO_8_BIT);
        fill_byte(c, OUT, 64, 0xcd);
        // The old body's decoder out-word (a stale read after a four-byte lead): 0.
        c.bus.write32(STACK - 0x90, 0);
        // Rows: [0x41, 0x42] -> MAP, [0xa2, 0xa2] -> MAP+2, sentinel (end == 0).
        c.bus.write32(TABLE, b'A' as u32);
        c.bus.write32(TABLE + 4, b'B' as u32);
        c.bus.write32(TABLE + 8, MAP);
        c.bus.write32(TABLE + 12, 0xa2);
        c.bus.write32(TABLE + 16, 0xa2);
        c.bus.write32(TABLE + 20, MAP + 2);
        c.bus.write32(TABLE + 24, 0);
        c.bus.write32(TABLE + 28, 0);
        c.bus.write32(TABLE + 32, 0);
        write_bytes(c, MAP, &[0x31, 0xff, 0xf3]);
        let case = seed % 12;
        let (input, capacity): (&[u8], u32) = match case {
            10 => (b"\xf0\x9f\x99\x82\0", 96),
            11 => (b"A\xf0\x9f\x99\x82B\0", 96),
            0 => (b"\0", 96),
            1 => (b"A\0", 0),
            2 => (b"A\0", 1),
            3 => (b"A\0", 2),
            4 => (b"\xc2\xa2\0", 96),
            5 => (b"B\0", 96),
            6 => (b"AB\0", 96),
            7 => (b"AA\0", 2),
            8 => (b"A\xc2\xa2B\0", 96),
            _ => (b"Z\0", 96),
        };
        let replacement = if (seed / 4) % 2 == 0 { 0 } else { 0xff };
        write_bytes(c, IN, input);
        c.g[A0][0] = sx(OUT);
        c.g[A1][0] = sx(capacity);
        c.g[A2][0] = sx(IN);
        c.g[A3][0] = sx(replacement);
        c.g[T0][0] = sx(TABLE);
    }

    v0_pair!(typed_utf8_translate_to_8_bit, a_utf8_translate_to_8_bit);

    /// The typed body calls the decoder core and the code-point mapper directly: their entries
    /// (and the sequence-length helper inside the decoder) are dropped from the old log.
    fn map_translate(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003e_f640 | 0x003e_f770 | 0x003e_f600 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn utf8_translate_to_8_bit_boundary() {
        fakes::boundary_mapped(
            typed_utf8_translate_to_8_bit,
            96,
            &setup_utf8_translate_to_8_bit,
            map_translate,
            &[],
        );
    }

    // --- Lobby_ParseHex. -----------------------------------------------------------------------

    // Branches: empty/non-hex first byte; digit branch; lower-case a-f branch; upper-case A-F
    // branch; non-hex just past each range ('g', 'G'); the upper-case past-range test; the
    // letter-to-nibble conversion and accumulator shift/OR over several digits; the final store
    // and cursor return. No callees; the dispatcher needs `pc` at the entry.
    fn setup_lobby_parse_hex(c: &mut Cpu, seed: u32) {
        common(c, seed, LOBBY_HEX_ENTRY);
        fill_byte(c, OUT, 8, 0xcd);
        let input: &[u8] = match seed % 8 {
            0 => b"\0",
            1 => b"9\0",
            2 => b"f\0",
            3 => b"F\0",
            4 => b"1aB\xff\0",
            5 => b"ffffffff9:\0",
            6 => b"g\0",
            _ => b"G\0",
        };
        write_bytes(c, IN, input);
        c.g[A0][0] = sx(IN);
        c.g[A1][0] = sx(OUT);
    }

    v0_pair!(typed_lobby_parse_hex, a_lobby_parse_hex);

    #[test]
    fn lobby_parse_hex_boundary() {
        fakes::boundary_mapped(
            typed_lobby_parse_hex,
            64,
            &setup_lobby_parse_hex,
            fakes::kernel_map,
            &[],
        );
    }

    // --- Lobby_ParseHexRange. ------------------------------------------------------------------

    // Branches: no colon (return 0, only one parser call); colon followed by hex ending at NUL
    // (second call, next delimiter not ','), followed by ',' (returns one past the comma); empty
    // start (first stored word 0 from ':'); empty end (second stored word 0 from NUL).
    fn setup_lobby_parse_hex_range(c: &mut Cpu, seed: u32) {
        common(c, seed, LOBBY_PARSE_HEX_RANGE);
        fill_byte(c, IN, 32, 0);
        fill_byte(c, HEX_START, 8, 0xcd);
        let input: &[u8] = match seed % 5 {
            0 => b"1\0",
            1 => b"a:B\0",
            2 => b"a:B,9\0",
            3 => b":B\0",
            _ => b"a:\0",
        };
        write_bytes(c, IN, input);
        c.g[A0][0] = sx(IN);
        c.g[A1][0] = sx(HEX_START);
        c.g[A2][0] = sx(HEX_END);
    }

    v0_pair!(typed_lobby_parse_hex_range, a_lobby_parse_hex_range);

    #[test]
    fn lobby_parse_hex_range_boundary() {
        fakes::boundary(
            typed_lobby_parse_hex_range,
            40,
            &setup_lobby_parse_hex_range,
        );
    }
}

#[cfg(test)]
mod hash_tests {
    use super::*;
    use crate::difftest::{GAME_GP, Rng};
    use crate::net_fakes::*;

    /// The program's memory, for the fixtures.
    const FIRST: u32 = 0x0089_0000;
    const LIMIT: u32 = FIRST + 0x200;
    const DIGEST: u32 = OTHER;

    const RANGES: [&[u8]; 16] = [
        b"890000:890001",
        b"890000:8901ff",
        // At the limit, before the first byte, empty and the wrong way round.
        b"890000:890200",
        b"88ffff:890010",
        b"890010:890010",
        b"890011:890010",
        // Two ranges, two with one that does not count, and what follows the last.
        b"890010:890020,890100:89013f",
        b"890010:890020,1:2,00890040:00890081",
        b"890010:890020 890100:890110",
        // Ranges with a 0, then one that would count.
        b"0:890020,890010:890020",
        b"890010:0,890010:890020",
        b",890010:890020",
        b"",
        // A last range without an end has the end before it.
        b"890010:890040,890020",
        b"890010:890040,890020,890010:890011",
        b"890010:890020,",
    ];

    fn ranges(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        crate::difftest::fill(c, r, FIRST - 0x10, 0x220 / 4);
        c.bus.write32(GAME_GP + LOBBY_HASH_MINIMUM_GP, FIRST);
        c.bus.write32(GAME_GP + LOBBY_HASH_LIMIT_GP, LIMIT);
        let ranges = RANGES[(seed % 16) as usize];
        let at = pointer(r, text(c, 0, ranges));
        // As text or by its length, and only a part of it.
        let length = [u64::MAX, ranges.len() as u64, 3][(seed / 16 % 3) as usize];
        // Raw bytes, hex digits, and sizes without room for either.
        let size = [0x10, 0x21, 0x40, 0, 0x20][(seed % 5) as usize];
        let size = if size == 0x20 { u64::MAX } else { size };
        args(c, &[at, length, pointer(r, DIGEST), size]);
        if seed == 48 {
            (c.g[A0][0], c.g[A1][0]) = (0, 0);
        }
    }

    const HASH: Row = Row {
        entry: LOBBY_HASH_MEMORY_RANGES,
        table: TYPED,
        seeds: 49,
        fixture: ranges,
        exits: &[(&[], Some(0x10))],
    };

    #[test]
    fn lobby_hash_memory_ranges_boundary() {
        check(HASH);
    }

    /// The digest's hex digits: `gp+0x1aa8` points at the game's "0123456789abcdef" (0x497028),
    /// which the synthetic image does not hold.
    fn hex_digits(c: &mut Cpu) {
        const HEX_TABLE_GP: u32 = 0x1aa8;
        const DIGITS: u32 = 0x0049_7028;
        put_text(c, DIGITS, b"0123456789abcdef");
        c.bus.write32(GAME_GP + HEX_TABLE_GP, DIGITS);
    }

    fn hash(fixture: Fixture) -> Vec<u8> {
        let (_, mut c) = alone(Row { fixture, ..HASH }, 0);
        (0..0x21).map(|i| c.bus.read8(DIGEST + i)).collect()
    }

    /// The digest of the text, "hello world" and the text again.
    #[test]
    fn lobby_hash_memory_ranges_known_digest() {
        fn known(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            ranges(c, r, s, 0);
            put_text(c, FIRST, b"hello world");
            let ranges = text(c, 0, b"00890000:0089000b,0");
            args(c, &[sx(ranges), u64::MAX, sx(DIGEST), 0x21]);
            hex_digits(c);
        }
        assert_eq!(hash(known), b"c5b69f22b5038c2c476e1d492d321a37\0");
    }

    /// A first range without an end, for which the original used what the stack held.
    #[test]
    fn lobby_hash_memory_ranges_without_an_end() {
        fn endless(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            ranges(c, r, s, 0);
            let ranges = text(c, 0, b"890010");
            args(c, &[sx(ranges), u64::MAX, sx(DIGEST), 0x21]);
            dirty_stack(c);
            hex_digits(c);
        }
        assert_eq!(hash(endless), b"4862e287113ff1b3c9124d2142f68558\0");
    }
}
