//! How often the game's input sync let a game step run, for the race link's report
//! (`ssx3-net`). The game skips a step while a player's input is missing and never makes it
//! up, so the waited steps are the race clock's loss against real time, until the VBlanks that
//! follow come faster to make up for it (`ssx3_ps2::net_native`).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static RAN: AtomicU32 = AtomicU32::new(0);
static WAITED: AtomicU32 = AtomicU32::new(0);
static STREAK: AtomicU32 = AtomicU32::new(0);
static LONGEST: AtomicU32 = AtomicU32::new(0);
static DELAY_FIRST: AtomicU32 = AtomicU32::new(0);
static DELAY: AtomicU32 = AtomicU32::new(0);
static DELAY_MAX: AtomicU32 = AtomicU32::new(0);
/// When the last step ran.
static RAN_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// The counts since the last [`reset`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub ran: u32,
    pub waited: u32,
    /// The most steps waited for in a row.
    pub longest: u32,
    /// The game's send limit, how many ticks of input it may send ahead of the one it plays (not
    /// the delay a player feels, which is shorter): at the first step that ran, now, and at most.
    pub delay_first: u32,
    pub delay: u32,
    pub delay_max: u32,
}

/// One step: did it run, and the send limit the game has chosen.
pub fn step(ran: bool, delay: u32) {
    if ran {
        if RAN.fetch_add(1, Relaxed) == 0 {
            DELAY_FIRST.store(delay, Relaxed);
        }
        *RAN_AT.lock().unwrap() = Some(Instant::now());
        STREAK.store(0, Relaxed);
    } else {
        WAITED.fetch_add(1, Relaxed);
        LONGEST.fetch_max(STREAK.fetch_add(1, Relaxed) + 1, Relaxed);
    }
    DELAY.store(delay, Relaxed);
    DELAY_MAX.fetch_max(delay, Relaxed);
}

pub fn counts() -> Counts {
    Counts {
        ran: RAN.load(Relaxed),
        waited: WAITED.load(Relaxed),
        longest: LONGEST.load(Relaxed),
        delay_first: DELAY_FIRST.load(Relaxed),
        delay: DELAY.load(Relaxed),
        delay_max: DELAY_MAX.load(Relaxed),
    }
}

/// How long ago the last step ran. Asked before [`counts`], it is never too short for them.
pub fn since_step() -> Duration {
    RAN_AT
        .lock()
        .unwrap()
        .map_or(Duration::ZERO, |t| t.elapsed())
}

pub fn reset() {
    *RAN_AT.lock().unwrap() = None;
    for a in [
        &RAN,
        &WAITED,
        &STREAK,
        &LONGEST,
        &DELAY_FIRST,
        &DELAY,
        &DELAY_MAX,
    ] {
        a.store(0, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_steps_streaks_and_the_delay() {
        reset();
        for (ran, delay) in [
            (false, 6),
            (true, 6),
            (false, 6),
            (false, 9),
            (false, 9),
            (true, 9),
            (true, 6),
        ] {
            step(ran, delay);
        }
        let want = Counts {
            ran: 3,
            waited: 4,
            longest: 3,
            delay_first: 6,
            delay: 6,
            delay_max: 9,
        };
        assert_eq!(counts(), want);
        reset();
        assert_eq!(counts(), Counts::default());
    }
}
