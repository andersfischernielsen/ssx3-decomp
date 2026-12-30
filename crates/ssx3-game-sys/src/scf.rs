//! libscf, the system configuration (OSD settings, ROM version, RTC clock helpers), native
//! (`docs/plans/single-loop.md`, cluster n3, unit "scf").
//!
//! Replaces `libscf_*` / `sceScf*` (0x40b938..0x40bfe0) in the order of
//! `target/gate/native/n3/list-n3-w1-scf.txt`: the ROMVER cache, the OSD getters, the BCD
//! helpers and the clock arithmetic. Every function is `fn(&mut Cpu, ..) -> R<..>` over typed
//! values; the `a_*` functions are the thin register adapters of [`TYPED`].
//!
//! Kept on purpose:
//! - The ROMVER cache stays in guest RAM (`ROMVER_CACHED` / `ROMVER_KIND`): other register-level
//!   code reads it and the T10K fallback bytes (`T10K_*`).
//! - `GetOsdConfigParam` / `GetOsdConfigParam2` write into a buffer in guest memory: the getters
//!   lend a 0x20-byte stack buffer for it (`scratch::lend`), which is the callee's output
//!   parameter and not a local of the typed body.
//! - Calls into the other `libscf` functions, `sceOpen` / `sceRead` / `sceClose` and the OSD
//!   syscall wrappers stay `gcall`s by address (their call logs are compared by the tests).
//!
//! Not reproduced on purpose: cycle charges, the event delivery inside the clock carry loops
//! (native code charges no cycles; the loops end by themselves), stack garbage, and month
//! bytes outside 1..=12 (the old day carries read the stack beyond the 12-byte table: here such
//! a month has length 0).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const READ_ROM_VER: u32 = 0x0040_b938;
const IS_T10K: u32 = 0x0040_b9a8;
const GET_TIME_ZONE: u32 = 0x0040_bae8;
const GET_SUMMER_TIME: u32 = 0x0040_bba0;
const BIN_TO_BCD: u32 = 0x0040_bc70;
const BCD_TO_BIN: u32 = 0x0040_bca0;
const CLOCK_BCD_TO_BIN: u32 = 0x0040_bcc0;
const CLOCK_BIN_TO_BCD: u32 = 0x0040_bd28;
const CLOCK_INC_DAY: u32 = 0x0040_bd90;
const CLOCK_DEC_DAY: u32 = 0x0040_be48;
const CLOCK_INC_HOUR: u32 = 0x0040_bef0;
const CLOCK_DEC_HOUR: u32 = 0x0040_bf20;
const CLOCK_ADD_MINUTES: u32 = 0x0040_bf48;
/// `GetOsdConfigParam(u32 *out)`.
const GET_OSD_PARAM: u32 = 0x0042_3e50;
/// `GetOsdConfigParam2(void *out, u32 size, u32 offset)`.
const GET_OSD_PARAM2: u32 = 0x0042_40b0;

const NO_ARGS: [u32; 0] = [];

// --- Guest data. -------------------------------------------------------------------------------

/// The ROMVER cache: nonzero first byte means the version string is cached here.
const ROMVER_CACHED: u32 = 0x0045_3400;
/// Second ROMVER byte (offset 4): `'T'` marks a TOOL/T10K machine.
const ROMVER_KIND: u32 = 0x0045_3404;
/// Bytes of the version string `sceRead` fetches.
const ROMVER_LEN: u32 = 0xe;
/// The path `"rom0:ROMVER"`.
const ROMVER_PATH: u32 = 0x0049_8220;
/// The T10K fallback settings the getters return on such a machine.
const T10K_TIME_ZONE: u32 = 0x0045_33f8;
const T10K_ASPECT: u32 = 0x0045_33fa;
const T10K_DATE_FORMAT: u32 = 0x0045_33fb;
const T10K_LANGUAGE: u32 = 0x0045_33fc;
const T10K_SPDIF: u32 = 0x0045_33fd;
const T10K_SUMMER_TIME: u32 = 0x0045_33fe;
const T10K_TIME_NOTATION: u32 = 0x0045_33ff;
/// The 12 month lengths in ROM (31 28 31 30 ...).
const MONTH_TABLE: u32 = 0x0049_8230;

/// RTC clock layout of the `libscf_Clock*` helpers (bytes: `+0` and `+4` are carried, never
/// converted): seconds, minutes, hours, day-of-month, month, year.
const CLOCK_SEC: u32 = 0x1;
const CLOCK_MIN: u32 = 0x2;
const CLOCK_HOUR: u32 = 0x3;
const CLOCK_DAY: u32 = 0x5;
const CLOCK_MONTH: u32 = 0x6;
const CLOCK_YEAR: u32 = 0x7;

/// Size of the output buffer of the OSD config calls.
const OSD_BUFFER: u32 = 0x20;
/// Offset of the extra OSD byte (`GetOsdConfigParam2`'s output) in that buffer.
const OSD_EXTRA: u32 = 4;
/// Timezone of an OSD config with no region: 540 minutes (JST).
const DEFAULT_TIME_ZONE: i32 = 0x21c;

// --- Helpers. ----------------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `GetOsdConfigParam(buf)`, then the config word it stored.
fn osd_word(c: &mut Cpu, buf: u32) -> R<u32> {
    gcall(c, GET_OSD_PARAM, [buf])?;
    Ok(c.lw(buf) as u32)
}

