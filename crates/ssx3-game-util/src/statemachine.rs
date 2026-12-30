//! `src/util/statemachine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-statemachine-1`): the console clock (`ConsoleClock`: time of day, date, the
//! formatters) and the PS2 console configuration (`cPS2ConsoleConfig`).
//!
//! Both objects stay in guest RAM where the register-level code reads them, through named
//! offsets. The clock: the time of day (`+0x8` hour, `+0xc` minute, `+0x10` second), the date
//! (`+0x14` year, `+0x18` month, `+0x1c` day) and the tick of the last update (`+0x20`); the
//! timer block it counts against sits behind `gp - 0x848` (period `+0x10`, now `+0x18`). The
//! configuration: language (`+0x0`), aspect (`+0x4`), the clock fields (`+0x8..+0x20`), the
//! system queries (`+0x24`, `+0x28`, `+0x2c`, `+0x30`) and its vtable (`+0x34`).
//!
//! Calls into code that is still register-level stay `gcall`s by address (the allocator, the
//! string formatter and copier, the libscf/libcdvd queries, `Time_AddSeconds`,
//! `Date_IsLeapYear`, and the functions of this unit that have an override of their own), so the
//! call logs match the old bodies'. The formatter's buffer and the clock record are lent guest memory
//! ([`ssx3_game_base::scratch::lend`]) for the duration of the calls.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! the scratch values the old bodies left in registers. The formatters copy a buffer they never
//! filled for a mode other than the known ones (the old bodies copied stale stack); the typed
//! ones copy a zeroed buffer.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `UStr_SprintfAsciiFmt_2(buf, fmt, a2, a3, t0)`.
const SPRINTF: u32 = 0x002c_27c0;
/// `UStr_CopyN(dst, src, count)`.
const COPY_N: u32 = 0x002c_25b8;
/// `Time_AddSeconds(clock, &second, &minute, &hour, seconds)`: the days left over.
const TIME_ADD_SECONDS: u32 = 0x002c_7328;
/// `Date_IsLeapYear(clock, year)`.
const DATE_IS_LEAP_YEAR: u32 = 0x002c_71c0;
const DATE_ADD_DAYS: u32 = 0x002c_7260;
/// The libscf queries: SPDIF, language, date format, time notation, and libcdvd's clock read,
/// libscf's local-time conversion.
const SCF_GET_SPDIF: u32 = 0x0040_baa8;
const SCF_GET_LANGUAGE: u32 = 0x0040_b9e8;
const SCF_GET_DATE_FORMAT: u32 = 0x0040_bb38;
const SCF_GET_TIME_NOTATION: u32 = 0x0040_bc08;
const CD_READ_CLOCK: u32 = 0x0040_2520;
const SCF_LOCAL_TIME_FROM_RTC: u32 = 0x0040_bfe0;

// --- Guest data. -------------------------------------------------------------------------------

/// The clock (`ConsoleClock`).
const CK_HOUR: u32 = 0x8;
const CK_MINUTE: u32 = 0xc;
const CK_SECOND: u32 = 0x10;
const CK_YEAR: u32 = 0x14;
const CK_MONTH: u32 = 0x18;
const CK_DAY: u32 = 0x1c;
const CK_LAST_TICK: u32 = 0x20;

/// The game timer block behind `gp - 0x848`: its period (`+0x10`) and the current tick (`+0x18`).
const TIMER_PTR: u32 = 0x004a_28a8;
const TIMER_PERIOD: u32 = 0x10;
const TIMER_NOW: u32 = 0x18;

/// The configuration (`cPS2ConsoleConfig`, 0x38 bytes).
const CF_LANGUAGE: u32 = 0x0;
const CF_ASPECT: u32 = 0x4;
const CF_CLOCK: u32 = 0x8;
const CF_LAST_TICK: u32 = 0x20;
const CF_RESERVED: u32 = 0x24;
const CF_SPDIF_OFF: u32 = 0x28;
const CF_ONE: u32 = 0x2c;
const CF_REGION: u32 = 0x30;
const CF_VTABLE: u32 = 0x34;
const CONFIG_SIZE: u32 = 0x38;

