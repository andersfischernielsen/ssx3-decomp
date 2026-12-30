//! `lobbyutil_2` (dirtysock, `src/dirtysock/lobbyutil.cpp`), native (cluster n21, list
//! `list-n21-dirtysock-lobbyutil-2`): the integer hash lookups/insertion, the clock stub, and
//! the SDK UTF-8 helpers.
//!
//! The hash table and its bucket/entry records stay in guest RAM at their addresses and
//! layouts, accessed through the named offsets below. Calls to every other function stay
//! `gcall`/`call_full` by address (same-unit functions included) so the call logs match the old
//! bodies'. Whole 64-bit argument lanes are forwarded where the old bodies forward them (keys
//! compared as 64-bit values, `Utf8Strip` forwarding `a0..a2`).
//!
//! Native since n47 (formerly held under Rule 4):
//!
//! - `ds_timezone` (0x003ef090): the two `0x10`-byte RTC clock records are lent guest memory
//!   handed to the typed `ssx3_game_sys::scf::get_gmt_from_rtc` /
//!   `get_local_time_from_rtc` by direct Rust calls (no longer legacy callees).
//! - `Utf8_DecodeCodePt` gained the owned core [`utf8_decode_code_pt_value`] for the typed
//!   `Utf8TranslateTo8Bit` of `lobbyutil_3`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register
//! saves (apart from the held functions' old bodies), event delivery timing (native code charges
//! no cycles; structured loop checks remain at the old heads), stale argument registers left for
//! callees that ignore them, and the dead `v0` residues of void bodies. Kernel services: none.

use crate::abi::arg;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::tags_2::poll;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::scf;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_HASH_GROW_POOL: u32 = 0x003e_e900;
const UTF8_GET_SEQ_LEN: u32 = 0x003e_f600;
const UTF8_ENCODE_FROM_UCS2_CODE_PT: u32 = 0x003e_f6f8;
const UTF8_REPLACE: u32 = 0x003e_f828;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `Lobby_Hash` header: entry count, bucket count, bucket array pointer, free-entry head.
const HASH_ENTRY_COUNT: u32 = 0x0;
const HASH_BUCKET_COUNT: u32 = 0x10;
const HASH_BUCKETS: u32 = 0x14;
const HASH_FREE_HEAD: u32 = 0x1c;

/// `Lobby_HashEntry`: next link, value, integer key.
const HASH_ENTRY_NEXT: u32 = 0x0;
const HASH_ENTRY_VALUE: u32 = 0x4;
const HASH_ENTRY_KEY: u32 = 0x8;

/// `Lobby_Hash` growth request base.
const HASH_GROW_BASE: u32 = 10;

/// UTF-8 masks and translation rows.
const UTF8_HIGH_BIT: u32 = 0x80;
const UTF8_TWO_BYTE_PREFIX: u32 = 0xc0;
const UTF8_THREE_BYTE_PREFIX: u32 = 0xe0;
const UTF8_CONTINUATION_MASK: u32 = 0x3f;
const UTF8_CONTINUATION_BITS: u32 = 6;
const UTF8_UNMAPPED_BYTE: u32 = 0xff;
const UTF8_TRANSLATION_END: u32 = 4;
const UTF8_TRANSLATION_BYTES: u32 = 8;
const UTF8_TRANSLATION_ROW: u32 = 12;

