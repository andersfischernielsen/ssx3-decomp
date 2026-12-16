//! Keeps the two games level: the one that is ahead runs a little slower until it is not.
//!
//! The games start their steps some VBlanks apart, and stay so. The side that is ahead needs
//! the other player's input that much sooner, so the other side has to send it further ahead
//! ([`crate::delay`]), and that player's own rider answers later by as much.
//!
//! How far ahead we are comes from when the other side's input arrives. The game sends a packet
//! when its own queue is down to [`BELOW_LIMIT`] ticks short of its send limit with it, so a
//! packet says which step the other game was at, and half the round trip how long ago. A delay
//! on the way makes us look further ahead, so the least of a [`WINDOW`] counts, with the
//! shortest round trip in it.
//!
//! Its queue may be shorter than the limit we asked for: the game takes one sample every three
//! steps, so a limit that goes up fills the queue only when that game waits. So the lowest limit
//! asked for counts. That can make us look less far ahead than we are, never further; taking the
//! present limit would have each side hold back for the other in turn, for the whole race.

use crate::delay::{self, BELOW_LIMIT, PACKET_TICKS};
use ssx3_core::input_wait::Counts;
use std::time::Duration;

/// Watch this long before holding back, and with at least so many packets.
const WINDOW: Duration = Duration::from_secs(2);
const ENOUGH: u32 = 20;
/// Up to this many ticks apart is level.
const LEVEL: f64 = 1.0;
/// Holding back makes a VBlank longer by one part in so many.
const ONE_LONGER_IN: u32 = 10;
/// A side that is this far ahead has run out of input and waits, so more is a wrong count (a
/// race that went on over a new link).
const MOST: f64 = delay::MOST as f64;

#[derive(Default)]
pub struct Level {
    /// How long a VBlank lasts, and the lowest limit we have asked for; 0 until the first step.
    vblank: Duration,
    least_limit: u32,
    /// Packets of the other player's input that have arrived.
    pub packets: u32,
    window: Window,
    /// Time still to hold back, and held back so far.
    hold: Duration,
    pub held: Duration,
}

#[derive(Default)]
struct Window {
    time: Duration,
    packets: u32,
    /// How many ticks ahead we looked, at least, with the time on the way still in it.
    ahead: Option<f64>,
    /// The shortest round trip (ms).
    trip: Option<u32>,
}

impl Level {
    /// `packets` of the other player's input have arrived, `since_step` after the last of our
    /// game's steps in `counts`.
    pub fn arrived(&mut self, packets: u32, counts: Counts, since_step: Duration) {
        self.packets += packets;
        if packets == 0 || counts.ran == 0 || self.least_limit == 0 {
            return;
        }
        // Where our game is and where the other was when it sent the last of them, in ticks.
        let part = since_step.as_secs_f64() / self.vblank.as_secs_f64();
        let ours = f64::from(counts.ran - 1) + part.min(1.0);
        let sent_to = counts.delay_first + self.packets * PACKET_TICKS;
        let theirs = f64::from(sent_to) - f64::from(self.least_limit - BELOW_LIMIT);
        let w = &mut self.window;
        w.packets += packets;
        w.ahead = Some(w.ahead.map_or(ours - theirs, |a| a.min(ours - theirs)));
    }

    /// A round trip has been measured.
    pub fn trip(&mut self, ms: u32) {
        let w = &mut self.window;
        w.trip = Some(w.trip.map_or(ms, |t| t.min(ms)));
    }

    /// At a VBlank, with the send limit we ask for (0 before the first step): how much longer
    /// this one is to last.
    pub fn vblank(&mut self, limit: u32, vblank: Duration) -> Duration {
        self.vblank = vblank;
        if limit != 0 {
            self.least_limit = match self.least_limit {
                0 => limit,
                least => least.min(limit),
            };
        }
        if !self.hold.is_zero() {
            let longer = (vblank / ONE_LONGER_IN).min(self.hold);
            self.hold -= longer;
            self.held += longer;
            self.window = Window::default();
            return longer;
        }
        self.window.time += vblank;
        if self.window.time >= WINDOW {
            let ahead = std::mem::take(&mut self.window).ticks_ahead(vblank);
            if let Some(ahead) = ahead.filter(|&a| a > LEVEL && a <= MOST) {
                self.hold = vblank.mul_f64(ahead);
            }
        }
        Duration::ZERO
    }
}