/// Bits 13..15 of the OSD config word: nonzero when the config has a region.
fn has_region(word: u32) -> bool {
    (word >> 13) & 0x7 != 0
}

/// The extra OSD byte (`GetOsdConfigParam2(buf + 4, 1, 1)`).
fn osd_extra(c: &mut Cpu, buf: u32) -> R<u32> {
    gcall(c, GET_OSD_PARAM2, [buf + OSD_EXTRA, 1, 1])?;
    Ok(c.lbu(buf + OSD_EXTRA) as u32)
}

/// Whether this is a T10K machine (`libscf_IsT10K`, called by address).
fn t10k(c: &mut Cpu) -> R<bool> {
    Ok(gcall(c, IS_T10K, NO_ARGS)? != 0)
}

fn bcd_to_bin_value(bcd: u8) -> u8 {
    bcd.wrapping_sub(6u8.wrapping_mul(bcd >> 4))
}

fn bin_to_bcd_value(bin: u8) -> u8 {
    bin.wrapping_add(6u8.wrapping_mul(bin / 10))
}

// --- ROMVER. -----------------------------------------------------------------------------------

/// `char *libscf_ReadRomVer(void)` (0x40b938): the cached `rom0:ROMVER` version string, read
/// from disc the first time.
pub fn read_rom_ver(c: &mut Cpu) -> R<u32> {
    if c.lbu(ROMVER_CACHED) == 0 {
        let fd = crate::fs::call_sce_open(c, ROMVER_PATH, 1, 0)? as i32;
        if fd >= 0 {
            crate::fs::call_sce_read(c, fd as u32, ROMVER_CACHED, ROMVER_LEN)?;
            crate::fs::call_sce_close(c, fd as u32)?;
        }
    }
    Ok(ROMVER_CACHED)
}

/// `int libscf_IsT10K(void)` (0x40b9a8): 1 when the cached ROMVER kind byte is `'T'`. Warms the
/// cache with `libscf_ReadRomVer` first when it is empty.
pub fn is_t10k(c: &mut Cpu) -> R<bool> {
    if c.lbu(ROMVER_CACHED) == 0 {
        gcall(c, READ_ROM_VER, NO_ARGS)?;
    }
    Ok(c.lbu(ROMVER_KIND) == 0x54)
}

// --- OSD getters. ------------------------------------------------------------------------------

/// `int sceScfGetLanguage(void)` (0x40b9e8): the UI language: the T10K byte, else the OSD
/// language field (bits 16-20) when the config has a region, else the legacy bit 4.
pub fn get_language(c: &mut Cpu) -> R<u32> {
    lend(c, OSD_BUFFER, |c, buf| -> R<u32> {
        // The first query's result is unused (the old body made the call too).
        gcall(c, GET_OSD_PARAM, [buf])?;
        if t10k(c)? {
            return Ok(c.lbu(T10K_LANGUAGE) as u32);
        }
        let w = osd_word(c, buf)?;
        Ok(if has_region(w) {
            (w >> 16) & 0x1f
        } else {
            (w >> 4) & 0x1
        })
    })
}

/// `int sceScfGetAspect(void)` (0x40ba68): the T10K byte, else bits 1-2 of the OSD config word.
pub fn get_aspect(c: &mut Cpu) -> R<u32> {
    lend(c, OSD_BUFFER, |c, buf| -> R<u32> {
        if t10k(c)? {
            return Ok(c.lbu(T10K_ASPECT) as u32);
        }
        Ok((osd_word(c, buf)? >> 1) & 0x3)
    })
}

/// `int sceScfGetSpdif(void)` (0x40baa8): whether S/PDIF is enabled: the T10K byte, else bit 0
/// of the OSD config word.
pub fn get_spdif(c: &mut Cpu) -> R<u32> {
    lend(c, OSD_BUFFER, |c, buf| -> R<u32> {
        if t10k(c)? {
            return Ok(c.lbu(T10K_SPDIF) as u32);
        }
        Ok(osd_word(c, buf)? & 0x1)
    })
}

/// `int sceScfGetTimeZone(void)` (0x40bae8): the timezone offset in minutes: the T10K halfword,
/// else the OSD word's high 11 bits (sign-extended), or 540 when the config has no region.
pub fn get_time_zone(c: &mut Cpu) -> R<i32> {
    lend(c, OSD_BUFFER, |c, buf| -> R<i32> {
        if t10k(c)? {
            return Ok(c.lh(T10K_TIME_ZONE) as i32);
        }
        let w = osd_word(c, buf)?;
        Ok(if has_region(w) {
            (w as i32) >> 21
        } else {
            DEFAULT_TIME_ZONE
        })
    })
}

/// The shared shape of the date-format, summer-time and notation getters: the T10K byte, else 0
/// when the config has no region, else the OSD extra byte through `decode`.
fn extra_getter(c: &mut Cpu, t10k_byte: u32, decode: fn(u32) -> u32) -> R<u32> {
    lend(c, OSD_BUFFER, |c, buf| -> R<u32> {
        if t10k(c)? {
            return Ok(c.lbu(t10k_byte) as u32);
        }
        let w = osd_word(c, buf)?;
        if has_region(w) {
            Ok(decode(osd_extra(c, buf)?))
        } else {
            Ok(0)
        }
    })
}