/// The allocation tag `"cPS2ConsoleConfig"`, and the string the field at `+0x34` starts as (the
/// literal at 0x486798, which the vtable word replaces in the destructors).
const CONFIG_TAG: u32 = 0x0048_6560;
const CONFIG_INIT_PTR: u32 = 0x0048_6798;
/// The class's vtable the destructors republish.
const CONFIG_VTABLE: u32 = 0x0048_7480;

/// Format strings in the game image: `%02d:%02d:%02d` (24 hours), `... AM`, `... PM`, then the
/// date formats `%04d:%02d:%02d` and `%02d:%02d:%04d`.
const FMT_TIME_24: u32 = 0x0048_6500;
const FMT_TIME_AM: u32 = 0x0048_6510;
const FMT_TIME_PM: u32 = 0x0048_6528;
const FMT_YEAR_FIRST: u32 = 0x0048_6540;
const FMT_DAY_OR_MONTH_FIRST: u32 = 0x0048_6550;

/// The formatters' buffer (`0x40` bytes: 32 UTF-16 units).
const FORMAT_BUFFER: u32 = 0x40;
/// The date and time of the configuration when the clock cannot be read (2003-10-14 00:00:00).
const DEFAULT_YEAR: u32 = 0x7d3;
const DEFAULT_MONTH: u32 = 0xa;
const DEFAULT_DAY: u32 = 0xe;
/// The RTC answers the year as two BCD digits.
const RTC_YEAR_BASE: u32 = 0x7d0;
/// The size of the clock buffer (`sceCdCLOCK`).
const RTC_BUFFER: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `gcall` with a fifth register argument (`t0`).
fn gcall5(c: &mut Cpu, f: u32, a: [u32; 5]) -> R<u32> {
    c.g[T0][0] = sx(a[4]);
    gcall(c, f, &a[..4])
}

/// The EE `div` on signed 32-bit words: (LO, HI) with the hardware's results for a zero divisor
/// and for `MIN / -1`.
fn ee_div_s32(n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    }
}

/// Zero the formatter's buffer (the modes that format nothing copy it as it is).
fn zero_buffer(c: &mut Cpu, buf: u32) {
    for k in 0..FORMAT_BUFFER / 4 {
        wr32(c, buf + 4 * k, 0);
    }
}

// --- The clock. --------------------------------------------------------------------------------

/// `void ConsoleClock::FormatTime(char* out, int size, int hour, int minute, int second,
/// int mode)` (0x2c6f78): format the time of day into a scratch buffer (mode 0: 24 hours; mode 1:
/// 12 hours with AM/PM, as the game computes it) and copy at most `size` units to `out`.
pub fn format_time(
    c: &mut Cpu,
    out: u32,
    size: u32,
    hour: u32,
    minute: u32,
    second: u32,
    mode: u32,
) -> R<()> {
    lend(c, FORMAT_BUFFER, |c, buf| {
        if mode == 0 {
            gcall5(c, SPRINTF, [buf, FMT_TIME_24, hour, minute, second])?;
        } else if mode == 1 {
            if (hour as i32) < 12 {
                gcall5(c, SPRINTF, [buf, FMT_TIME_AM, hour, minute, second])?;
            } else {
                // The game's `hour % 13 - 12`.
                let (_, rem) = ee_div_s32(hour as i32, 13);
                let pm = (rem as u32).wrapping_sub(12);
                gcall5(c, SPRINTF, [buf, FMT_TIME_PM, pm, minute, second])?;
            }
        } else {
            zero_buffer(c, buf);
        }
        gcall(c, COPY_N, [out, buf, size])?;
        Ok(())
    })
}