/// Loop back-edge heads.
const HASH_FIND_INT_LOOP: u32 = 0x003e_ef1c;
const HASH_DEL_INT_LOOP: u32 = 0x003e_ef70;
const MERGE_SORT_FIND_RUNS: u32 = 0x003e_f308;
const MERGE_SORT_NEXT_PASS: u32 = 0x003e_f370;
const MERGE_SORT_NEXT_PAIR: u32 = 0x003e_f3c8;
const MERGE_SORT_NEXT_ITEM: u32 = 0x003e_f3e8;
const MERGE_SORT_REST: u32 = 0x003e_f438;
const MERGE_SORT_NEXT_PLACE: u32 = 0x003e_f4d0;
const MERGE_SORT_MOVE: u32 = 0x003e_f518;
const UTF8_GET_SEQ_LEN_HEAD: u32 = 0x003e_f618;
const UTF8_TRANSLATE_CODE_PT_HEAD: u32 = 0x003e_f788;
const UTF8_REPLACE_PREFIX_HEAD: u32 = 0x003e_f880;
const UTF8_REPLACE_SEQUENCE_HEAD: u32 = 0x003e_f8b8;
const UTF8_STR_LEN_HEAD: u32 = 0x003e_f970;
const UTF8_ENCODE_FROM_UCS2_HEAD: u32 = 0x003e_f9f8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with all eight whole 64-bit register arguments and return the whole `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Call `target` with up to eight sign-extended 32-bit arguments and return the whole `v0`.
fn call_u32(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    let mut regs = [0u64; 8];
    for (i, &v) in args.iter().enumerate() {
        regs[i] = sx(v);
    }
    call_full(c, target, regs)
}

/// R5900 signed `div` remainder (`c.div`'s `hi`), for the hash bucket index.
fn ps2_div_rem(n: u32, d: u32) -> u32 {
    let n = n as i32;
    let d = d as i32;
    let r = if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    };
    r as u32
}

/// Bucket index of an integer key: `abs(key) % bucket_count`, with the old body's 32-bit
/// wrapping negation and sign-extended comparisons.
fn hash_remainder(c: &mut Cpu, table: u32, key: u64) -> u32 {
    let bucket_count = rd32(c, table.wrapping_add(HASH_BUCKET_COUNT));
    let low = key as u32;
    let n = if (key as i64) < 0 {
        0u32.wrapping_sub(low)
    } else {
        low
    };
    ps2_div_rem(n, bucket_count)
}

// --- Integer hash. -----------------------------------------------------------------------------

/// `void* Lobby_HashAddInt(Lobby_Hash* hash, int key, int value)` (0x3eeda0): insert an integer
/// key/value at the head of its bucket, growing the pool through `Lobby_HashGrowPool` when no
/// free entry remains; returns the old body's `v0` (1 on success, -1 when growth fails).
pub fn lobby_hash_add_int(c: &mut Cpu, table: u32, key: u64, value: u32) -> R<u64> {
    let remainder = hash_remainder(c, table, key);
    let free_head = rd32(c, table.wrapping_add(HASH_FREE_HEAD));
    let entry = if free_head == 0 {
        let count = rd32(c, table.wrapping_add(HASH_ENTRY_COUNT));
        let scaled = count.wrapping_mul(3).wrapping_add(HASH_GROW_BASE) as i32;
        let requested = (scaled / 2) as u32;
        let grown = call_u32(c, LOBBY_HASH_GROW_POOL, &[table, requested])?;
        if (grown as i64) <= 0 {
            return Ok(u64::MAX);
        }
        rd32(c, table.wrapping_add(HASH_FREE_HEAD))
    } else {
        free_head
    };
    let next = rd32(c, entry.wrapping_add(HASH_ENTRY_NEXT));
    wr32(c, table.wrapping_add(HASH_FREE_HEAD), next);
    wr32(c, entry.wrapping_add(HASH_ENTRY_KEY), key as u32);
    wr32(c, entry.wrapping_add(HASH_ENTRY_VALUE), value);
    let buckets = rd32(c, table.wrapping_add(HASH_BUCKETS));
    let bucket_at = buckets.wrapping_add(remainder.wrapping_mul(4));
    let head = rd32(c, bucket_at);
    wr32(c, entry.wrapping_add(HASH_ENTRY_NEXT), head);
    wr32(c, bucket_at, entry);
    let count = rd32(c, table.wrapping_add(HASH_ENTRY_COUNT));
    wr32(
        c,
        table.wrapping_add(HASH_ENTRY_COUNT),
        count.wrapping_add(1),
    );
    Ok(1)
}

/// `int Lobby_HashFindInt(Lobby_Hash* hash, int key)` (0x3eeee8): return the value stored for an
/// integer key (sign-extended as `lw` leaves it), or zero when missing.
pub fn lobby_hash_find_int(c: &mut Cpu, table: u32, key: u64) -> R<u64> {
    let remainder = hash_remainder(c, table, key);
    let buckets = rd32(c, table.wrapping_add(HASH_BUCKETS));
    let bucket_at = buckets.wrapping_add(remainder.wrapping_mul(4));
    let mut entry = rd32(c, bucket_at);
    loop {
        if entry == 0 {
            return Ok(0);
        }
        let stored_key = c.lw(entry.wrapping_add(HASH_ENTRY_KEY));
        if stored_key == key {
            return Ok(c.lw(entry.wrapping_add(HASH_ENTRY_VALUE)));
        }
        entry = rd32(c, entry.wrapping_add(HASH_ENTRY_NEXT));
        if event_due(c) {
            deliver_event_here(c, HASH_FIND_INT_LOOP);
        }
    }
}

/// `int Lobby_HashDelInt(Lobby_Hash* hash, int key)` (0x3eef40): unlink an integer key from its
/// bucket, push its entry on the free list, decrement the entry count and return the old value
/// (sign-extended), or zero when missing.
pub fn lobby_hash_del_int(c: &mut Cpu, table: u32, key: u64) -> R<u64> {
    let remainder = hash_remainder(c, table, key);
    let buckets = rd32(c, table.wrapping_add(HASH_BUCKETS));
    let mut link = buckets.wrapping_add(remainder.wrapping_mul(4));
    loop {
        let entry = rd32(c, link);
        if entry == 0 {
            return Ok(0);
        }
        let stored_key = c.lw(entry.wrapping_add(HASH_ENTRY_KEY));
        if stored_key == key {
            let next = rd32(c, entry.wrapping_add(HASH_ENTRY_NEXT));
            wr32(c, link, next);
            let free_head = rd32(c, table.wrapping_add(HASH_FREE_HEAD));
            wr32(c, entry.wrapping_add(HASH_ENTRY_NEXT), free_head);
            wr32(c, table.wrapping_add(HASH_FREE_HEAD), entry);
            let count = rd32(c, table.wrapping_add(HASH_ENTRY_COUNT));
            wr32(
                c,
                table.wrapping_add(HASH_ENTRY_COUNT),
                count.wrapping_sub(1),
            );
            return Ok(c.lw(entry.wrapping_add(HASH_ENTRY_VALUE)));
        }
        link = entry;
        if event_due(c) {
            deliver_event_here(c, HASH_DEL_INT_LOOP);
        }
    }
}

// --- DirtySDK clock stub and timezone. ---------------------------------------------------------

/// `int ds_timeinsecs(void)` (0x3ef088): the DirtySDK clock stub always returns zero.
pub fn ds_timeinsecs(_c: &mut Cpu) -> u64 {
    0
}

/// `int ds_timezone(void)` (0x3ef090): return the cached timezone offset at `gp+0x19a4`,
/// deriving it from the difference between the local and GMT conversion of a fixed RTC date
/// when unset.
///
/// The two RTC clock records are guest memory lent (`scratch::lend`) to the typed `scf`
/// conversions, called directly.
pub fn ds_timezone(c: &mut Cpu) -> R<u64> {
    const DS_TIMEZONE_GP: u32 = 0x19a4;
    /// The two clock records.
    const CLOCKS_SIZE: u32 = 0x20;
    let gp_at = (c.g[GP][0] as u32).wrapping_add(DS_TIMEZONE_GP);
    if c.lw(gp_at) == u64::MAX {
        lend(c, CLOCKS_SIZE, |c, base| -> R<()> {
            let clock1 = base;
            let clock2 = base.wrapping_add(0x10);
            c.sd(clock1, 0);
            c.sb(clock1.wrapping_add(5), 2);
            c.sb(clock1.wrapping_add(6), 1);
            c.sb(clock1.wrapping_add(7), 1);
            scf::get_gmt_from_rtc(c, clock1)?;
            let gmt = clock_seconds(c, clock1);
            c.sd(clock2, 0);
            c.sb(clock2.wrapping_add(5), 2);
            c.sb(clock2.wrapping_add(6), 1);
            c.sb(clock2.wrapping_add(7), 1);
            scf::get_local_time_from_rtc(c, clock2)?;
            let local = clock_seconds(c, clock2);
            wr32(c, gp_at, local.wrapping_sub(gmt));
            Ok(())
        })?;
    }
    Ok(c.lw(gp_at))
}

/// The day/hour/minute/second BCD bytes of an RTC clock record as seconds.
fn clock_seconds(c: &mut Cpu, clock: u32) -> u32 {
    const SECONDS_PER_MINUTE: u32 = 60;
    const SECONDS_PER_HOUR: u32 = 60 * SECONDS_PER_MINUTE;
    const SECONDS_PER_DAY: u32 = 24 * SECONDS_PER_HOUR;
    let bcd = |c: &mut Cpu, off: u32| {
        let byte = c.lbu(clock.wrapping_add(off)) as u32;
        (byte >> 4).wrapping_mul(10).wrapping_add(byte & 0xf)
    };
    let day = bcd(c, 5);
    let hour = bcd(c, 3);
    let minute = bcd(c, 2);
    let second = bcd(c, 1);
    day.wrapping_mul(SECONDS_PER_DAY)
        .wrapping_add(hour.wrapping_mul(SECONDS_PER_HOUR))
        .wrapping_add(minute.wrapping_mul(SECONDS_PER_MINUTE))
        .wrapping_add(second)
}

// --- UTF-8 helpers. ----------------------------------------------------------------------------

/// `int Utf8_GetSeqLen(unsigned char lead)` (0x3ef600): count the lead byte's sequence width as
/// the SDK does: 1 for ASCII, otherwise one more than the byte's leading one bits, at most 7.
pub fn utf8_get_seq_len(c: &mut Cpu, lead: u32) -> u64 {
    let mut v1 = lead & 0xff;
    let mut count: u32 = 1;
    if (v1 & UTF8_HIGH_BIT) != 0 {
        v1 = (v1 << 1) as i32 as u32;
        loop {
            count = count.wrapping_add(1);
            let within = (sx(count) as i64) < 7;
            v1 &= 0xff;
            if !within {
                break;
            }
            let cont = (v1 & UTF8_HIGH_BIT) != 0;
            v1 = (v1 << 1) as i32 as u32;
            if cont {
                if event_due(c) {
                    deliver_event_here(c, UTF8_GET_SEQ_LEN_HEAD);
                }
            } else {
                break;
            }
        }
    }
    sx(count)
}

/// `int Utf8_DecodeCodePt(unsigned short* out, const unsigned char* in)` (0x3ef640): decode one
/// UTF-8 sequence into UCS-2 and return its input width; an unknown lead byte falls back to
/// `Utf8_GetSeqLen`.
pub fn utf8_decode_code_pt(c: &mut Cpu, dest: u32, input: u32) -> R<u64> {
    match utf8_decode_code_pt_value(c, input) {
        DecodedCodePt::Unit { width, unit } => {
            c.sh(dest, unit as u64);
            Ok(width)
        }
        DecodedCodePt::Long { lead } => Ok(sx(call_u32(c, UTF8_GET_SEQ_LEN, &[lead])? as u32)),
    }
}

/// What one UTF-8 sequence decodes to (the owned core of [`utf8_decode_code_pt`]).
pub(crate) enum DecodedCodePt {
    /// A one-, two- or three-byte sequence: its width and the UCS-2 unit.
    Unit { width: u64, unit: u16 },
    /// A lead byte of four or more bytes: nothing is stored; the width is `Utf8_GetSeqLen(lead)`.
    Long { lead: u32 },
}

/// Owned core of [`utf8_decode_code_pt`]: decode without storing.
pub(crate) fn utf8_decode_code_pt_value(c: &mut Cpu, input: u32) -> DecodedCodePt {
    let first = c.lbu(input) as u32;
    if (first & UTF8_HIGH_BIT) == 0 {
        DecodedCodePt::Unit {
            width: 1,
            unit: (first & 0xff) as u16,
        }
    } else if (first & 0xe0) == UTF8_TWO_BYTE_PREFIX {
        let b1 = c.lbu(input.wrapping_add(1)) as u32;
        let value = ((first & 0x1f) << UTF8_CONTINUATION_BITS) | (b1 & UTF8_CONTINUATION_MASK);
        DecodedCodePt::Unit {
            width: 2,
            unit: value as u16,
        }
    } else if (first & 0xf0) == UTF8_THREE_BYTE_PREFIX {
        let b1 = c.lbu(input.wrapping_add(1)) as u32;
        let b2 = c.lbu(input.wrapping_add(2)) as u32;
        let value = ((first & 0x0f) << (UTF8_CONTINUATION_BITS * 2))
            | ((b1 & UTF8_CONTINUATION_MASK) << UTF8_CONTINUATION_BITS)
            | (b2 & UTF8_CONTINUATION_MASK);
        DecodedCodePt::Unit {
            width: 3,
            unit: value as u16,
        }
    } else {
        DecodedCodePt::Long { lead: first }
    }
}

/// `int Utf8EncodeFromUCS2CodePt(unsigned char* out, unsigned short code)` (0x3ef6f8): encode one
/// UCS-2 code point into 1, 2 or 3 UTF-8 bytes and return the width written.
pub fn utf8_encode_from_ucs2_code_pt(c: &mut Cpu, out: u32, code: u32) -> u64 {
    let cp = code & 0xffff;
    let width: u32;
    if cp < UTF8_HIGH_BIT {
        c.sb(out, cp as u64);
        width = 1;
    } else if cp < 0x800 {
        let low = (cp & UTF8_CONTINUATION_MASK) | UTF8_HIGH_BIT;
        let high = (cp >> UTF8_CONTINUATION_BITS) | UTF8_TWO_BYTE_PREFIX;
        width = 2;
        c.sb(out.wrapping_add(1), low as u64);
        c.sb(out, high as u64);
    } else {
        let mid = ((cp >> UTF8_CONTINUATION_BITS) & UTF8_CONTINUATION_MASK) | UTF8_HIGH_BIT;
        let low = (cp & UTF8_CONTINUATION_MASK) | UTF8_HIGH_BIT;
        let high = (cp >> (UTF8_CONTINUATION_BITS * 2)) | UTF8_THREE_BYTE_PREFIX;
        c.sb(out, high as u64);
        c.sb(out.wrapping_add(2), low as u64);
        width = 3;
        c.sb(out.wrapping_add(1), mid as u64);
    }
    sx(width)
}

/// `int Utf8_TranslateCodePt(unsigned char* out, const void* table, unsigned short code,
/// unsigned char replacement)` (0x3ef770): map one UCS-2 code point through the translation
/// rows; returns the number of bytes appended.
pub fn utf8_translate_code_pt(
    c: &mut Cpu,
    out: u32,
    mut table: u32,
    code: u32,
    replacement: u32,
) -> u64 {
    let orig_out = out;
    let mut at = out;
    let a2 = code & 0xffff;
    let repl_byte = replacement as u8;
    let repl_nonzero = repl_byte != 0;
    let mut mapped = false;
    loop {
        let end = c.lw(table.wrapping_add(UTF8_TRANSLATION_END));
        if (end as u32) == 0 {
            break;
        }
        let start = c.lw(table);
        if (a2 as u64) < start {
            table = table.wrapping_add(UTF8_TRANSLATION_ROW);
            if event_due(c) {
                deliver_event_here(c, UTF8_TRANSLATE_CODE_PT_HEAD);
            }
            continue;
        }
        if end < (a2 as u64) {
            table = table.wrapping_add(UTF8_TRANSLATION_ROW);
            if event_due(c) {
                deliver_event_here(c, UTF8_TRANSLATE_CODE_PT_HEAD);
            }
            continue;
        }
        let base = c.lhu(table) as u32;
        let map_ptr = c.lw(table.wrapping_add(UTF8_TRANSLATION_BYTES)) as u32;
        let index = a2.wrapping_sub(base) & 0xffff;
        let byte = c.lbu(map_ptr.wrapping_add(index)) as u32;
        if byte != UTF8_UNMAPPED_BYTE {
            c.sb(at, byte as u64);
        } else if !repl_nonzero {
            c.sb(at, byte as u64);
        } else {
            c.sb(at, repl_byte as u64);
        }
        at = at.wrapping_add(1);
        mapped = true;
        break;
    }
    if !mapped && repl_nonzero {
        c.sb(at, repl_byte as u64);
        at = at.wrapping_add(1);
    }
    sx(at.wrapping_sub(orig_out))
}

/// `int Utf8Strip(char* out, int max, const char* in)` (0x3ef808): `Utf8Replace` with the
/// zero-byte replacement mode; the `a0..a2` lanes are forwarded whole.
pub fn utf8_strip(c: &mut Cpu, a0: u64, a1: u64, a2: u64) -> R<u64> {
    call_full(c, UTF8_REPLACE, [a0, a1, a2, 0, 0, 0, 0, 0])
}

/// `int Utf8Replace(char* out, int max, const char* in, unsigned char replacement)`
/// (0x3ef828): copy the leading ASCII prefix, then rewrite/keep/drop non-ASCII sequences as the
/// SDK does; returns the old body's byte count.
pub fn utf8_replace(c: &mut Cpu, out: u32, max_len: u64, input: u32, replacement: u32) -> R<u64> {
    let repl_byte = replacement as u8;
    let repl_nonzero = repl_byte != 0;
    let mut s0: u32 = 0;
    let mut s1: u32 = 0;
    let first = c.lb(input);
    let mut nonempty = true;
    if ((first as u32) & UTF8_HIGH_BIT) == 0 {
        if (first as u8) == 0 {
            nonempty = false;
        } else {
            let mut at = input.wrapping_add(1);
            loop {
                let v1 = c.lb(at);
                let non_ascii = ((v1 as u32) & UTF8_HIGH_BIT) != 0;
                s1 = s1.wrapping_add(1);
                if non_ascii {
                    break;
                }
                if (v1 as u8) == 0 {
                    break;
                }
                at = at.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, UTF8_REPLACE_PREFIX_HEAD);
                }
            }
        }
    }
    if nonempty {
        let mut v1 = input.wrapping_add(s1);
        let ch = c.lb(v1);
        let end = (ch as u8) == 0;
        let room = (s1 as i32 as i64) < (max_len as i64);
        if !end {
            s0 = s1;
            let mut dest_ptr = out.wrapping_add(s0);
            if room {
                let mut v0 = c.lb(v1);
                loop {
                    let ascii = ((v0 as u32) & UTF8_HIGH_BIT) == 0;
                    let cur = c.lbu(v1) as u32;
                    let wrote: bool;
                    if ascii {
                        let dest = out.wrapping_add(s0);
                        s1 = s1.wrapping_add(1);
                        c.sb(dest, cur as u64);
                        wrote = true;
                    } else {
                        let byte = cur & 0xff;
                        let seq = call_u32(c, UTF8_GET_SEQ_LEN, &[byte])? as u32;
                        wrote = repl_nonzero;
                        s1 = s1.wrapping_add(seq);
                        if wrote {
                            let dest = out.wrapping_add(s0);
                            c.sb(dest, repl_byte as u64);
                        }
                    }
                    if wrote {
                        s0 = s0.wrapping_add(1);
                    }
                    v1 = input.wrapping_add(s1);
                    let next = c.lb(v1);
                    let end = (next as u8) == 0;
                    let room = (s0 as i32 as i64) < (max_len as i64);
                    if end {
                        break;
                    }
                    if !room {
                        break;
                    }
                    v0 = c.lb(v1);
                    if event_due(c) {
                        deliver_event_here(c, UTF8_REPLACE_SEQUENCE_HEAD);
                    }
                }
                dest_ptr = out.wrapping_add(s0);
            }
            c.sb(dest_ptr, 0);
            s0 = s0.wrapping_add(1);
        }
    }
    Ok(sx(s0))
}