/// `int sceScfGetDateFormat(void)` (0x40bb38): bits 6-7 of the OSD extra byte.
pub fn get_date_format(c: &mut Cpu) -> R<u32> {
    extra_getter(c, T10K_DATE_FORMAT, |b| b >> 6)
}

/// `int sceScfGetSummerTime(void)` (0x40bba0): bit 4 of the OSD extra byte.
pub fn get_summer_time(c: &mut Cpu) -> R<u32> {
    extra_getter(c, T10K_SUMMER_TIME, |b| (b >> 4) & 1)
}

/// `int sceScfGetTimeNotation(void)` (0x40bc08): bit 5 of the OSD extra byte.
pub fn get_time_notation(c: &mut Cpu) -> R<u32> {
    extra_getter(c, T10K_TIME_NOTATION, |b| (b >> 5) & 1)
}

// --- BCD and clock. ----------------------------------------------------------------------------

/// `u8 libscf_BinToBcd(u8 bin)` (0x40bc70).
pub fn bin_to_bcd(bin: u32) -> u32 {
    bin_to_bcd_value(bin as u8) as u32
}

/// `u8 libscf_BcdToBin(u8 bcd)` (0x40bca0).
pub fn bcd_to_bin(bcd: u32) -> u32 {
    bcd_to_bin_value(bcd as u8) as u32
}

/// The clock bytes the two converters walk, in the order the guest does (year first).
const CLOCK_FIELDS: [u32; 6] = [
    CLOCK_YEAR,
    CLOCK_MONTH,
    CLOCK_DAY,
    CLOCK_HOUR,
    CLOCK_MIN,
    CLOCK_SEC,
];

/// `void libscf_ClockBcdToBin(clock)` (0x40bcc0): decode the clock's BCD bytes in place.
pub fn clock_bcd_to_bin(c: &mut Cpu, clock: u32) -> R<()> {
    for off in CLOCK_FIELDS {
        let v = c.lbu(clock + off) as u32;
        let r = call_bcd_to_bin(c, v)?;
        c.sb(clock + off, r as u64);
    }
    Ok(())
}

/// `void libscf_ClockBinToBcd(clock)` (0x40bd28): encode the clock's binary bytes in place.
pub fn clock_bin_to_bcd(c: &mut Cpu, clock: u32) -> R<()> {
    for off in CLOCK_FIELDS {
        let v = c.lbu(clock + off) as u32;
        let r = call_bin_to_bcd(c, v)?;
        c.sb(clock + off, r as u64);
    }
    Ok(())
}

/// The 12 month lengths from ROM, February patched to 29 in leap years (`year & 3 == 0`).
fn month_lengths(c: &mut Cpu, year: u8) -> [u8; 12] {
    let mut t = [0u8; 12];
    for (i, b) in t.iter_mut().enumerate() {
        *b = c.lbu(MONTH_TABLE + i as u32) as u8;
    }
    if year & 3 == 0 {
        t[1] = 29;
    }
    t
}

/// Length of `month` (1..=12); 0 for anything else.
fn month_len(t: &[u8; 12], month: u8) -> u8 {
    t.get((month as usize).wrapping_sub(1))
        .copied()
        .unwrap_or(0)
}

/// `void libscf_ClockIncDay(clock)` (0x40bd90): the day-of-month plus one; past the month's
/// length it becomes 1 and the month carries (December to January rolls the year, 99 to 0).
pub fn clock_inc_day(c: &mut Cpu, clock: u32) {
    let day = (c.lbu(clock + CLOCK_DAY) as u8).wrapping_add(1);
    let year = c.lbu(clock + CLOCK_YEAR) as u8;
    let t = month_lengths(c, year);
    c.sb(clock + CLOCK_DAY, day as u64);
    let month = c.lbu(clock + CLOCK_MONTH) as u8;
    // The length is compared as a signed byte, the day as an unsigned one.
    if (month_len(&t, month) as i8 as i32) < day as i32 {
        c.sb(clock + CLOCK_DAY, 1);
        let next = month.wrapping_add(1);
        c.sb(clock + CLOCK_MONTH, next as u64);
        if next == 13 {
            let y = c.lbu(clock + CLOCK_YEAR) as u8;
            let new_year = if y != 99 { y.wrapping_add(1) } else { 0 };
            c.sb(clock + CLOCK_YEAR, new_year as u64);
            c.sb(clock + CLOCK_MONTH, 1);
        }
    }
}

/// `void libscf_ClockDecDay(clock)` (0x40be48): the day-of-month minus one; at 0 it becomes the
/// previous month's length and the month borrows (January to December rolls the year, 0 to 99).
pub fn clock_dec_day(c: &mut Cpu, clock: u32) {
    let day = (c.lbu(clock + CLOCK_DAY) as u8).wrapping_sub(1);
    let year = c.lbu(clock + CLOCK_YEAR) as u8;
    let t = month_lengths(c, year);
    c.sb(clock + CLOCK_DAY, day as u64);
    if day == 0 {
        let prev = (c.lbu(clock + CLOCK_MONTH) as u8).wrapping_sub(1);
        c.sb(clock + CLOCK_MONTH, prev as u64);
        if prev == 0 {
            let y = c.lbu(clock + CLOCK_YEAR) as u8;
            let new_year = if y != 0 { y - 1 } else { 99 };
            c.sb(clock + CLOCK_YEAR, new_year as u64);
            c.sb(clock + CLOCK_MONTH, 12);
        }
        let month = c.lbu(clock + CLOCK_MONTH) as u8;
        c.sb(clock + CLOCK_DAY, month_len(&t, month) as u64);
    }
}