/// `void ConsoleClock::FormatDate(char* out, int size, int day, int month, int year, int mode)`
/// (0x2c7038): format the date into a scratch buffer (mode 0 `yyyy:mm:dd`, mode 1 `mm:dd:yyyy`,
/// mode 2 `dd:mm:yyyy`) and copy at most `size` units to `out`.
pub fn format_date(
    c: &mut Cpu,
    out: u32,
    size: u32,
    day: u32,
    month: u32,
    year: u32,
    mode: u32,
) -> R<()> {
    lend(c, FORMAT_BUFFER, |c, buf| {
        match mode {
            0 => {
                gcall5(c, SPRINTF, [buf, FMT_YEAR_FIRST, year, month, day])?;
            }
            1 => {
                gcall5(c, SPRINTF, [buf, FMT_DAY_OR_MONTH_FIRST, month, day, year])?;
            }
            2 => {
                gcall5(c, SPRINTF, [buf, FMT_DAY_OR_MONTH_FIRST, day, month, year])?;
            }
            _ => zero_buffer(c, buf),
        }
        gcall(c, COPY_N, [out, buf, size])?;
        Ok(())
    })
}

/// `void ConsoleClock_Update(ConsoleClock* this)` (0x2c73c0): advance the clock by the whole
/// ticks elapsed since the last update (`(now - last) / period` on the game timer block); the
/// time of day moves by them (`Time_AddSeconds` answers the days left over) and the date by
/// those days.
pub fn clock_update(c: &mut Cpu, this: u32) -> R<()> {
    let timer = rd32(c, TIMER_PTR);
    let last = rd32(c, this + CK_LAST_TICK);
    let now = rd32(c, timer + TIMER_NOW);
    let period = rd32(c, timer + TIMER_PERIOD);
    let (ticks, _) = ee_div_s32(now.wrapping_sub(last) as i32, period as i32);
    if ticks != 0 {
        wr32(c, this + CK_LAST_TICK, now);
        let days = gcall5(
            c,
            TIME_ADD_SECONDS,
            [
                this,
                this + CK_SECOND,
                this + CK_MINUTE,
                this + CK_HOUR,
                ticks as u32,
            ],
        )?;
        if days != 0 {
            gcall5(
                c,
                DATE_ADD_DAYS,
                [this, this + CK_DAY, this + CK_MONTH, this + CK_YEAR, days],
            )?;
        }
    }
    Ok(())
}

/// Update the clock, then copy three of its words to the caller's pointers (`a1`, `a2`, `a3` stay
/// as they were for the update call).
fn clock_read3(c: &mut Cpu, this: u32, out: [u32; 3], fields: [u32; 3]) -> R<()> {
    call_clock_update(c, this)?;
    for k in 0..3 {
        let v = rd32(c, this + fields[k]);
        wr32(c, out[k], v);
    }
    Ok(())
}

/// `void ConsoleClock_GetTime(int* hour, int* minute, int* second)` (0x2c7100).
pub fn clock_get_time(c: &mut Cpu, this: u32, out: [u32; 3]) -> R<()> {
    clock_read3(c, this, out, [CK_HOUR, CK_MINUTE, CK_SECOND])
}

/// `void ConsoleClock_GetDate(int* day, int* month, int* year)` (0x2c7160).
pub fn clock_get_date(c: &mut Cpu, this: u32, out: [u32; 3]) -> R<()> {
    clock_read3(c, this, out, [CK_DAY, CK_MONTH, CK_YEAR])
}

/// `int Date_DaysInMonth(ConsoleClock* this, int month, int year)` (0x2c7208): 28 or 29 for
/// February (`Date_IsLeapYear`), else 31 or 30: from August on the month counts one more, and
/// an odd count has 31 days.
pub fn days_in_month(c: &mut Cpu, this: u32, month: u32, year: u32) -> R<u32> {
    if month == 2 {
        let leap = gcall(c, DATE_IS_LEAP_YEAR, [this, year, year])?;
        return Ok(if leap != 0 { 29 } else { 28 });
    }
    let mut m = month as i32;
    if m >= 8 {
        m = m.wrapping_add(1);
    }
    Ok(if m & 1 != 0 { 31 } else { 30 })
}

