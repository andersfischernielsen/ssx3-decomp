//! How far ahead of its own steps each game sends its input.
//!
//! The game sets its send limit from the link's latency word: with `n` whole steps in the word
//! plus three, it sends up to `n` packets ahead, [`PACKET_TICKS`] ticks of input each (at least
//! two packets, and two at a latency of 0). Too low, and the other player's game waits for our
//! input; every step too high is delay between our own pad and our rider.
//!
//! So the side that receives the input decides: it watches how much of the other player's input
//! its game has in hand ([`Delay::vblank`]) and tells the other side what its latency word
//! should say ([`Delay::latency`]). Asking for our own limit instead would not do: that is the
//! input the *other* side waits for.

use ssx3_core::input_wait::Counts;
use std::time::Duration;

/// Ticks of input in one of the game's packets, and so the step of the send limit.
pub const PACKET_TICKS: u32 = 3;
/// With the packet it sends, the game's queue is this much shorter than its send limit.
pub const BELOW_LIMIT: u32 = 2;
/// The most the send limit may be, in ticks. The least is what [`covers_a_loss`].
pub const MOST: u32 = 24;
/// After a step up the next one waits this long: the other side has to hear of it, and its game
/// smooths the latency word.
const SETTLE: Duration = Duration::from_millis(500);
/// A step down follows this long without the input in hand coming down to [`NEAR_EMPTY`] ticks,
/// which can be luck: see [`covers_a_loss`].
const CALM: Duration = Duration::from_secs(10);
const NEAR_EMPTY: i64 = PACKET_TICKS as i64;

#[derive(Default)]
pub struct Delay {
    /// The send limit we want the other side to have; 0 until the first step.
    limit: u32,
    /// The counts at the last VBlank, and whether a step waited then.
    last: Counts,
    waiting: bool,
    /// Since the last step up, and since the input in hand was last low.
    since_up: Duration,
    calm: Duration,
}

impl Delay {
    /// At a VBlank, before more input is handed over: `counts` of the game's steps, `packets` of
    /// the other player's input handed to the game so far, and the one-way latency measured. The
    /// first limit comes from it, and later ones do not go below what it needs.
    pub fn vblank(&mut self, counts: Counts, packets: u32, measured_ms: u16, vblank: Duration) {
        if counts.ran == 0 {
            return;
        }
        if self.limit == 0 {
            let steps = Duration::from_millis(measured_ms.into()).as_nanos() / vblank.as_nanos();
            self.limit = ((3 + steps as u32) * PACKET_TICKS).min(MOST);
            self.since_up = SETTLE;
            // What waited before the first step was not waiting for want of delay.
            self.last = counts;
        }
        let (ran, waited) = (
            counts.ran != self.last.ran,
            counts.waited != self.last.waited,
        );
        self.last = counts;
        self.since_up += vblank;
        if waited {
            self.calm = Duration::ZERO;
            if !self.waiting && self.since_up >= SETTLE && self.limit < MOST {
                self.limit += PACKET_TICKS;
                self.since_up = Duration::ZERO;
            }
        } else if in_hand(counts, packets) <= NEAR_EMPTY {
            self.calm = Duration::ZERO;
        } else if ran {
            self.calm += vblank;
            if self.calm >= CALM && covers_a_loss(self.limit - PACKET_TICKS, measured_ms, vblank) {
                self.limit -= PACKET_TICKS;
                self.calm = Duration::ZERO;
            }
        }
        self.waiting = waited;
    }

    /// The send limit we want the other side to have; 0 until the first step.
    pub fn limit(&self) -> u32 {
        self.limit
    }

    /// The latency (ms) that gives the other side's game this limit, the middle of the range that
    /// does; `None` before the first step.
    pub fn latency(&self, vblank: Duration) -> Option<u16> {
        let half_steps = (2 * self.limit / PACKET_TICKS).checked_sub(5);
        (self.limit != 0)
            .then(|| (vblank * half_steps.unwrap_or(0) / 2).as_secs_f64() * 1000.0)
            .map(|ms| ms.round() as u16)
    }
}

/// Does the queue of a game with this send limit outlast a lost packet? The input has to be there
/// after one way and up to a VBlank, or with the next packet if the first was lost.
///
/// A step down to less would last: ten seconds without a loss are common enough, and a limit that
/// goes up again fills the queue only when the other side's own game waits.
fn covers_a_loss(limit: u32, one_way_ms: u16, vblank: Duration) -> bool {
    let queue = limit.saturating_sub(BELOW_LIMIT + PACKET_TICKS);
    let one_way = Duration::from_millis(one_way_ms.into());
    vblank * queue >= one_way + vblank * (1 + PACKET_TICKS)
}

