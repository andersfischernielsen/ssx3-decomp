//! `src/util/statemachine.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// `ConsoleClock_FormatTime` (0x002c6f78).
//
// `void ConsoleClock::FormatTime(char* out, int pad, int h, int m, int s,
//  int mode)`: format the clock into `out`.

// ---------------------------------------------------------------------------
// `ConsoleClock_Update` (0x002c73c0).
//
// Advances the clock by the whole ticks elapsed since its last update: the
// ticks are `(now - last) / period` with `now` and `period` from the game
// timer block behind `gp - 0x848`. When there are ticks, the time of day
// advances (`Time_AddSeconds` returns the days left over) and the date
// advances by those days (`Date_AddDays`).

// ---------------------------------------------------------------------------
// `ConsoleClock_GetTime` (0x002c7100) and `ConsoleClock_GetDate` (0x002c7160).
//
// Both update the clock first, then copy three of its words to the caller's
// pointers (`a1`, `a2`, `a3`). Time reads `+0x8`, `+0xc`, `+0x10`; date reads
// `+0x1c`, `+0x18`, `+0x14`.

// ---------------------------------------------------------------------------
// `Date_DaysInMonth` (0x002c7208).
//
// `int Date_DaysInMonth(self, int month, int year)`: 28 or 29 for February
// (leap years from `Date_IsLeapYear`), else 31 or 30: `m += (m >= 8)`, then
// an odd `m` has 31 days.

// ---------------------------------------------------------------------------
// `Date_AddDays` (0x002c7260).
//
// `void Date_AddDays(self, int* day, int* month, int* year, int count)`:
// moves the date forward `count` days, month by month.

// ---------------------------------------------------------------------------
// `cConsoleConfig::setDateString` (0x002c7038), `ConsoleClock_FormatDate`.
//
// `void setDateString(char* dst, int size, int day, int month, int year,
// int mode)`: formats the date into a 0x40-byte buffer with one of three
// orders (mode 0 `yyyy:mm:dd`, mode 1 `mm:dd:yyyy`, mode 2 `dd:mm:yyyy`) and
// copies at most `size` 16-bit units to `dst`. Any other mode copies the
// buffer as it is.

/// `cPS2ConsoleConfig` deleting destructor (0x2d3fd8): the vtable 0x487480 at
/// +0x34, then `operator delete(this)` when bit 0 of the flags is set.
pub fn c_ps2_console_config_v01(c: &mut Cpu) {
    crate::game::visualfx::worldlightman::deleting_dtor(c, 0x34, 0x0048_7480, 0x002d_3ffc);
}

#[cfg(test)]
pub(crate) mod tests {}