/// `void Date_AddDays(ConsoleClock* this, int* day, int* month, int* year, int count)` (0x2c7260):
/// move the date `count` days forward, month by month.
pub fn date_add_days(
    c: &mut Cpu,
    this: u32,
    day_ptr: u32,
    month_ptr: u32,
    year_ptr: u32,
    count: u32,
) -> R<()> {
    let mut left = count as i32;
    if left <= 0 {
        return Ok(());
    }
    loop {
        let month = rd32(c, month_ptr);
        let year = rd32(c, year_ptr);
        let in_month = call_days_in_month(c, this, month, year)? as i32;
        let day = rd32(c, day_ptr) as i32;
        let target = day.wrapping_add(left);
        if in_month >= target {
            wr32(c, day_ptr, target as u32);
            left = 0;
        } else {
            wr32(c, day_ptr, 1);
            left = left
                .wrapping_sub(1)
                .wrapping_sub(in_month.wrapping_sub(day));
            let next = rd32(c, month_ptr).wrapping_add(1);
            wr32(c, month_ptr, next);
            if next as i32 >= 13 {
                wr32(c, month_ptr, 1);
                let y = rd32(c, year_ptr).wrapping_add(1);
                wr32(c, year_ptr, y);
            }
        }
        if left <= 0 {
            return Ok(());
        }
    }
}

// --- The console configuration. ----------------------------------------------------------------

/// `cPS2ConsoleConfig* cPS2ConsoleConfig_Create()` (0x2c7440): allocate the configuration and
/// construct it; the constructor's answer.
pub fn config_create(c: &mut Cpu) -> R<u32> {
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, CONFIG_SIZE, CONFIG_TAG, 0, 0)?;
    call_config_ctor(c, mem)
}

/// The two BCD digits of an RTC byte.
fn bcd(b: u32) -> u32 {
    (b & 0xf) + (b >> 4) * 10
}

/// `cPS2ConsoleConfig::cPS2ConsoleConfig(this)` (0x2c7478): fill the configuration from the system
/// queries: the SPDIF flag (`+0x28` is 1 when it is off), `+0x2c` = 1, the region/language index
/// (`+0x30`, 0..7 as it is, else 1), the date format (`+0x0`: 1 or 2 as it is, else 0), the time
/// notation (`+0x4`: 1 or 0), then the clock fields from the RTC (BCD, year 2000+; 2003-10-14
/// 00:00:00 when the read fails), and `+0x20` from the game timer block. Returns `this`.
pub fn config_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    wr32(c, this + CF_RESERVED, 0);
    wr32(c, this + CF_VTABLE, CONFIG_INIT_PTR);
    let spdif = gcall(c, SCF_GET_SPDIF, [this])?;
    wr32(c, this + CF_SPDIF_OFF, (spdif == 0) as u32);
    wr32(c, this + CF_ONE, 1);
    let region = gcall(c, SCF_GET_LANGUAGE, NO_ARGS)?;
    wr32(c, this + CF_REGION, if region < 8 { region } else { 1 });
    let date_format = gcall(c, SCF_GET_DATE_FORMAT, NO_ARGS)?;
    let date_format = if date_format == 1 || date_format == 2 {
        date_format
    } else {
        0
    };
    wr32(c, this + CF_LANGUAGE, date_format);
    let notation = gcall(c, SCF_GET_TIME_NOTATION, NO_ARGS)?;
    wr32(c, this + CF_ASPECT, (notation == 1) as u32);
    lend(c, RTC_BUFFER, |c, buf| {
        let ok = gcall(c, CD_READ_CLOCK, [buf])?;
        if ok != 0 {
            gcall(c, SCF_LOCAL_TIME_FROM_RTC, [buf])?;
            let b = |c: &mut Cpu, i: u32| c.lbu(buf + i) as u32;
            let (hour, minute, second) = (b(c, 3), b(c, 2), b(c, 1));
            let (year, month, day) = (b(c, 7), b(c, 6), b(c, 5));
            wr32(c, this + CF_CLOCK, bcd(hour));
            wr32(c, this + CF_CLOCK + 4, bcd(minute));
            wr32(c, this + CF_CLOCK + 8, bcd(second));
            wr32(c, this + CF_CLOCK + 0xc, bcd(year) + RTC_YEAR_BASE);
            wr32(c, this + CF_CLOCK + 0x10, bcd(month));
            wr32(c, this + CF_CLOCK + 0x14, bcd(day));
        } else {
            wr32(c, this + CF_CLOCK + 0xc, DEFAULT_YEAR);
            wr32(c, this + CF_CLOCK + 0x10, DEFAULT_MONTH);
            wr32(c, this + CF_CLOCK + 0x14, DEFAULT_DAY);
            wr32(c, this + CF_CLOCK, 0);
            wr32(c, this + CF_CLOCK + 4, 0);
            wr32(c, this + CF_CLOCK + 8, 0);
        }
        Ok(())
    })?;
    let timer = rd32(c, TIMER_PTR);
    let now = rd32(c, timer + 0x18);
    wr32(c, this + CF_LAST_TICK, now);
    Ok(this)
}