/// Ticks of the other player's input the game has and has not used: it starts with as many empty
/// ones as its first send limit, gets a packet's at a time and uses one a step.
fn in_hand(counts: Counts, packets: u32) -> i64 {
    i64::from(counts.delay_first + packets * PACKET_TICKS) - i64::from(counts.ran)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V60: Duration = Duration::from_nanos(16_683_333);
    const V120: Duration = Duration::from_nanos(8_341_666);

    /// A game that runs or waits one step a VBlank, with `queue` ticks of input in hand.
    struct Game {
        delay: Delay,
        counts: Counts,
        vblank: Duration,
        /// The latency measured once the race runs.
        measured_ms: u16,
    }

    impl Game {
        fn new(measured_ms: u16, vblank: Duration) -> Game {
            let counts = Counts {
                ran: 1,
                delay_first: 9,
                ..Counts::default()
            };
            let mut delay = Delay::default();
            assert_eq!(delay.latency(vblank), None);
            delay.vblank(counts, 100, measured_ms, vblank);
            Game {
                delay,
                counts,
                vblank,
                measured_ms: 99,
            }
        }

        fn run(&mut self, time: Duration, queue: u32) {
            for _ in 0..time.as_nanos() / self.vblank.as_nanos() {
                self.counts.ran += 1;
                // Whole packets, so the first limit makes up the rest.
                let used = self.counts.ran + queue;
                let packets = used / PACKET_TICKS;
                self.counts.delay_first = used - packets * PACKET_TICKS;
                assert_eq!(in_hand(self.counts, packets), queue.into());
                self.delay
                    .vblank(self.counts, packets, self.measured_ms, self.vblank);
            }
        }

        fn wait(&mut self, steps: u32) {
            for _ in 0..steps {
                self.counts.waited += 1;
                self.delay
                    .vblank(self.counts, 0, self.measured_ms, self.vblank);
            }
        }
    }

    const SECOND: Duration = Duration::from_secs(1);

    /// The game's formula (`InputSync_Update`), for a word that has been the same for a while.
    fn games_limit(latency_ms: u16, vblank: Duration) -> u32 {
        let step = vblank.as_secs_f64();
        let packets = match latency_ms {
            0 => 2,
            ms => ((f64::from(ms) / 1000.0 + 3.0 * step) / step) as u32,
        };
        packets * PACKET_TICKS
    }

    #[test]
    fn the_latency_gives_the_game_the_limit_we_want() {
        for vblank in [V60, V120] {
            for limit in (6..=MOST).step_by(PACKET_TICKS as usize) {
                let delay = Delay {
                    limit,
                    ..Delay::default()
                };
                let ms = delay.latency(vblank).unwrap();
                assert_eq!(games_limit(ms, vblank), limit, "{ms} ms");
            }
        }
    }

    #[test]
    fn the_first_limit_is_the_games_own_for_the_measured_latency() {
        for vblank in [V60, V120] {
            for ms in [1, 7, 20, 40, 41] {
                let limit = Game::new(ms, vblank).delay.limit;
                assert_eq!(limit, games_limit(ms, vblank), "{ms} ms");
            }
            assert_eq!(Game::new(2500, vblank).delay.limit, MOST);
        }
    }

    #[test]
    fn waits_before_the_first_step_ask_for_nothing() {
        let mut delay = Delay::default();
        let mut counts = Counts::default();
        for _ in 0..50 {
            counts.waited += 1;
            delay.vblank(counts, 0, 1, V60);
        }
        (counts.ran, counts.delay_first) = (1, 9);
        delay.vblank(counts, 0, 1, V60);
        assert_eq!(delay.limit, 9);
    }

    #[test]
    fn a_wait_asks_for_one_step_more_and_no_other_until_it_is_felt() {
        let mut g = Game::new(1, V120);
        assert_eq!(g.delay.limit, 9);
        g.wait(40);
        assert_eq!(g.delay.limit, 12, "one wait, however long");
        g.run(SECOND / 10, 5);
        g.wait(1);
        assert_eq!(g.delay.limit, 12, "too soon");
        g.run(SECOND / 2, 5);
        g.wait(1);
        assert_eq!(g.delay.limit, 15);
        for _ in 0..9 {
            g.run(SECOND, 5);
            g.wait(1);
        }
        assert_eq!(g.delay.limit, MOST);
    }

    #[test]
    fn ten_calm_seconds_take_one_step_off() {
        let mut g = Game::new(60, V60);
        g.measured_ms = 1;
        assert_eq!(g.delay.limit, 18);
        g.run(SECOND * 99 / 10, 4);
        assert_eq!(g.delay.limit, 18);
        g.run(SECOND / 5, 4);
        assert_eq!(g.delay.limit, 15);
        // Once within a packet of empty, and the ten seconds start again.
        g.run(SECOND * 9, 4);
        g.run(V60, 3);
        g.run(SECOND * 9, 4);
        assert_eq!(g.delay.limit, 15);
        g.run(SECOND * 3 / 2, 4);
        assert_eq!(g.delay.limit, 12);
    }

    #[test]
    fn no_calm_takes_off_what_a_lost_packet_needs() {
        // The limit that stays, for the latency measured at 60 and 120 Hz.
        for (measured_ms, at_60, at_120) in [(1, 12, 12), (37, 12, 15), (65, 15, 18), (89, 15, 21)]
        {
            for (vblank, least) in [(V60, at_60), (V120, at_120)] {
                let mut g = Game::new(2500, vblank);
                g.measured_ms = measured_ms;
                assert_eq!(g.delay.limit, MOST);
                g.run(SECOND * 90, 9);
                assert_eq!(g.delay.limit, least, "{measured_ms} ms, {vblank:?}");
            }
        }
        // A first limit below that stays as it is.
        let mut g = Game::new(7, V120);
        g.measured_ms = 7;
        g.run(SECOND * 90, 9);
        assert_eq!(g.delay.limit, 9);
    }

    #[test]
    fn a_game_that_stands_still_is_not_calm() {
        let mut g = Game::new(60, V60);
        for _ in 0..2000 {
            g.delay.vblank(g.counts, 100, 1, V60);
        }
        assert_eq!(g.delay.limit, 18);
    }
}