/// `int Utf8StrLen(const char* in)` (0x3ef940): count sequences in a NUL-terminated UTF-8
/// string, skipping one past each multibyte sequence as the SDK does.
pub fn utf8_str_len(c: &mut Cpu, input: u32) -> R<u64> {
    let mut s0: u32 = 0;
    let mut count: u32 = 0;
    let first = c.lb(input);
    if (first as u8) != 0 {
        let mut at = input.wrapping_add(s0);
        let mut v0 = c.lb(at);
        loop {
            if ((v0 as u32) & UTF8_HIGH_BIT) == 0 {
                s0 = s0.wrapping_add(1);
            } else {
                let byte = c.lbu(at) as u32;
                let seq = call_u32(c, UTF8_GET_SEQ_LEN, &[byte])? as u32;
                s0 = s0.wrapping_add(seq);
            }
            at = input.wrapping_add(s0);
            v0 = c.lb(at);
            let more = (v0 as u8) != 0;
            count = count.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, UTF8_STR_LEN_HEAD);
            }
        }
    }
    Ok(sx(count))
}

/// `int Utf8EncodeFromUCS2(char* out, int size, const unsigned short* in)` (0x3ef9b8):
/// encode a NUL-terminated UCS-2 string through `Utf8EncodeFromUCS2CodePt` up to `size - 2`
/// bytes, then terminate the output; returns the byte count including the terminator.
pub fn utf8_encode_from_ucs2(c: &mut Cpu, out: u32, size: u32, input: u32) -> R<u64> {
    let limit = size.wrapping_sub(2) as i32;
    let mut count: u32 = 0;
    let mut cursor = input;
    let mut cp = c.lhu(cursor) as u32;
    let term: u32;
    if cp == 0 || limit <= 0 {
        term = out.wrapping_add(count);
    } else {
        loop {
            let dest = out.wrapping_add(count);
            cursor = cursor.wrapping_add(2);
            let width = call_u32(c, UTF8_ENCODE_FROM_UCS2_CODE_PT, &[dest, cp])? as u32;
            let next_cp = c.lhu(cursor) as u32;
            count = count.wrapping_add(width);
            if next_cp == 0 {
                term = out.wrapping_add(count);
                break;
            }
            if !((count as i32 as i64) < (limit as i64)) {
                term = out.wrapping_add(count);
                break;
            }
            if event_due(c) {
                deliver_event_here(c, UTF8_ENCODE_FROM_UCS2_HEAD);
            }
            cp = next_cp;
        }
    }
    c.sb(term, 0);
    Ok(sx(count.wrapping_add(1)))
}