impl Window {
    fn ticks_ahead(&self, vblank: Duration) -> Option<f64> {
        let (ahead, trip) = (self.ahead?, self.trip?);
        // The clock counts whole milliseconds, so a trip may have taken one more.
        let one_way = f64::from(trip + 1) / 2000.0;
        (self.packets >= ENOUGH).then(|| ahead - one_way / vblank.as_secs_f64())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V60: Duration = Duration::from_nanos(16_683_333);
    const V120: Duration = Duration::from_nanos(8_341_666);
    const SECOND: Duration = Duration::from_secs(1);
    const FIRST: u32 = 27;
    const ONE_WAY: Duration = Duration::from_millis(30);

    /// Our side of a race that we run `ahead` ticks ahead of the other game, whose queue is
    /// filled to the limit `theirs`.
    struct Race {
        level: Level,
        vblank: Duration,
        ahead: f64,
        asked: u32,
        theirs: u32,
        sent: u32,
        clock: u32,
    }

    impl Race {
        fn new(ahead: f64, vblank: Duration) -> Race {
            let mut level = Level::default();
            level.vblank(21, vblank);
            Race {
                level,
                vblank,
                ahead,
                asked: 21,
                theirs: 21,
                sent: 0,
                clock: 0,
            }
        }

        /// A packet that was `late` on top of the usual way.
        fn packet(&mut self, late: Duration) {
            self.sent += 1;
            let sent_at = f64::from(FIRST + self.sent * PACKET_TICKS - (self.theirs - BELOW_LIMIT));
            let way = (ONE_WAY + late).as_secs_f64() / self.vblank.as_secs_f64();
            let ours = sent_at + way + self.ahead;
            let counts = Counts {
                ran: ours as u32 + 1,
                delay_first: FIRST,
                ..Counts::default()
            };
            let since = self.vblank.mul_f64(ours.fract());
            self.level.arrived(1, counts, since);
            self.level.trip(2 * ONE_WAY.as_millis() as u32 + 7);
            self.level.trip(2 * ONE_WAY.as_millis() as u32);
        }

        /// Runs the race; how long we held back in it.
        fn run(&mut self, time: Duration) -> Duration {
            let before = self.level.held;
            for _ in 0..time.as_nanos() / self.vblank.as_nanos() {
                self.clock += 1;
                if self.clock.is_multiple_of(PACKET_TICKS) {
                    let late = Duration::from_millis(u64::from(self.clock * 7 % 10));
                    self.packet(late);
                }
                let longer = self.level.vblank(self.asked, self.vblank);
                assert!(longer <= self.vblank / 10, "{longer:?}");
                self.ahead -= longer.as_secs_f64() / self.vblank.as_secs_f64();
            }
            self.level.held - before
        }
    }

    #[test]
    fn the_side_that_is_ahead_holds_back_until_it_is_level_and_no_longer() {
        for vblank in [V60, V120] {
            for ahead in [1.5, 4.4, 8.0] {
                let mut r = Race::new(ahead, vblank);
                r.run(SECOND * 8);
                assert!(r.ahead.abs() < 0.5, "{ahead} ticks became {}", r.ahead);
                assert_eq!(r.run(SECOND * 60), Duration::ZERO);
            }
        }
    }

    #[test]
    fn a_side_that_is_level_or_behind_does_not() {
        for vblank in [V60, V120] {
            for ahead in [0.9, 0.0, -0.9, -8.0] {
                let held = Race::new(ahead, vblank).run(SECOND * 20);
                assert_eq!(held, Duration::ZERO, "{ahead}");
            }
        }
    }

    #[test]
    fn a_limit_that_went_up_may_not_have_filled_the_queue() {
        let mut r = Race::new(0.0, V120);
        r.run(SECOND * 4);
        r.asked = 24;
        assert_eq!(r.run(SECOND * 20), Duration::ZERO, "it has not");
        r.theirs = 24;
        assert_eq!(r.run(SECOND * 20), Duration::ZERO, "it has");
    }

    #[test]
    fn a_limit_that_went_down_counts() {
        let mut r = Race::new(0.0, V120);
        r.run(SECOND * 4);
        (r.asked, r.theirs) = (18, 18);
        assert_eq!(r.run(SECOND * 20), Duration::ZERO);
        r.ahead = 5.0;
        r.run(SECOND * 8);
        assert!(r.ahead.abs() < 0.5, "{}", r.ahead);
    }

    #[test]
    fn a_few_packets_or_none_say_nothing() {
        let mut r = Race::new(8.0, V120);
        for _ in 0..ENOUGH - 1 {
            r.packet(Duration::ZERO);
        }
        for _ in 0..1000 {
            assert_eq!(r.level.vblank(21, V120), Duration::ZERO);
        }
    }

    #[test]
    fn a_lead_that_cannot_be_is_not_held_back() {
        let mut r = Race::new(20.0, V120);
        r.run(SECOND * 8);
        assert!(r.ahead.abs() < 0.5, "{}", r.ahead);
        let held = Race::new(500.0, V120).run(SECOND * 20);
        assert_eq!(held, Duration::ZERO);
    }
}