/// `void libscf_ClockIncHour(clock)` (0x40bef0): the hour plus one; at 24 it becomes 0 and the
/// day carries (`libscf_ClockIncDay`, called by address).
pub fn clock_inc_hour(c: &mut Cpu, clock: u32) -> R<()> {
    let hour = (c.lbu(clock + CLOCK_HOUR) as u8).wrapping_add(1);
    if hour == 24 {
        c.sb(clock + CLOCK_HOUR, 0);
        call_clock_inc_day(c, clock)?;
    } else {
        c.sb(clock + CLOCK_HOUR, hour as u64);
    }
    Ok(())
}

/// `void libscf_ClockDecHour(clock)` (0x40bf20): the hour minus one; below 0 it becomes 23 and
/// the day borrows (`libscf_ClockDecDay`, called by address).
pub fn clock_dec_hour(c: &mut Cpu, clock: u32) -> R<()> {
    let hour = c.lbu(clock + CLOCK_HOUR) as u8;
    if hour == 0 {
        c.sb(clock + CLOCK_HOUR, 23);
        call_clock_dec_day(c, clock)?;
    } else {
        c.sb(clock + CLOCK_HOUR, (hour - 1) as u64);
    }
    Ok(())
}

/// `void libscf_ClockAddMinutes(clock, minutes)` (0x40bf48): add a signed minute delta to an RTC
/// clock: decode to binary, fold the delta into the minute byte, carry whole hours through
/// `libscf_ClockIncHour` / `libscf_ClockDecHour` (which carry days), re-encode to BCD. A minute
/// value up to 60 inclusive is stored as it is (the guest's `< 61` test).
pub fn clock_add_minutes(c: &mut Cpu, clock: u32, minutes: i32) -> R<()> {
    call_clock_bcd_to_bin(c, clock)?;
    let mut m = (c.lbu(clock + CLOCK_MIN) as i32).wrapping_add(minutes);
    if m < 0 {
        m = m.wrapping_add(60);
        loop {
            call_clock_dec_hour(c, clock)?;
            if m < 0 {
                m = m.wrapping_add(60);
            } else {
                c.sb(clock + CLOCK_MIN, m as u64);
                break;
            }
        }
    } else if m < 61 {
        c.sb(clock + CLOCK_MIN, m as u64);
    } else {
        loop {
            m = m.wrapping_sub(60);
            call_clock_inc_hour(c, clock)?;
            if m < 61 {
                c.sb(clock + CLOCK_MIN, m as u64);
                break;
            }
        }
    }
    call_clock_bin_to_bcd(c, clock)?;
    Ok(())
}

/// `void sceScfGetGMTfromRTC(clock)` (0x40bfd8): the clock minus 540 minutes.
pub fn get_gmt_from_rtc(c: &mut Cpu, clock: u32) -> R<()> {
    call_clock_add_minutes(c, clock, (-540i32) as u32)?;
    Ok(())
}

/// `void sceScfGetLocalTimefromRTC(clock)` (0x40bfe0): the clock plus the timezone and daylight
/// saving offsets (`tz + 60 * dst - 540` minutes).
pub fn get_local_time_from_rtc(c: &mut Cpu, clock: u32) -> R<()> {
    let tz = gcall(c, GET_TIME_ZONE, NO_ARGS)? as i32;
    let dst = gcall(c, GET_SUMMER_TIME, NO_ARGS)? as i32;
    let minutes = tz.wrapping_add(dst.wrapping_mul(60).wrapping_sub(540));
    call_clock_add_minutes(c, clock, minutes as u32)?;
    Ok(())
}

// --- Register adapters. --------------------------------------------------------------------------

fn a_read_rom_ver(c: &mut Cpu) {
    adapt(c, e_read_rom_ver)
}

fn e_read_rom_ver(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(read_rom_ver(c)?))
}

fn a_is_t10k(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = is_t10k(c).map(|b| b as u32);
    done(c, ra, r);
}

fn a_get_language(c: &mut Cpu) {
    adapt(c, e_get_language)
}

fn e_get_language(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_language(c)?))
}

fn a_get_aspect(c: &mut Cpu) {
    adapt(c, e_get_aspect)
}

fn e_get_aspect(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_aspect(c)?))
}

fn a_get_spdif(c: &mut Cpu) {
    adapt(c, e_get_spdif)
}

fn e_get_spdif(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_spdif(c)?))
}

fn a_get_date_format(c: &mut Cpu) {
    adapt(c, e_get_date_format)
}

fn e_get_date_format(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_date_format(c)?))
}

fn a_get_summer_time(c: &mut Cpu) {
    adapt(c, e_get_summer_time)
}

fn e_get_summer_time(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_summer_time(c)?))
}

fn a_get_time_notation(c: &mut Cpu) {
    adapt(c, e_get_time_notation)
}

fn e_get_time_notation(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_time_notation(c)?))
}

fn a_get_time_zone(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = get_time_zone(c).map(|v| v as u32);
    done(c, ra, r);
}

fn a_bin_to_bcd(c: &mut Cpu) {
    adapt(c, e_bin_to_bcd)
}

