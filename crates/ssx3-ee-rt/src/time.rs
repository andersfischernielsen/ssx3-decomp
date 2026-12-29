//! Machine time: what the hardware schedules run on.
//!
//! Game time is frames over the game rate (`ssx3_game::tick`). The machine's time is finer and on
//! the wall clock: the VBlank, the EE timers, the sound driver's tick and the SIF DMA keep their
//! console schedules at every game rate. Its unit is one period of the EE clock
//! (1/294,912,000 s), so every schedule of the console is a whole number of it, and the numbers
//! are those the machine always used.
//!
//! Durations derived from a frequency are truncated to whole units, as the machine computed them.

use std::fmt;
use std::ops::{Add, AddAssign, Div, Mul, Sub, SubAssign};

/// A point in machine time, or a duration: a count of EE clock periods.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct Time(u64);

/// Units per second: the EE clock, 294.912 MHz.
pub const HZ: u64 = 294_912_000;
/// The bus clock (half the EE clock), which the timers and the SIF count.
pub const BUS_HZ: u64 = HZ / 2;

impl Time {
    pub const ZERO: Time = Time(0);
    /// Never: later than any time the machine reaches.
    pub const NEVER: Time = Time(u64::MAX);
    /// The smallest step: one EE clock period.
    pub const CYCLE: Time = Time(1);

    /// `n` EE clock periods (what register-level code counts in `Cpu::cycles`).
    pub const fn from_cycles(n: u64) -> Time {
        Time(n)
    }

    /// The time in EE clock periods.
    pub const fn cycles(self) -> u64 {
        self.0
    }

    /// `n` bus clock periods.
    pub const fn from_bus_cycles(n: u64) -> Time {
        Time(n * (HZ / BUS_HZ))
    }

    /// `s` seconds.
    pub const fn from_secs(s: u64) -> Time {
        Time(s * HZ)
    }

    /// One period of `hz`.
    pub const fn from_hz(hz: u64) -> Time {
        Time(HZ / hz)
    }

    /// One period of the frequency `num / den` Hz (NTSC rates: `period(60_000, 1001)`).
    pub const fn period(num: u64, den: u64) -> Time {
        Time(HZ * den / num)
    }

    /// `n` samples at `rate` Hz.
    pub const fn from_samples(n: u64, rate: u64) -> Time {
        Time(HZ * n / rate)
    }

    /// `self * n`.
    pub const fn times(self, n: u64) -> Time {
        Time(self.0 * n)
    }

    /// `self / n`, truncated.
    pub const fn divided(self, n: u64) -> Time {
        Time(self.0 / n)
    }

    pub const fn saturating_add(self, d: Time) -> Time {
        Time(self.0.saturating_add(d.0))
    }

    pub const fn saturating_sub(self, d: Time) -> Time {
        Time(self.0.saturating_sub(d.0))
    }
}

impl Add for Time {
    type Output = Time;
    fn add(self, d: Time) -> Time {
        Time(self.0 + d.0)
    }
}

impl AddAssign for Time {
    fn add_assign(&mut self, d: Time) {
        self.0 += d.0;
    }
}

impl Sub for Time {
    type Output = Time;
    fn sub(self, d: Time) -> Time {
        Time(self.0 - d.0)
    }
}

impl SubAssign for Time {
    fn sub_assign(&mut self, d: Time) {
        self.0 -= d.0;
    }
}

impl Mul<u64> for Time {
    type Output = Time;
    fn mul(self, n: u64) -> Time {
        self.times(n)
    }
}

impl Div<u64> for Time {
    type Output = Time;
    fn div(self, n: u64) -> Time {
        self.divided(n)
    }
}

/// How many whole `d` fit in `self`.
impl Div for Time {
    type Output = u64;
    fn div(self, d: Time) -> u64 {
        self.0 / d.0
    }
}

/// In EE clock periods, as the traces always printed the time.
impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// NTSC video timing.
pub mod video {
    use super::Time;

    /// One VSync at 59.94 Hz (60,000/1001).
    pub const VSYNC: Time = Time::period(60_000, 1001);
    /// One VSync at the VSync rate `hz` × 1000/1001 (60: [`VSYNC`]).
    pub const fn vsync_at(hz: u64) -> Time {
        Time::period(1000 * hz, 1001)
    }
    /// Lines per NTSC field.
    pub const LINES: u64 = 263;
    /// One scanline: a 263rd of the field.
    pub const SCANLINE: Time = VSYNC.divided(LINES);
    /// Lines of the vertical blank on NTSC.
    pub const VBLANK_LINES: u64 = 22;
    /// How long VBlank lasts: from its start to its end interrupt.
    pub const VBLANK: Time = SCANLINE.times(VBLANK_LINES);
}

#[cfg(test)]
mod tests {
    use super::video::*;
    use super::*;

    /// The schedules the machine kept in raw cycles, to the cycle.
    #[test]
    fn the_schedules_are_the_machines() {
        assert_eq!(VSYNC.cycles(), 294_912_000 * 1001 / 60_000);
        assert_eq!(VSYNC.cycles(), 4_920_115);
        assert_eq!(vsync_at(60), VSYNC);
        assert_eq!(vsync_at(120).cycles(), 294_912_000 * 1001 / 120_000);
        assert_eq!(SCANLINE.cycles(), 18_707);
        assert_eq!(VBLANK.cycles(), 18_707 * 22);
        assert_eq!(Time::from_secs(10).cycles(), 10 * 294_912_000);
        assert_eq!(Time::from_hz(4000).cycles(), 73_728);
        assert_eq!(Time::from_samples(512, 48_000).cycles(), 3_145_728);
        assert_eq!(Time::from_bus_cycles(256).cycles(), 512);
        assert_eq!(Time::from_hz(15_734).cycles(), 18_743);
    }

    #[test]
    fn arithmetic() {
        let t = Time::from_cycles(100);
        assert_eq!(t + Time::CYCLE, Time::from_cycles(101));
        assert_eq!(t - Time::CYCLE, Time::from_cycles(99));
        assert_eq!(t * 3, Time::from_cycles(300));
        assert_eq!(t / 3, Time::from_cycles(33));
        assert_eq!(t / Time::from_cycles(30), 3);
        assert_eq!(Time::ZERO.saturating_sub(t), Time::ZERO);
        assert_eq!(Time::NEVER.saturating_add(t), Time::NEVER);
        assert_eq!(format!("{t}"), "100");
    }
}