// --- Lobby_MergeSort. --------------------------------------------------------------------------

/// `void Lobby_MergeSort(void* context, void* items, int count, int size, Compare* compare)`
/// (0x3ef210): sort `count` items of `size` bytes in place. `compare(context, a, b)` is above 0 if
/// `b` goes before `a`; equal items keep their order. It finds the runs that are in order, merges
/// them two by two and then moves the items. For 511 items without a run the original wrote past
/// its list of runs.
pub fn lobby_merge_sort(
    c: &mut Cpu,
    context: u64,
    items: u32,
    count: i32,
    size: u32,
    compare: u32,
) -> R<()> {
    if count < 2 {
        return Ok(());
    }
    let item = |index: usize| items.wrapping_add((index as u32).wrapping_mul(size));
    let swapped = |c: &mut Cpu, first: usize, second: usize| -> R<bool> {
        let args = [context, sx(item(first)), sx(item(second))];
        Ok(call_wide(c, compare, args)? as i64 > 0)
    };
    let count = count as usize;
    let mut runs = vec![1];
    for index in 1..count {
        if swapped(c, index - 1, index)? {
            runs.push(1);
        } else {
            *runs.last_mut().unwrap() += 1;
        }
        if index + 1 < count {
            poll(c, MERGE_SORT_FIND_RUNS);
        }
    }
    if runs.len() == 1 {
        return Ok(());
    }
    // The items by their old index, in the order so far.
    let mut order: Vec<usize> = (0..count).collect();
    while runs.len() > 1 {
        let mut merged = Vec::with_capacity(count);
        let mut lengths = Vec::with_capacity(runs.len().div_ceil(2));
        let mut rest = &order[..];
        for pair in runs.chunks(2) {
            if !merged.is_empty() {
                poll(c, MERGE_SORT_NEXT_PAIR);
            }
            let (mut left, mut right);
            (left, rest) = rest.split_at(pair[0]);
            (right, rest) = rest.split_at(pair.get(1).copied().unwrap_or(0));
            lengths.push(left.len() + right.len());
            while let [first, others @ ..] = left {
                match right {
                    [second, after @ ..] if swapped(c, *first, *second)? => {
                        merged.push(*second);
                        right = after;
                    }
                    _ => {
                        merged.push(*first);
                        left = others;
                    }
                }
                if !left.is_empty() {
                    poll(c, MERGE_SORT_NEXT_ITEM);
                }
            }
            for index in right {
                poll(c, MERGE_SORT_REST);
                merged.push(*index);
            }
        }
        order = merged;
        runs = lengths;
        if runs.len() > 1 {
            poll(c, MERGE_SORT_NEXT_PASS);
        }
    }
    // Each cycle of moves starts by taking the item that belongs in its first place.
    let mut placed = vec![false; count];
    for first in 0..count {
        if !placed[first] {
            let taken = read_bytes(c, item(order[first]), size);
            let mut slot = first;
            loop {
                placed[slot] = true;
                let free = order[slot];
                if free == first {
                    break;
                }
                let next = read_bytes(c, item(order[free]), size);
                write_bytes(c, item(free), &next);
                slot = free;
                if order[slot] != first {
                    poll(c, MERGE_SORT_MOVE);
                }
            }
            write_bytes(c, item(first), &taken);
        }
        if first + 1 < count {
            poll(c, MERGE_SORT_NEXT_PLACE);
        }
    }
    Ok(())
}

fn read_bytes(c: &mut Cpu, at: u32, size: u32) -> Vec<u8> {
    let bytes = 0..size;
    bytes
        .map(|offset| c.lbu(at.wrapping_add(offset)) as u8)
        .collect()
}

fn write_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
    for (offset, &byte) in (0..).zip(bytes) {
        c.sb(at.wrapping_add(offset), byte.into());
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

fn done_plain_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_hash_add_int(c: &mut Cpu) {
    adapt(c, e_lobby_hash_add_int)
}

fn e_lobby_hash_add_int(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_hash_add_int(c, a.w(0), a.d(1), a.w(2))?))
}

fn a_lobby_hash_find_int(c: &mut Cpu) {
    adapt(c, e_lobby_hash_find_int)
}

fn e_lobby_hash_find_int(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_hash_find_int(c, a.w(0), a.d(1))?))
}

fn a_lobby_hash_del_int(c: &mut Cpu) {
    adapt(c, e_lobby_hash_del_int)
}