fn e_bin_to_bcd(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, bin_to_bcd(a.w(0)));
    Ok(Out::VOID)
}

fn a_bcd_to_bin(c: &mut Cpu) {
    adapt(c, e_bcd_to_bin)
}

fn e_bcd_to_bin(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, bcd_to_bin(a.w(0)));
    Ok(Out::VOID)
}

fn a_clock_bcd_to_bin(c: &mut Cpu) {
    adapt(c, e_clock_bcd_to_bin)
}

fn e_clock_bcd_to_bin(c: &mut Cpu, a: &Args) -> Done {
    clock_bcd_to_bin(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_clock_bin_to_bcd(c: &mut Cpu) {
    adapt(c, e_clock_bin_to_bcd)
}

fn e_clock_bin_to_bcd(c: &mut Cpu, a: &Args) -> Done {
    clock_bin_to_bcd(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_clock_inc_day(c: &mut Cpu) {
    adapt(c, e_clock_inc_day)
}

fn e_clock_inc_day(c: &mut Cpu, a: &Args) -> Done {
    clock_inc_day(c, a.w(0));
    Ok(Out::VOID)
}

fn a_clock_dec_day(c: &mut Cpu) {
    adapt(c, e_clock_dec_day)
}

fn e_clock_dec_day(c: &mut Cpu, a: &Args) -> Done {
    clock_dec_day(c, a.w(0));
    Ok(Out::VOID)
}

fn a_clock_inc_hour(c: &mut Cpu) {
    adapt(c, e_clock_inc_hour)
}

fn e_clock_inc_hour(c: &mut Cpu, a: &Args) -> Done {
    clock_inc_hour(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_clock_dec_hour(c: &mut Cpu) {
    adapt(c, e_clock_dec_hour)
}

fn e_clock_dec_hour(c: &mut Cpu, a: &Args) -> Done {
    clock_dec_hour(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_clock_add_minutes(c: &mut Cpu) {
    adapt(c, e_clock_add_minutes)
}

fn e_clock_add_minutes(c: &mut Cpu, a: &Args) -> Done {
    clock_add_minutes(c, a.w(0), a.w(1) as i32)?;
    Ok(Out::VOID)
}

fn a_get_gmt_from_rtc(c: &mut Cpu) {
    adapt(c, e_get_gmt_from_rtc)
}

fn e_get_gmt_from_rtc(c: &mut Cpu, a: &Args) -> Done {
    get_gmt_from_rtc(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_local_time_from_rtc(c: &mut Cpu) {
    adapt(c, e_get_local_time_from_rtc)
}

fn e_get_local_time_from_rtc(c: &mut Cpu, a: &Args) -> Done {
    get_local_time_from_rtc(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// libscf_BinToBcd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bin_to_bcd(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040bc70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bin_to_bcd)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, bin_to_bcd(x0));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libscf_BcdToBin called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bcd_to_bin(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040bca0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bcd_to_bin)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, bcd_to_bin(x0));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libscf_ClockBcdToBin called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clock_bcd_to_bin(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040bcc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clock_bcd_to_bin)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = clock_bcd_to_bin(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libscf_ClockBinToBcd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clock_bin_to_bcd(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040bd28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clock_bin_to_bcd)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = clock_bin_to_bcd(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libscf_ClockIncDay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clock_inc_day(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040bd90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clock_inc_day)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        clock_inc_day(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libscf_ClockDecDay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clock_dec_day(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040be48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clock_dec_day)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        clock_dec_day(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libscf_ClockIncHour called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clock_inc_hour(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040bef0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clock_inc_hour)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = clock_inc_hour(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libscf_ClockDecHour called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clock_dec_hour(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040bf20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clock_dec_hour)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = clock_dec_hour(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libscf_ClockAddMinutes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clock_add_minutes(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040bf48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clock_add_minutes)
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
        let r = clock_add_minutes(c, x0, x1 as i32);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (READ_ROM_VER, a_read_rom_ver, "libscf_ReadRomVer"),
    (IS_T10K, a_is_t10k, "libscf_IsT10K"),
    (0x0040_b9e8, a_get_language, "sceScfGetLanguage"),
    (0x0040_ba68, a_get_aspect, "sceScfGetAspect"),
    (0x0040_baa8, a_get_spdif, "sceScfGetSpdif"),
    (GET_TIME_ZONE, a_get_time_zone, "sceScfGetTimeZone"),
    (0x0040_bb38, a_get_date_format, "sceScfGetDateFormat"),
    (GET_SUMMER_TIME, a_get_summer_time, "sceScfGetSummerTime"),
    (0x0040_bc08, a_get_time_notation, "sceScfGetTimeNotation"),
    (BIN_TO_BCD, a_bin_to_bcd, "libscf_BinToBcd"),
    (BCD_TO_BIN, a_bcd_to_bin, "libscf_BcdToBin"),
    (CLOCK_BCD_TO_BIN, a_clock_bcd_to_bin, "libscf_ClockBcdToBin"),
    (CLOCK_BIN_TO_BCD, a_clock_bin_to_bcd, "libscf_ClockBinToBcd"),
    (CLOCK_INC_DAY, a_clock_inc_day, "libscf_ClockIncDay"),
    (CLOCK_DEC_DAY, a_clock_dec_day, "libscf_ClockDecDay"),
    (CLOCK_INC_HOUR, a_clock_inc_hour, "libscf_ClockIncHour"),
    (CLOCK_DEC_HOUR, a_clock_dec_hour, "libscf_ClockDecHour"),
    (
        CLOCK_ADD_MINUTES,
        a_clock_add_minutes,
        "libscf_ClockAddMinutes",
    ),
    (0x0040_bfd8, a_get_gmt_from_rtc, "sceScfGetGMTfromRTC"),
    (
        0x0040_bfe0,
        a_get_local_time_from_rtc,
        "sceScfGetLocalTimefromRTC",
    ),
];

// --- Tests. --------------------------------------------------------------------------------------

/// Boundary tests against the generated twins. Callees (the other libscf functions, the OSD
/// syscall wrappers, the file layer) run as real code on both sides; the cold ROMVER read gates
/// fakes into `sceOpen` / `sceRead` / `sceClose`. The result register is compared through a
/// RAM word (`RES`), written by wrapper pairs for the functions that return something.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, SP, put_words};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// Where the wrappers store the low word of `v0`.
    const RES: u32 = DATA + 0x3000;
    /// Scratch clock.
    const CLOCK: u32 = DATA + 0x100;
    /// Gate word and answer of the file-layer fakes.
    const GATE: u32 = DATA + 0x5000;
    const FD: u32 = DATA + 0x5004;
    const MAGIC: u32 = 0x5cf0_0001;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! fake_file {
        ($name:ident, $gen:ident, $v0:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let v0: u32 = $v0(c);
                c.g[V0][0] = sx(v0);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_file!(fake_open, f_00427d60__generated, |c: &mut Cpu| c
        .bus
        .read32(FD));
    fake_file!(fake_read, f_004283a0__generated, |_c: &mut Cpu| ROMVER_LEN);
    fake_file!(fake_close, f_00427fe8__generated, |_c: &mut Cpu| 0);

    fn install_file_fakes() {
        let slots: [(u32, fn(&mut Cpu)); 3] = [
            (0x0042_7d60, fake_open),
            (0x0042_83a0, fake_read),
            (0x0042_7fe8, fake_close),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    store_v0!(t_read_rom_ver, a_read_rom_ver);
    store_v0!(t_is_t10k, a_is_t10k);
    store_v0!(t_get_language, a_get_language);
    store_v0!(t_get_aspect, a_get_aspect);
    store_v0!(t_get_spdif, a_get_spdif);
    store_v0!(t_get_time_zone, a_get_time_zone);
    store_v0!(t_get_date_format, a_get_date_format);
    store_v0!(t_get_summer_time, a_get_summer_time);
    store_v0!(t_get_time_notation, a_get_time_notation);
    store_v0!(t_bin_to_bcd, a_bin_to_bcd);
    store_v0!(t_bcd_to_bin, a_bcd_to_bin);

    /// Boundary run: a scrambled machine at `entry` (the generated twin needs `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5cf0_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The standard month lengths at the ROM table.
    fn month_table(c: &mut Cpu) {
        put_words(c, MONTH_TABLE, &[0x1e1f_1c1f, 0x1f1f_1e1f, 0x1f1e_1f1e]);
    }

    /// Fill a clock (`a0` points at it); fields as given (BCD or binary, as the test needs).
    fn clock(c: &mut Cpu, min: u32, hour: u32, day: u32, month: u32, year: u32) {
        c.g[A0][0] = CLOCK as u64;
        c.bus.write8(CLOCK, 0);
        c.bus.write8(CLOCK + CLOCK_SEC, 0);
        c.bus.write8(CLOCK + CLOCK_MIN, min as u8);
        c.bus.write8(CLOCK + CLOCK_HOUR, hour as u8);
        c.bus.write8(CLOCK + 4, 0);
        c.bus.write8(CLOCK + CLOCK_DAY, day as u8);
        c.bus.write8(CLOCK + CLOCK_MONTH, month as u8);
        c.bus.write8(CLOCK + CLOCK_YEAR, year as u8);
    }

    fn bcd(v: u32) -> u32 {
        ((v / 10) % 10) << 4 | v % 10
    }

    /// A random valid BCD clock (day up to 28).
    fn random_bcd_clock(c: &mut Cpu, r: &mut Rng) {
        clock(
            c,
            bcd(r.next_u32() % 60),
            bcd(r.next_u32() % 24),
            bcd(1 + r.next_u32() % 28),
            bcd(1 + r.next_u32() % 12),
            bcd(r.next_u32() % 100),
        );
    }

    /// Cache warm (so `IsT10K` never reads the disc); even seeds the T10K path with random
    /// fallback bytes, odd seeds the OSD path with the config word `w0` at the callee's output
    /// buffer (the old frame's `sp`) and a random extra word behind it.
    fn getter_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, w0: u32) {
        c.bus.write8(ROMVER_CACHED, 1);
        let buf = SP - OSD_BUFFER;
        if seed % 2 == 0 {
            c.bus.write8(ROMVER_KIND, 0x54);
            for i in 0..8 {
                c.bus.write8(T10K_TIME_ZONE + i, r.next_u32() as u8);
            }
        } else {
            // 0x54 and (x & 0xab) are disjoint: never 'T'.
            c.bus.write8(ROMVER_KIND, (seed % 256) as u8 & 0xab);
            let extra = r.next_u32();
            // The direct getters' buffer, and the one below `GetLocalTimefromRTC`'s frame.
            for b in [buf, buf - 0x30] {
                c.bus.write32(b, w0);
                c.bus.write32(b + OSD_EXTRA, extra);
            }
        }
    }

    /// A config word with or without a region (bits 13-15) by `seed / 2 % 2`.
    fn config_word(r: &mut Rng, seed: u32) -> u32 {
        let w = r.next_u32();
        if seed / 2 % 2 == 0 {
            w & !0xe000
        } else {
            w | 0x2000
        }
    }

    macro_rules! getter_test {
        ($test:ident, $old:ident, $typed:ident, $entry:literal) => {
            #[test]
            fn $test() {
                run($typed, $entry, SEEDS, &|c, r, seed| {
                    let w = config_word(r, seed);
                    getter_fixture(c, r, seed, w);
                });
            }
        };
    }

    // Branches (all getters): the T10K fallback byte (even seeds), the OSD word with a region
    // (seed / 2 odd) and without one. The extra-byte getters also reach `GetOsdConfigParam2`
    // with the extra word random (all bit values). The language getter's legacy bit 4 is the
    // no-region arm, its bits 16-20 the region arm; the time zone's 540 default the no-region
    // arm, its signed high bits the region arm.
    getter_test!(
        get_language_boundary,
        o_get_language,
        t_get_language,
        0x0040_b9e8
    );
    getter_test!(get_aspect_boundary, o_get_aspect, t_get_aspect, 0x0040_ba68);
    getter_test!(get_spdif_boundary, o_get_spdif, t_get_spdif, 0x0040_baa8);
    getter_test!(
        get_time_zone_boundary,
        o_get_time_zone,
        t_get_time_zone,
        0x0040_bae8
    );
    getter_test!(
        get_date_format_boundary,
        o_get_date_format,
        t_get_date_format,
        0x0040_bb38
    );
    getter_test!(
        get_summer_time_boundary,
        o_get_summer_time,
        t_get_summer_time,
        0x0040_bba0
    );
    getter_test!(
        get_time_notation_boundary,
        o_get_time_notation,
        t_get_time_notation,
        0x0040_bc08
    );

    /// Make `sceOpen` fail before its RPC: the file library set up and all 32 descriptors used.
    fn open_fails(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(0x0045_520c, 1);
        for fd in 0..32 {
            c.bus.write32(0x0052_ec04 + fd * 0x10, 1 + r.next_u32() % 7);
        }
    }

    /// Cached flag set or empty (the call to `ReadRomVer`, whose real `sceOpen` fails); the kind
    /// byte 'T', one past it or any other. Reached: warm, cold, 'T', not 'T'.
    #[test]
    fn is_t10k_boundary() {
        run(t_is_t10k, 0x0040_b9a8, SEEDS, &|c, r, seed| {
            c.bus
                .write8(ROMVER_CACHED, [1, 2, 0x20, 0xff, 0][seed as usize % 5]);
            open_fails(c, r);
            c.bus.write8(
                ROMVER_KIND,
                match seed / 4 % 3 {
                    0 => 0x54,
                    1 => 0x55,
                    _ => (seed % 256) as u8 & 0xab,
                },
            );
        });
    }

    /// Warm cache (no calls) and a cold cache with the real `sceOpen` failing before its RPC.
    #[test]
    fn read_rom_ver_boundary() {
        run(t_read_rom_ver, 0x0040_b938, SEEDS, &|c, r, seed| {
            c.bus
                .write8(ROMVER_CACHED, [1, 2, 0x20, 0xff, 0][seed as usize % 5]);
            open_fails(c, r);
        });
    }

    /// Cold cache with the file layer faked: `sceOpen` answers a descriptor (0, 3) or an error
    /// (-1, -19): the read and close follow only for descriptors >= 0.
    #[test]
    fn read_rom_ver_opened_boundary() {
        install_file_fakes();
        run(t_read_rom_ver, 0x0040_b938, 16, &|c, _r, seed| {
            c.bus.write8(ROMVER_CACHED, 0);
            c.bus.write32(GATE, MAGIC);
            c.bus
                .write32(FD, [0, 3, 0xffff_ffff, 0xffff_ffed][seed as usize % 4]);
        });
    }

    /// Valid BCD, out-of-range nibbles, 0xff and random words (the high bits are ignored).
    #[test]
    fn bcd_to_bin_boundary() {
        run(t_bcd_to_bin, 0x0040_bca0, 256, &|c, r, seed| {
            c.g[A0][0] = match seed % 8 {
                0 => 0,
                1 => 0x59,
                2 => 0x99,
                3 => 0x23,
                4 => 0xff,
                5 => 0xa0,
                6 => seed as u64,
                _ => r.next_u32() as u64,
            };
        });
    }

    /// 0, 9, 10, 59, 99, 100, 255, every byte (seed % 8 == 6) and random words.
    #[test]
    fn bin_to_bcd_boundary() {
        run(t_bin_to_bcd, 0x0040_bc70, 256, &|c, r, seed| {
            c.g[A0][0] = match seed % 8 {
                0 => 0,
                1 => 9,
                2 => 10,
                3 => 59,
                4 => 99,
                5 => 100,
                6 => seed as u64,
                _ => r.next_u32() as u64,
            };
        });
    }

    /// Six valid BCD bytes decoded in place.
    #[test]
    fn clock_bcd_to_bin_boundary() {
        run(a_clock_bcd_to_bin, 0x0040_bcc0, SEEDS, &|c, r, _seed| {
            random_bcd_clock(c, r)
        });
    }

    /// Six binary bytes encoded in place.
    #[test]
    fn clock_bin_to_bcd_boundary() {
        run(a_clock_bin_to_bcd, 0x0040_bd28, SEEDS, &|c, r, _seed| {
            clock(
                c,
                r.next_u32() % 60,
                r.next_u32() % 24,
                1 + r.next_u32() % 31,
                1 + r.next_u32() % 12,
                r.next_u32() % 100,
            );
        });
    }

    /// The day plus one: inside the month, past its end (every month), December into the next
    /// year (including 99 to 0), February in leap and common years (29 and 28 days).
    #[test]
    fn clock_inc_day_boundary() {
        run(a_clock_inc_day, 0x0040_bd90, SEEDS, &|c, _r, seed| {
            month_table(c);
            let year = [0, 1, 2, 4, 5, 96, 99, 7][seed as usize % 8];
            let month = if seed % 4 == 0 {
                12
            } else if seed % 7 == 6 {
                2
            } else {
                1 + seed % 12
            };
            let day = [28, 29, 30, 31, 15, 1][seed as usize / 8 % 6];
            clock(c, 0, 12, day, month, year);
        });
    }

    /// The day minus one: inside the month, borrow from every month, January into December of
    /// the year before (including 0 to 99), March into a leap or common February.
    #[test]
    fn clock_dec_day_boundary() {
        run(a_clock_dec_day, 0x0040_be48, SEEDS, &|c, _r, seed| {
            month_table(c);
            let year = [0, 1, 2, 4, 5, 96, 99, 7][seed as usize % 8];
            let month = if seed % 4 == 0 {
                1
            } else if seed % 7 == 6 {
                3
            } else {
                1 + seed % 12
            };
            let day = [1, 1, 2, 15, 28, 30][seed as usize / 8 % 6];
            clock(c, 0, 12, day, month, year);
        });
    }

    /// The hour plus one: plain and 23 -> 0 (day carry through the real `ClockIncDay`, at month
    /// and year edges).
    #[test]
    fn clock_inc_hour_boundary() {
        run(a_clock_inc_hour, 0x0040_bef0, SEEDS, &|c, _r, seed| {
            month_table(c);
            let hour = if seed % 2 == 0 { 23 } else { seed % 23 };
            let month = if seed % 5 == 0 { 12 } else { 1 + seed % 12 };
            let day = if seed % 3 == 0 { 31 } else { 28 + seed % 3 };
            clock(c, 0, hour, day, month, [99, 4, 7, 0][seed as usize % 4]);
        });
    }

    /// The hour minus one: plain and 0 -> 23 with the day borrow (real `ClockDecDay`).
    #[test]
    fn clock_dec_hour_boundary() {
        run(a_clock_dec_hour, 0x0040_bf20, SEEDS, &|c, _r, seed| {
            month_table(c);
            let hour = if seed % 2 == 0 { 0 } else { 1 + seed % 23 };
            let month = if seed % 5 == 0 { 1 } else { 1 + seed % 12 };
            let day = if seed % 3 == 0 { 1 } else { 1 + seed % 3 };
            clock(c, 0, hour, day, month, [0, 4, 7, 99][seed as usize % 4]);
        });
    }

    /// Small and large positive deltas (direct store, hour carry loop), negatives (day borrow
    /// loop) and zero; seeds from `SEEDS` on start at minute 0 with the edge deltas 61 (stored
    /// as it is), 121 (61 after one carry) and -60 (0 after one borrow).
    #[test]
    fn clock_add_minutes_boundary() {
        const DELTAS: [i32; 8] = [0, 1, 5, 61, 150, 1439, -1, -540];
        run(
            a_clock_add_minutes,
            0x0040_bf48,
            SEEDS + 24,
            &|c, _r, seed| {
                month_table(c);
                let (delta, minute) = match seed.checked_sub(SEEDS) {
                    None => (DELTAS[seed as usize % DELTAS.len()], seed % 60),
                    Some(k) => ([61, 121, -60][(k % 3) as usize], 0),
                };
                // The clock holds BCD: the function decodes it first.
                clock(
                    c,
                    bcd(minute),
                    bcd((seed / 7) % 24),
                    bcd(15),
                    bcd(6),
                    bcd(7),
                );
                c.g[A1][0] = (delta as u32) as u64;
            },
        );
    }

    /// The clock minus 540 minutes (one call of `ClockAddMinutes`).
    #[test]
    fn get_gmt_from_rtc_boundary() {
        run(a_get_gmt_from_rtc, 0x0040_bfd8, SEEDS, &|c, r, _seed| {
            month_table(c);
            random_bcd_clock(c, r);
        });
    }

    /// Time zone and daylight saving from the T10K bytes (even seeds) or the OSD words (odd
    /// seeds, with and without a region), then `ClockAddMinutes` with `tz + 60 * dst - 540`.
    #[test]
    fn get_local_time_from_rtc_boundary() {
        run(
            a_get_local_time_from_rtc,
            0x0040_bfe0,
            SEEDS,
            &|c, r, seed| {
                month_table(c);
                let w = config_word(r, seed);
                getter_fixture(c, r, seed, w);
                random_bcd_clock(c, r);
            },
        );
    }
}