/// The deleting destructors (`cPS2ConsoleConfig_v01`, 0x2d3fd8, and the base destructor,
/// 0x2d4030, the same body): republish the class's vtable at `+0x34`, then `operator delete(this)`
/// when bit 0 of the flags is set. The result is what the old body left in `v0`: the vtable word,
/// or the delete's answer.
pub fn config_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    wr32(c, this + CF_VTABLE, CONFIG_VTABLE);
    if flags & 1 != 0 {
        return ssx3_game_mem::delete::call_builtin_delete_a(c, this);
    }
    Ok(CONFIG_VTABLE)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_format_time(c: &mut Cpu) {
    adapt(c, e_format_time)
}

fn e_format_time(c: &mut Cpu, a: &Args) -> Done {
    format_time(c, a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6))?;
    Ok(Out::VOID)
}

fn a_format_date(c: &mut Cpu) {
    adapt(c, e_format_date)
}

fn e_format_date(c: &mut Cpu, a: &Args) -> Done {
    format_date(c, a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6))?;
    Ok(Out::VOID)
}

fn a_clock_update(c: &mut Cpu) {
    adapt(c, e_clock_update)
}

fn e_clock_update(c: &mut Cpu, a: &Args) -> Done {
    clock_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_clock_get_time(c: &mut Cpu) {
    adapt(c, e_clock_get_time)
}

fn e_clock_get_time(c: &mut Cpu, a: &Args) -> Done {
    let out = [a.w(1), a.w(2), a.w(3)];
    clock_get_time(c, a.w(0), out)?;
    Ok(Out::VOID)
}

fn a_clock_get_date(c: &mut Cpu) {
    adapt(c, e_clock_get_date)
}

fn e_clock_get_date(c: &mut Cpu, a: &Args) -> Done {
    let out = [a.w(1), a.w(2), a.w(3)];
    clock_get_date(c, a.w(0), out)?;
    Ok(Out::VOID)
}

fn a_days_in_month(c: &mut Cpu) {
    adapt(c, e_days_in_month)
}

fn e_days_in_month(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(days_in_month(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_date_add_days(c: &mut Cpu) {
    adapt(c, e_date_add_days)
}

fn e_date_add_days(c: &mut Cpu, a: &Args) -> Done {
    date_add_days(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_config_create(c: &mut Cpu) {
    adapt(c, e_config_create)
}

fn e_config_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(config_create(c)?))
}

fn a_config_ctor(c: &mut Cpu) {
    adapt(c, e_config_ctor)
}

fn e_config_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(config_ctor(c, a.w(0))?))
}

fn a_config_dtor(c: &mut Cpu) {
    adapt(c, e_config_dtor)
}

fn e_config_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(config_dtor(c, a.w(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// Date_DaysInMonth called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_days_in_month(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c7208;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_days_in_month)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = days_in_month(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cPS2ConsoleConfig_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_config_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c7478;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_config_ctor)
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
        let r = config_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ConsoleClock_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clock_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c73c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clock_update)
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
        let r = clock_update(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_6f78, a_format_time, "ConsoleClock_FormatTime"),
    (0x002c_7440, a_config_create, "cPS2ConsoleConfig_Create"),
    (0x002c_7038, a_format_date, "ConsoleClock_FormatDate"),
    (0x002c_7100, a_clock_get_time, "ConsoleClock_GetTime"),
    (0x002c_7160, a_clock_get_date, "ConsoleClock_GetDate"),
    (0x002c_7208, a_days_in_month, "Date_DaysInMonth"),
    (0x002c_7260, a_date_add_days, "Date_AddDays"),
    (0x002c_73c0, a_clock_update, "ConsoleClock_Update"),
    (0x002c_7478, a_config_ctor, "cPS2ConsoleConfig_ctor"),
    (0x002d_3fd8, a_config_dtor, "cPS2ConsoleConfig_v01"),
    (0x002d_4030, a_config_dtor, "cPS2ConsoleConfig_BaseDtor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK_TOP, elf_image};

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// Gate and scripts of the fake callees (this file's own gate word).
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x5e01_0001;
    /// What the faked allocator answers, and what the faked `operator delete` answers.
    const ALLOC_ANSWER: u32 = DATA + 0x5004;
    const DELETE_ANSWER: u32 = DATA + 0x5008;
    /// The answers of the faked libscf/libcdvd queries, by index (SPDIF, language, date format,
    /// time notation, clock read, local time), and the two words the clock read writes.
    const SCRIPT: u32 = DATA + 0x5010;
    const CLOCK_WORDS: u32 = DATA + 0x5040;
    /// The clock, the timer block, the output words, the output string, the configuration.
    const CLOCK: u32 = DATA + 0x100;
    const TIMER: u32 = DATA + 0x200;
    const OUT: u32 = DATA + 0x300;
    const STRING_OUT: u32 = DATA + 0x600;
    const CONFIG: u32 = DATA + 0x1000;
    const MEM: u32 = DATA + 0x4000;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the game's
    /// image, a zeroed stack window (the old bodies read stale stack for the unformatted modes),
    /// then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e00_0000 ^ entry as u64, 0);
                elf_image(c);
                for a in (STACK_TOP - 0x400..STACK_TOP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(ALLOC_ANSWER);
        answer(c, v);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(DELETE_ANSWER);
        answer(c, v);
    }

    macro_rules! script_fake {
        ($name:ident, $generated:path, $idx:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let v = c.bus.read32(SCRIPT + 4 * $idx);
                answer(c, v);
            }
        };
    }

    script_fake!(fake_spdif, ssx3_game_base::difftest::fakes::deleted_body, 0);
    script_fake!(
        fake_language,
        ssx3_game_base::difftest::fakes::deleted_body,
        1
    );
    script_fake!(
        fake_date_format,
        ssx3_game_base::difftest::fakes::deleted_body,
        2
    );
    script_fake!(
        fake_notation,
        ssx3_game_base::difftest::fakes::deleted_body,
        3
    );
    script_fake!(
        fake_local_time,
        ssx3_game_base::difftest::fakes::deleted_body,
        5
    );

    /// `sceCdReadClock(buf)`: writes the two scripted words into the buffer, answers the script.
    fn fake_read_clock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let buf = c.g[A0][0] as u32;
        let (lo, hi) = (c.bus.read32(CLOCK_WORDS), c.bus.read32(CLOCK_WORDS + 4));
        c.bus.write32(buf, lo);
        c.bus.write32(buf + 4, hi);
        let v = c.bus.read32(SCRIPT + 16);
        answer(c, v);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 8] = [
            (0x0031_7d70, fake_alloc),
            (0x0031_7e50, fake_delete),
            (0x0040_baa8, fake_spdif),
            (0x0040_b9e8, fake_language),
            (0x0040_bb38, fake_date_format),
            (0x0040_bc08, fake_notation),
            (0x0040_bfe0, fake_local_time),
            (0x0040_2520, fake_read_clock),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    // --- The clock fixtures. --------------------------------------------------------------------

    /// A running clock: time of day, date, the last tick, and a timer whose `now - last` is
    /// sometimes zero, sometimes long, sometimes behind; periods 0 (a divide by zero), 1, 60,
    /// 3600, 7, 1000.
    fn clock_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), TIMER);
        let now = r.next_u32();
        let diff = r.next_u32() % 4_000_000;
        let last = if seed % 7 == 0 {
            now.wrapping_add(diff)
        } else {
            now.wrapping_sub(diff)
        };
        let period = [0u32, 1, 60, 3600, 7, 1000][(seed % 6) as usize];
        put32(c, TIMER + TIMER_PERIOD, period);
        put32(c, TIMER + TIMER_NOW, now);
        put32(c, CLOCK + CK_LAST_TICK, last);
        put32(c, CLOCK + CK_HOUR, r.next_u32() % 24);
        put32(c, CLOCK + CK_MINUTE, r.next_u32() % 60);
        put32(c, CLOCK + CK_SECOND, r.next_u32() % 60);
        put32(c, CLOCK + CK_YEAR, 1990 + r.next_u32() % 60);
        put32(c, CLOCK + CK_MONTH, 1 + r.next_u32() % 12);
        put32(c, CLOCK + CK_DAY, 1 + r.next_u32() % 28);
    }

    /// No ticks, a few, many (the days roll over: the real `Time_AddSeconds` and the typed
    /// `Date_AddDays` run on both sides), a negative difference, a zero period.
    #[test]
    fn clock_update_boundary() {
        run(a_clock_update, 0x002c_73c0, SEEDS, &|c, r, seed| {
            clock_fixture(c, r, seed);
            args(c, &[CLOCK]);
        });
    }

    fn get3_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        clock_fixture(c, r, seed);
        args(c, &[CLOCK, OUT, OUT + 4, OUT + 8]);
    }

    #[test]
    fn clock_get_time_boundary() {
        run(a_clock_get_time, 0x002c_7100, SEEDS, &get3_fixture);
    }

    #[test]
    fn clock_get_date_boundary() {
        run(a_clock_get_date, 0x002c_7160, SEEDS, &get3_fixture);
    }

    /// Every month 0..13 (February with leap and common years: the real leap-year test runs),
    /// the months before and after August.
    #[test]
    fn days_in_month_boundary() {
        store_v0!(t, a_days_in_month);
        run(t, 0x002c_7208, SEEDS, &|c, _, seed| {
            args(c, &[CLOCK, seed % 14, 1896 + seed % 230]);
        });
    }

    /// 0 to 140 days (negative too) on a date of any month and year: stays in the month, rolls
    /// into the next months and years.
    #[test]
    fn date_add_days_boundary() {
        run(a_date_add_days, 0x002c_7260, SEEDS, &|c, r, _| {
            put32(c, DATA + 0x400, 1 + r.next_u32() % 31);
            put32(c, DATA + 0x404, 1 + r.next_u32() % 12);
            put32(c, DATA + 0x408, 1990 + r.next_u32() % 60);
            let count = (r.next_u32() % 140).wrapping_sub(10);
            args(c, &[CLOCK, DATA + 0x400, DATA + 0x404, DATA + 0x408, count]);
        });
    }

    /// The formatters' `char*` format strings (the synthetic image has hash bytes there, which
    /// the real formatter expands past the old body's stack buffer, over its return address).
    fn put_formats(c: &mut Cpu) {
        for (at, text) in [
            (FMT_TIME_24, "%02d:%02d:%02d"),
            (FMT_TIME_AM, "%02d:%02d:%02d AM"),
            (FMT_TIME_PM, "%02d:%02d:%02d PM"),
            (FMT_YEAR_FIRST, "%04d:%02d:%02d"),
            (FMT_DAY_OR_MONTH_FIRST, "%02d:%02d:%04d"),
        ] {
            crate::difftest::put_c_str(c, at, text);
        }
    }

    /// Modes 0 (24 hours), 1 (hours before 12, 12 and up, negative), 2, 3 and -1 (the unformatted
    /// buffer); sizes 0 to 40 units; the real formatter and copier run on both sides.
    #[test]
    fn format_time_boundary() {
        run(a_format_time, 0x002c_6f78, SEEDS, &|c, r, seed| {
            put_formats(c);
            let hour = pick(r, &[0, 5, 11, 12, 13, 23, 25, 0xffff_ffff]);
            let mode = [0u32, 1, 2, 3, 0xffff_ffff][(seed % 5) as usize];
            args(
                c,
                &[
                    CLOCK,
                    STRING_OUT,
                    r.next_u32() % 41,
                    hour,
                    r.next_u32() % 60,
                    r.next_u32() % 60,
                    mode,
                ],
            );
        });
    }

    /// The three orders and two unformatted modes (3 and -1); sizes 0 to 40.
    #[test]
    fn format_date_boundary() {
        run(a_format_date, 0x002c_7038, SEEDS, &|c, r, seed| {
            put_formats(c);
            let mode = [0u32, 1, 2, 3, 0xffff_ffff][(seed % 5) as usize];
            args(
                c,
                &[
                    CLOCK,
                    STRING_OUT,
                    r.next_u32() % 41,
                    r.next_u32() % 40,
                    r.next_u32() % 14,
                    1900 + r.next_u32() % 300,
                    mode,
                ],
            );
        });
    }

    // --- The configuration. ---------------------------------------------------------------------

    /// The queries' answers (SPDIF zero and non-zero, region 0..9 and a negative one, date format
    /// 0..3, time notation 0..2), the clock read failing or answering with bytes of any digits;
    /// the timer block's tick comes last.
    fn config_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        put32(c, SCRIPT, if seed % 3 == 0 { 0 } else { 5 });
        put32(
            c,
            SCRIPT + 4,
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xffff_ffff][(seed / 3 % 11) as usize],
        );
        put32(c, SCRIPT + 8, (seed / 5) % 4);
        put32(c, SCRIPT + 12, (seed / 7) % 3);
        put32(c, SCRIPT + 16, (seed / 11) % 2);
        put32(c, SCRIPT + 20, 1);
        put32(c, CLOCK_WORDS, r.next_u32());
        put32(c, CLOCK_WORDS + 4, r.next_u32());
        let world = DATA + 0x1800;
        put32(c, GAME_GP.wrapping_sub(0x848), world);
        put32(c, world + 0x18, r.next_u32());
        // `Create`'s allocator answer.
        put32(c, ALLOC_ANSWER, CONFIG);
        args(c, &[CONFIG]);
    }

    #[test]
    fn config_ctor_boundary() {
        store_v0!(t, a_config_ctor);
        run(t, 0x002c_7478, 400, &|c, r, seed| {
            config_fixture(c, r, seed);
            for k in 0..14 {
                put32(c, CONFIG + 4 * k, r.next_u32());
            }
        });
    }

    /// `Create` allocates (the faked allocator answers `MEM`) and runs the constructor.
    #[test]
    fn config_create_boundary() {
        store_v0!(t, a_config_create);
        run(t, 0x002c_7440, 200, &|c, r, seed| {
            config_fixture(c, r, seed);
            put32(c, ALLOC_ANSWER, MEM);
        });
    }

    /// Both values of the delete flag (bit 0, and the other bits set); the faked `operator
    /// delete` answers a value.
    fn dtor_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        put32(c, DELETE_ANSWER, 0x0080_1230 + r.next_u32() % 0x100 * 16);
        put32(c, CONFIG + CF_VTABLE, r.next_u32());
        args(c, &[CONFIG, [0, 1, 2, 3][(seed % 4) as usize]]);
    }

    #[test]
    fn config_dtor_boundary() {
        store_v0!(t, a_config_dtor);
        run(t, 0x002d_3fd8, 40, &dtor_fixture);
    }

    #[test]
    fn config_base_dtor_boundary() {
        store_v0!(t, a_config_dtor);
        run(t, 0x002d_4030, 40, &dtor_fixture);
    }
}