fn e_lobby_hash_del_int(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_hash_del_int(c, a.w(0), a.d(1))?))
}

fn a_lobby_merge_sort(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [items, count, size, compare] = [arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4)];
    if lobby_merge_sort(c, sx(arg(c, 0)), items, count as i32, size, compare).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ds_timeinsecs(c: &mut Cpu) {
    adapt(c, e_ds_timeinsecs)
}

fn e_ds_timeinsecs(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(ds_timeinsecs(c)))
}

fn a_ds_timezone(c: &mut Cpu) {
    adapt(c, e_ds_timezone)
}

fn e_ds_timezone(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(ds_timezone(c)?))
}

fn a_utf8_get_seq_len(c: &mut Cpu) {
    adapt(c, e_utf8_get_seq_len)
}

fn e_utf8_get_seq_len(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(utf8_get_seq_len(c, a.w(0))))
}

fn a_utf8_decode_code_pt(c: &mut Cpu) {
    adapt(c, e_utf8_decode_code_pt)
}

fn e_utf8_decode_code_pt(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(utf8_decode_code_pt(c, a.w(0), a.w(1))?))
}

fn a_utf8_encode_from_ucs2_code_pt(c: &mut Cpu) {
    adapt(c, e_utf8_encode_from_ucs2_code_pt)
}

fn e_utf8_encode_from_ucs2_code_pt(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(utf8_encode_from_ucs2_code_pt(c, a.w(0), a.w(1))))
}

fn a_utf8_translate_code_pt(c: &mut Cpu) {
    adapt(c, e_utf8_translate_code_pt)
}

fn e_utf8_translate_code_pt(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(utf8_translate_code_pt(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )))
}

fn a_utf8_strip(c: &mut Cpu) {
    adapt(c, e_utf8_strip)
}

fn e_utf8_strip(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(utf8_strip(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_utf8_replace(c: &mut Cpu) {
    adapt(c, e_utf8_replace)
}

fn e_utf8_replace(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(utf8_replace(c, a.w(0), a.d(1), a.w(2), a.w(3))?))
}

fn a_utf8_str_len(c: &mut Cpu) {
    adapt(c, e_utf8_str_len)
}

fn e_utf8_str_len(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(utf8_str_len(c, a.w(0))?))
}

fn a_utf8_encode_from_ucs2(c: &mut Cpu) {
    adapt(c, e_utf8_encode_from_ucs2)
}

fn e_utf8_encode_from_ucs2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(utf8_encode_from_ucs2(c, a.w(0), a.w(1), a.w(2))?))
}

/// The replacements of this unit: (address, adapter, name).
/// ds_timeinsecs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ds_timeinsecs(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ef088;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ds_timeinsecs)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ds_timeinsecs(c);
        done_plain_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Utf8_DecodeCodePt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utf8_decode_code_pt(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ef640;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utf8_decode_code_pt)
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
        let ra = c.g[RA][0];
        let r = utf8_decode_code_pt(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Utf8EncodeFromUCS2CodePt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utf8_encode_from_ucs2_code_pt(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ef6f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utf8_encode_from_ucs2_code_pt)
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
        let ra = c.g[RA][0];
        let r = utf8_encode_from_ucs2_code_pt(c, x0, x1);
        done_plain_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Lobby_MergeSort called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_merge_sort(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ef210;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_merge_sort)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let [items, count, size, compare] = [x1, x2, x3, x4];
        if lobby_merge_sort(c, sx(x0), items, count as i32, size, compare).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_f210, a_lobby_merge_sort, "Lobby_MergeSort"),
    (0x003e_eda0, a_lobby_hash_add_int, "Lobby_HashAddInt"),
    (0x003e_eee8, a_lobby_hash_find_int, "Lobby_HashFindInt"),
    (0x003e_ef40, a_lobby_hash_del_int, "Lobby_HashDelInt"),
    (0x003e_f088, a_ds_timeinsecs, "ds_timeinsecs"),
    (0x003e_f090, a_ds_timezone, "ds_timezone"),
    (0x003e_f600, a_utf8_get_seq_len, "Utf8_GetSeqLen"),
    (0x003e_f640, a_utf8_decode_code_pt, "Utf8_DecodeCodePt"),
    (
        0x003e_f6f8,
        a_utf8_encode_from_ucs2_code_pt,
        "Utf8EncodeFromUCS2CodePt",
    ),
    (
        0x003e_f770,
        a_utf8_translate_code_pt,
        "Utf8_TranslateCodePt",
    ),
    (0x003e_f808, a_utf8_strip, "Utf8Strip"),
    (0x003e_f828, a_utf8_replace, "Utf8Replace"),
    (0x003e_f940, a_utf8_str_len, "Utf8StrLen"),
    (0x003e_f9b8, a_utf8_encode_from_ucs2, "Utf8EncodeFromUCS2"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2830;
    const MAGIC: u32 = 0x5e21_0014;

    const CFG: u32 = DATA + 0x10100;
    const CFG_GROW_OK: u32 = 0x00;
    const CFG_GROW_HEAD: u32 = 0x04;

    const HASH_TABLE: u32 = DATA + 0x20000;
    const HASH_BUCKETS_AT: u32 = DATA + 0x20100;
    const HASH_FIRST: u32 = DATA + 0x20200;
    const HASH_SECOND: u32 = DATA + 0x20210;
    const HASH_FREE: u32 = DATA + 0x20220;

    const TEXT_OUT: u32 = DATA + 0x21000;
    const TEXT_IN: u32 = DATA + 0x22000;
    const TEXT_TABLE: u32 = DATA + 0x23000;
    const TEXT_MAP: u32 = DATA + 0x23400;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put16(c: &mut Cpu, at: u32, v: u16) {
        c.bus.write16(at, v);
    }

    fn put8(c: &mut Cpu, at: u32, v: u8) {
        c.bus.write8(at, v);
    }

    fn fill_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), b);
        }
    }

    fn clear_bytes(c: &mut Cpu, at: u32, len: u32) {
        for i in 0..len {
            c.bus.write8(at.wrapping_add(i), 0);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        // Consume one draw so fixtures vary independently of the scramble seed.
        let _ = r.next_u32();
        r
    }

    fn setup_leaf(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        let _ = r.next_u32();
        r
    }

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_hash_grow(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let table = c.g[A0][0] as u32;
        let ok = c.bus.read32(CFG + CFG_GROW_OK);
        if ok != 0 {
            let head = c.bus.read32(CFG + CFG_GROW_HEAD);
            c.bus.write32(table.wrapping_add(HASH_FREE_HEAD), head);
            answer(c, 1);
        } else {
            answer(c, 0xffff_ffff);
        }
    }

    fn arm(c: &mut Cpu) {
        hook(0x003e_e900, fake_hash_grow);
        c.bus.write32(GATE, MAGIC);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = setup(c, seed, entry);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = setup_leaf(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn test_rem(key: u64, bucket_count: u32) -> u32 {
        let low = key as u32;
        let n = if (key as i64) < 0 {
            0u32.wrapping_sub(low)
        } else {
            low
        };
        ps2_div_rem(n, bucket_count)
    }

    // --- Lobby_HashAddInt. ---------------------------------------------------------------------
    // Branches: free head present (no grow call) and absent with Lobby_HashGrowPool succeeding
    // (fake installs a free entry) or failing (returns -1); positive, zero, negative and
    // i32::MIN keys; bucket counts 2/3/4/8; non-empty and empty bucket heads; count wrap.

    #[test]
    fn lobby_hash_add_int_boundary() {
        run(a_lobby_hash_add_int, 0x003e_eda0, 160, &|c, r, seed| {
            fill(c, r, HASH_TABLE, 0x20 / 4);
            fill(c, r, HASH_BUCKETS_AT, 8);
            fill(c, r, HASH_FIRST, 0x30 / 4);
            fill(c, r, HASH_SECOND, 4);
            put32(c, HASH_FREE, 0);
            let bucket_count = [2u32, 3, 4, 8][((seed / 4) % 4) as usize];
            let mode = seed % 4;
            let free_head = if mode == 0 { HASH_FREE } else { 0 };
            let grow_ok = if seed % 8 == 7 { 0 } else { 1 };
            put32(c, HASH_TABLE + HASH_ENTRY_COUNT, 2 + (seed % 5));
            put32(c, HASH_TABLE + HASH_BUCKET_COUNT, bucket_count);
            put32(c, HASH_TABLE + HASH_BUCKETS, HASH_BUCKETS_AT);
            put32(c, HASH_TABLE + HASH_FREE_HEAD, free_head);
            put32(c, CFG + CFG_GROW_OK, grow_ok);
            put32(c, CFG + CFG_GROW_HEAD, HASH_FREE);
            let key_lo = match seed % 8 {
                0 => 0u32,
                1 => 7,
                2 => (-7i32) as u32,
                3 => 0x8000_0000,
                4 => 0xffff_ffff,
                5 => 0x1234_5678,
                6 => 1,
                _ => r.next_u32(),
            };
            let key = if seed % 16 == 3 {
                0xffff_ffff_0000_0000 | key_lo as u64
            } else {
                sx(key_lo)
            };
            let rem = test_rem(key, bucket_count);
            let bucket = HASH_BUCKETS_AT.wrapping_add(rem.wrapping_mul(4));
            put32(c, bucket, if seed % 5 == 0 { HASH_SECOND } else { 0 });
            c.g[A0][0] = sx(HASH_TABLE);
            c.g[A1][0] = key;
            c.g[A2][0] = sx(r.next_u32() | 1);
        });
    }

    // --- Lobby_HashFindInt / Lobby_HashDelInt. -------------------------------------------------
    // Branches: empty bucket; hit on the first entry; hit on a chained entry (link update);
    // miss after walking the chain (event back edge not made due); positive, zero, negative and
    // i32::MIN keys; noncanonical high key word; values with either sign bit.

    fn hash_lookup_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, HASH_TABLE, 0x20 / 4);
        fill(c, r, HASH_BUCKETS_AT, 8);
        fill(c, r, HASH_FIRST, 0x30 / 4);
        let bucket_count = [2u32, 3, 4, 8][((seed / 4) % 4) as usize];
        put32(c, HASH_TABLE + HASH_ENTRY_COUNT, 2);
        put32(c, HASH_TABLE + HASH_BUCKET_COUNT, bucket_count);
        put32(c, HASH_TABLE + HASH_BUCKETS, HASH_BUCKETS_AT);
        put32(c, HASH_TABLE + HASH_FREE_HEAD, HASH_FREE);
        let needle = match seed % 8 {
            0 => 0i32,
            1 => 7,
            2 => -7,
            3 => 0x8000_0000u32 as i32,
            4 => 0x7fff_ffff,
            5 => -1,
            6 => 0x1234,
            _ => r.next_u32() as i32,
        };
        let key_lo = needle as u32;
        let key = if seed % 16 == 9 {
            0x0000_0001_0000_0000 | key_lo as u64
        } else {
            sx(key_lo)
        };
        let rem = test_rem(key, bucket_count);
        let bucket = HASH_BUCKETS_AT.wrapping_add(rem.wrapping_mul(4));
        let variant = (seed / 8) % 4;
        put32(c, HASH_FIRST + HASH_ENTRY_VALUE, r.next_u32() | 1);
        put32(c, HASH_SECOND + HASH_ENTRY_VALUE, r.next_u32() | 1);
        match variant {
            0 => {
                put32(c, bucket, 0);
                put32(c, HASH_FIRST, 0);
                put32(c, HASH_FIRST + HASH_ENTRY_KEY, key_lo.wrapping_add(1));
            }
            1 => {
                put32(c, bucket, HASH_FIRST);
                put32(c, HASH_FIRST, 0);
                put32(c, HASH_FIRST + HASH_ENTRY_KEY, key_lo);
            }
            2 => {
                put32(c, bucket, HASH_FIRST);
                put32(c, HASH_FIRST, HASH_SECOND);
                put32(c, HASH_FIRST + HASH_ENTRY_KEY, key_lo.wrapping_add(1));
                put32(c, HASH_SECOND, 0);
                put32(c, HASH_SECOND + HASH_ENTRY_KEY, key_lo);
            }
            _ => {
                put32(c, bucket, HASH_FIRST);
                put32(c, HASH_FIRST, 0);
                put32(c, HASH_FIRST + HASH_ENTRY_KEY, key_lo.wrapping_add(1));
            }
        }
        c.g[A0][0] = sx(HASH_TABLE);
        c.g[A1][0] = key;
    }

    #[test]
    fn lobby_hash_find_int_boundary() {
        run_leaf(a_lobby_hash_find_int, 0x003e_eee8, 96, &|c, r, seed| {
            hash_lookup_fixture(c, r, seed)
        });
    }

    #[test]
    fn lobby_hash_del_int_boundary() {
        run_leaf(a_lobby_hash_del_int, 0x003e_ef40, 96, &|c, r, seed| {
            hash_lookup_fixture(c, r, seed)
        });
    }

    // --- ds_timeinsecs. ------------------------------------------------------------------------

    #[test]
    fn ds_timeinsecs_boundary() {
        run_leaf(a_ds_timeinsecs, 0x003e_f088, 16, &|_c, _r, _seed| {});
    }

    // --- ds_timezone. ---------------------------------------------------------------------------
    // Branches: cached word unset (cold: both SCE conversions run and rewrite the cache) and
    // cached 0 / 3600 / -18000 (warm: cache returned unchanged). The two `sceScf*fromRTC`
    // entries of the old body are not compared (the typed side calls the typed conversions
    // directly; their own callees are compared as they are called).

    fn map_timezone(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0040_bfd8 | 0x0040_bfe0 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn ds_timezone_boundary() {
        let entry = 0x003e_f090u32;
        fakes::boundary_mapped(
            a_ds_timezone,
            64,
            &|c, seed| {
                let _ = setup(c, seed, entry);
                // Select the SDK's precached development-kit settings path so the SCE
                // conversions read the config bytes instead of opening the ROM file.
                put8(c, 0x0045_3400, b'0');
                put8(c, 0x0045_3404, b'T');
                put8(c, 0x0045_33fe, 0);
                let cached = [0xffff_ffffu32, 0, 3600, (-18000i32) as u32][(seed % 4) as usize];
                put32(c, GAME_GP + 0x19a4, cached);
            },
            map_timezone,
            &[],
        );
    }

    // --- Utf8_GetSeqLen. ----------------------------------------------------------------------
    // Branches: ASCII lead (no loop) and non-ASCII leads with 1..7 leading one bits (the last
    // iteration stops at the seven-byte limit); high 32 bits of a0 ignored by the mask.

    #[test]
    fn utf8_get_seq_len_boundary() {
        run_leaf(a_utf8_get_seq_len, 0x003e_f600, 96, &|c, _r, seed| {
            let leads = [
                0x00u32, 0x01, 0x7f, 0x80, 0x81, 0xbf, 0xc0, 0xc2, 0xdf, 0xe0, 0xef, 0xf0, 0xf7,
                0xf8, 0xfb, 0xfc, 0xfd, 0xfe, 0xff,
            ];
            let lead = leads[(seed % leads.len() as u32) as usize];
            c.g[A0][0] = 0x1234_5678_ffff_ff00 | lead as u64;
        });
    }

    // --- Utf8_DecodeCodePt. -------------------------------------------------------------------
    // Branches: ASCII; two-byte lead; three-byte lead; unknown lead falling back to
    // Utf8_GetSeqLen (input and output both stay in fixture RAM).

    #[test]
    fn utf8_decode_code_pt_boundary() {
        run(a_utf8_decode_code_pt, 0x003e_f640, 120, &|c, r, seed| {
            fill(c, r, TEXT_OUT, 0x40 / 4);
            clear_bytes(c, TEXT_IN, 0x20);
            match seed % 5 {
                0 => {
                    let b = (seed % 0x80) as u8;
                    put8(c, TEXT_IN, b);
                }
                1 => {
                    let b0 = [0xc2u8, 0xdf, 0xc0, 0xc3][(seed / 5 % 4) as usize];
                    let b1 = (0x80u8).wrapping_add((seed % 0x40) as u8);
                    put8(c, TEXT_IN, b0);
                    put8(c, TEXT_IN + 1, b1);
                }
                2 => {
                    let b0 = [0xe2u8, 0xef, 0xe0, 0xe3][(seed / 5 % 4) as usize];
                    let b1 = (0x80u8).wrapping_add((seed % 0x40) as u8);
                    let b2 = (0x80u8).wrapping_add(((seed / 2) % 0x40) as u8);
                    put8(c, TEXT_IN, b0);
                    put8(c, TEXT_IN + 1, b1);
                    put8(c, TEXT_IN + 2, b2);
                }
                3 => {
                    let lead = [0x80u8, 0xbf, 0xf0, 0xff, 0xf8][(seed / 5 % 5) as usize];
                    put8(c, TEXT_IN, lead);
                }
                _ => {
                    let lead = [0xfeu8, 0x90, 0xf1, 0xf4][(seed / 5 % 4) as usize];
                    put8(c, TEXT_IN, lead);
                }
            }
            c.g[A0][0] = sx(TEXT_OUT);
            c.g[A1][0] = sx(TEXT_IN);
        });
    }

    // --- Utf8EncodeFromUCS2CodePt. ------------------------------------------------------------
    // Branches: ASCII; two-byte (0x80 and 0x7ff); three-byte (0x800, 0xd800, 0xffff); high 16
    // bits of the code point ignored by the 0xffff mask.

    #[test]
    fn utf8_encode_from_ucs2_code_pt_boundary() {
        run_leaf(
            a_utf8_encode_from_ucs2_code_pt,
            0x003e_f6f8,
            80,
            &|c, r, seed| {
                fill(c, r, TEXT_OUT, 0x40 / 4);
                let codes = [
                    0x0000u32, 0x007f, 0x0080, 0x07ff, 0x0800, 0xd800, 0xffff, 0x20ac,
                ];
                let code = codes[(seed % codes.len() as u32) as usize];
                c.g[A0][0] = sx(TEXT_OUT);
                c.g[A1][0] = 0x1234_5678_ffff_0000 | code as u64;
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
            },
        );
    }

    // --- Utf8_TranslateCodePt. ----------------------------------------------------------------
    // Branches: row skipped below start / above end (including a negative start compared as a
    // 64-bit value); mapped byte kept; 0xff mapped byte with zero replacement writing 0xff and
    // nonzero replacement substituted; no row matched with zero/nonzero replacement; codepoint
    // low-16 mask.

    fn write_translation_table(c: &mut Cpu) {
        clear_bytes(c, TEXT_TABLE, 0x40);
        clear_bytes(c, TEXT_MAP, 0x20);
        // Row 0: 0x41..=0x43 -> [0x31, 0xff, 0x32].
        put32(c, TEXT_TABLE + 0, 0x41);
        put32(c, TEXT_TABLE + UTF8_TRANSLATION_END, 0x43);
        put32(c, TEXT_TABLE + UTF8_TRANSLATION_BYTES, TEXT_MAP);
        // Row 1: 0x100..=0x102 -> [0xff, 0x41, 0x42].
        let row1 = TEXT_TABLE + UTF8_TRANSLATION_ROW;
        put32(c, row1 + 0, 0x100);
        put32(c, row1 + UTF8_TRANSLATION_END, 0x102);
        put32(c, row1 + UTF8_TRANSLATION_BYTES, TEXT_MAP + 4);
        // Row 2: negative start (sign-extended), skipped by the unsigned compare.
        let row2 = TEXT_TABLE + 2 * UTF8_TRANSLATION_ROW;
        put32(c, row2 + 0, 0xffff_ffff);
        put32(c, row2 + UTF8_TRANSLATION_END, 0x1234);
        put32(c, row2 + UTF8_TRANSLATION_BYTES, TEXT_MAP + 8);
        // Row 3: terminator.
        let row3 = TEXT_TABLE + 3 * UTF8_TRANSLATION_ROW;
        put32(c, row3 + UTF8_TRANSLATION_END, 0);
        fill_bytes(c, TEXT_MAP, &[0x31, 0xff, 0x32, 0xff, 0x41, 0x42, 0x99]);
    }

    #[test]
    fn utf8_translate_code_pt_boundary() {
        run_leaf(a_utf8_translate_code_pt, 0x003e_f770, 128, &|c, r, seed| {
            write_translation_table(c);
            fill(c, r, TEXT_OUT, 0x40 / 4);
            let codes = [
                0x0000u32, 0x0040, 0x0041, 0x0042, 0x0043, 0x0044, 0x00ff, 0x0100, 0x0101, 0x0102,
                0x0103, 0xffff, 0x12345,
            ];
            let repls = [0u32, 0xff, 0x3f, 0x41, 0x80];
            let code = codes[(seed % codes.len() as u32) as usize];
            let repl = repls[((seed / 13) % repls.len() as u32) as usize];
            c.g[A0][0] = sx(TEXT_OUT);
            c.g[A1][0] = sx(TEXT_TABLE);
            c.g[A2][0] = sx(code);
            c.g[A3][0] = 0x1234_5678_0000_0000 | repl as u64 | (r.next_u32() as u64 & 0xff00);
        });
    }

    // --- Utf8Strip. ---------------------------------------------------------------------------
    // Branches: forwarded through Utf8Replace with replacement 0; empty, ASCII-only, two-byte,
    // three-byte, four-byte lead, mixed ASCII/non-ASCII, and small output caps.

    fn string_fixture(seed: u32, index: u32) -> &'static [u8] {
        let cases: [&[u8]; 8] = [
            b"\0",
            b"A\0",
            b"\xc2\xa2\0",
            b"Z\0",
            b"A\xc2\xa2z\0",
            b"\xe2\x82\xacB\0",
            b"\xf0\x9f\x99\x82AB\0",
            b"AB\0",
        ];
        cases[((seed + index) % 8) as usize]
    }

    fn utf8_in_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, TEXT_OUT, 0x400 / 4);
        clear_bytes(c, TEXT_IN, 0x400);
        fill_bytes(c, TEXT_IN, string_fixture(seed, 0));
    }

    #[test]
    fn utf8_strip_boundary() {
        run(a_utf8_strip, 0x003e_f808, 64, &|c, r, seed| {
            utf8_in_fixture(c, r, seed);
            let max = [96u32, 1, 2, 3][((seed / 8) % 4) as usize];
            c.g[A0][0] = sx(TEXT_OUT);
            c.g[A1][0] = sx(max);
            c.g[A2][0] = sx(TEXT_IN);
            c.g[A3][0] = sx(0xff);
        });
    }

    // --- Utf8Replace. ------------------------------------------------------------------------
    // Branches: empty input; initial ASCII NUL scan; all-ASCII input ending at NUL; non-ASCII
    // rewrite with replacement 0/0xff/other; ASCII byte copied; room false before the loop;
    // loop stopping on NUL or on the output cap; unknown/4-byte leads through GetSeqLen.

    #[test]
    fn utf8_replace_boundary() {
        run(a_utf8_replace, 0x003e_f828, 160, &|c, r, seed| {
            utf8_in_fixture(c, r, seed);
            let max = [96u32, 96, 96, 8, 3, 1][((seed / 8) % 6) as usize];
            let repl = [0u32, 0xff, b'?' as u32, 0x80][((seed / 48) % 4) as usize];
            c.g[A0][0] = sx(TEXT_OUT);
            c.g[A1][0] = sx(max);
            c.g[A2][0] = sx(TEXT_IN);
            c.g[A3][0] = sx(repl);
        });
    }

    // --- Utf8StrLen. -------------------------------------------------------------------------
    // Branches: empty string (no loop); ASCII-only (no GetSeqLen); one or more multibyte
    // sequences through GetSeqLen, whose width skips one byte past the sequence.

    #[test]
    fn utf8_str_len_boundary() {
        run(a_utf8_str_len, 0x003e_f940, 120, &|c, r, seed| {
            fill(c, r, TEXT_IN, 0x400 / 4);
            clear_bytes(c, TEXT_IN, 0x400);
            let cases: [&[u8]; 8] = [
                b"\0",
                b"A\0",
                b"AB\0",
                b"\xc2\xa2\0",
                b"\xe2\x82\xac\0",
                b"A\xc2\xa2z\0",
                b"\xf0\x9f\x99\x82AB\0",
                b"\xc0\x80\xe0\x80\x80\0",
            ];
            fill_bytes(c, TEXT_IN, cases[(seed % 8) as usize]);
            c.g[A0][0] = sx(TEXT_IN);
        });
    }

    // --- Utf8EncodeFromUCS2. -----------------------------------------------------------------
    // Branches: empty input; size-2 <= 0 (sizes 1, 2, -1); single and multiple code points;
    // ASCII/two-byte/three-byte widths; stopping on input NUL or on the output bound
    // (`count < size - 2`); terminator written at the final count.

    #[test]
    fn utf8_encode_from_ucs2_boundary() {
        run(a_utf8_encode_from_ucs2, 0x003e_f9b8, 96, &|c, r, seed| {
            fill(c, r, TEXT_OUT, 0x400 / 4);
            clear_bytes(c, TEXT_IN, 0x100);
            let cases: [&[u16]; 8] = [
                &[0],
                &[0x7f, 0],
                &[0x80, 0],
                &[0x7ff, 0],
                &[0x800, 0],
                &[0xffff, 0],
                &[0x41, 0x80, 0xffff, 0],
                &[0x7f, 0x7ff, 0x800, 0],
            ];
            for (i, &cp) in cases[(seed % 8) as usize].iter().enumerate() {
                put16(c, TEXT_IN + 2 * i as u32, cp);
            }
            let size = [96u32, 8, 4, 3, 1, 0xffff_ffff][((seed / 8) % 6) as usize];
            c.g[A0][0] = sx(TEXT_OUT);
            c.g[A1][0] = sx(size);
            c.g[A2][0] = sx(TEXT_IN);
            let _ = r;
        });
    }
}

#[cfg(test)]
mod sort_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::net_fakes::*;

    const SORT: u32 = 0x003e_f210;
    const ITEMS: u32 = OBJECT + 0x3000;

    /// The function returns nothing; the original leaves an address of its frame.
    fn old(c: &mut Cpu) {
        ssx3_game_base::difftest::fakes::deleted_body(c);
        c.g[V0][0] = 0;
    }

    fn typed(c: &mut Cpu) {
        TYPED.iter().find(|row| row.0 == SORT).unwrap().1(c);
        c.g[V0][0] = 0;
    }

    const TABLE: Table = &[(SORT, typed, "")];

    fn key(c: &mut Cpu, item: u32) -> i64 {
        (c.bus.read8(item) as i64) | (c.bus.read8(item + 1) as i64) << 8
    }

    /// The difference of the two keys, for odd ones in the upper half of the register.
    fn by_key(c: &mut Cpu) -> u64 {
        let [first, second] = [A1, A2].map(|r| c.g[r][0] as u32);
        let [first, second] = [first, second].map(|item| key(c, item));
        ((first - second) << (32 * (first & 1))) as u64
    }

    /// The keys of `count` items, by the order they are in.
    fn keys(r: &mut Rng, order: u32, count: u32) -> Vec<u32> {
        let from = |key: fn(u32, u32) -> u32| (0..count).map(|i| key(i, count)).collect();
        match order {
            0 => from(|i, _| i + 3),
            1 => from(|i, count| count - i + 3),
            2 => vec![7; count as usize],
            // Two runs; runs of three; the last item goes first.
            3 => from(|i, count| 2 * i % count.max(1)),
            4 => from(|i, _| i % 3 * 0x100 + i / 3),
            5 => from(|i, count| if i + 1 == count { 0 } else { i + 1 }),
            // Many equal items, and hardly any.
            6 => (0..count).map(|_| r.next_u32() % 4).collect(),
            _ => (0..count).map(|_| r.next_u32() & 0xffff).collect(),
        }
    }

    const ORDERS: u32 = 8;

    /// Items with these keys, and their old index after it.
    fn put_items(c: &mut Cpu, r: &mut Rng, s: &mut Script, keys: &[u32], size: u32) {
        for (i, key) in (0u32..).zip(keys) {
            for (at, value) in (0..).zip([*key, key >> 8, i, i >> 8]) {
                c.bus.write8(ITEMS + size * i + at, value as u8);
            }
        }
        s.reply(COMPARE, by_key);
        let words = [
            rand64(r),
            pointer(r, ITEMS),
            keys.len() as u64,
            size.into(),
            sx(COMPARE),
        ];
        args(c, &words);
    }

    const COUNTS: [u32; 9] = [0, 1, 2, 3, 4, 5, 8, 11, 17];

    /// Every order with every count: `ORDERS` in the low digit.
    fn small(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let turn = seed / ORDERS;
        let count = COUNTS[(turn % 9) as usize];
        let keys = keys(r, seed % ORDERS, count);
        let size = [4, 0x14, 5, 0x44][(seed % 4) as usize];
        put_items(c, r, s, &keys, size);
        if turn == 9 {
            c.g[A2][0] = u64::MAX;
        }
    }

    #[test]
    fn lobby_merge_sort_boundary() {
        let exits: Exits = &[
            (&[], Some(0)),
            (&[COMPARE], Some(0)),
            (&[COMPARE; 2], Some(0)),
        ];
        check(row(TABLE, (SORT, old), 10 * ORDERS, small, exits));
    }

    /// Long lists, which the original keeps on the heap, and items that do not fit in its frame.
    #[test]
    fn lobby_merge_sort_big_boundary() {
        const SHAPES: [(u32, u32); 6] = [
            (512, 4),
            (513, 0x14),
            (300, 0x24),
            (510, 8),
            (9, 0x400),
            (9, 0x401),
        ];
        fn big(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            let (count, size) = SHAPES[(seed / ORDERS) as usize];
            let keys = keys(r, seed % ORDERS, count);
            put_items(c, r, s, &keys, size);
        }
        let seeds = SHAPES.len() as u32 * ORDERS;
        check_answers(row(TABLE, (SORT, old), seeds, big, &[]));
    }

    /// 511 runs, which are too many for the original's frame.
    #[test]
    fn lobby_merge_sort_most_runs() {
        fn runs(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            let keys = keys(r, 1, 511);
            put_items(c, r, s, &keys, 4);
        }
        let (_, mut c) = alone(row(TABLE, (SORT, old), 1, runs, &[]), 0);
        for i in 0..511 {
            let item = c.bus.read32(ITEMS + 4 * i);
            assert_eq!(item, (510 - i) << 16 | (i + 4));
        }
    }
}
