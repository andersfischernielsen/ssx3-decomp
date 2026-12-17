//! The online library's IOP side, natively: DirtySock requests (`SifRpc::DirtySock`) answered
//! by `ssx3_net::Net` with host sockets, instead of `DRTYSCKF.IRX` on the IOP.
//!
//! On with `SSX3_ONLINE=<host>:<port>` (the lobby to use); without it there is no service and
//! the game's transport stays as it was. `SSX3_TRACE_SIF` logs the requests.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ssx3_core::input_wait::{self, Counts};
use ssx3_net::Net;

use crate::cpu::Cpu;

/// The race link names its buffers by their uncached addresses.
const PHYSICAL: u32 = 0x1fff_ffff;

/// The service for an `SSX3_ONLINE` value, or why there is none. Online is on only for a
/// host:port with an IPv4 address, in a build that knows its build id; an unset, empty,
/// unresolvable or IPv6-only value leaves the game fully offline.
fn resolve(spec: Option<&str>, build: &str, trace: bool) -> Result<Net, Option<String>> {
    let Some(spec) = spec.filter(|s| !s.is_empty()) else {
        return Err(None);
    };
    if build.is_empty() {
        return Err(Some(format!(
            "SSX3_ONLINE={spec}: this build has no build id (not built from a git checkout); online is off"
        )));
    }
    Net::new(spec, trace).ok_or_else(|| {
        Some(format!(
            "SSX3_ONLINE={spec}: not a host:port with an IPv4 address; online is off"
        ))
    })
}

fn service() -> &'static Mutex<Option<Net>> {
    static S: OnceLock<Mutex<Option<Net>>> = OnceLock::new();
    S.get_or_init(|| {
        let spec = ssx3_core::config::var("SSX3_ONLINE");
        let trace = ssx3_core::config::var("SSX3_TRACE_SIF").is_some();
        let net = match resolve(spec.as_deref(), ssx3_net::BUILD_ID, trace) {
            Ok(net) => {
                eprintln!("[net] online service (native) for {}", net.server());
                Some(net)
            }
            Err(why) => {
                if let Some(why) = why {
                    eprintln!("[net] {why}");
                }
                None
            }
        };
        Mutex::new(net)
    })
}

fn with_net<R>(f: impl FnOnce(&mut Net) -> R) -> Option<R> {
    service()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .map(f)
}

/// Is online on? Decided once, at the first ask (the boot asks before anything else uses
/// it), from `SSX3_ONLINE`: everything online (the 120 Hz rate, the hooks, the front end's
/// login) keys on this.
pub fn online() -> bool {
    with_net(|_| ()).is_some()
}

/// One DirtySock request (see `SifRpc::DirtySock`): `[status, bytes written to out, 0]`, or
/// `None` when the service is off.
pub fn rpc(
    c: &mut Cpu,
    id: u32,
    args: [u32; 2],
    (data, size): (u32, u32),
    (out, out_size): (u32, u32),
) -> Option<[u32; 3]> {
    let mut guard = service().lock().unwrap_or_else(|e| e.into_inner());
    let net = guard.as_mut()?;
    if id == 0 {
        return Some([0; 3]);
    }
    if id == ssx3_net::PUMP {
        for (at, bytes) in net.pump(vblank_at(crate::machine::vsync_hz())) {
            c.bus.write_bytes(at & PHYSICAL, &bytes);
        }
        if net.started() {
            keep_real_time(net.hold_back());
        }
        return Some([0; 3]);
    }
    let bytes = c.bus.read_bytes(data, size as usize);
    let answer = net.call(id, args, &bytes, out_size as usize);
    // `netw/star` … `netw/shut`: the online session other threads and the rate scaling key on.
    ssx3_core::session::set(net.started());
    let n = answer.out.len().min(out_size as usize);
    c.bus.write_bytes(out, &answer.out[..n]);
    for (at, bytes) in &answer.writes {
        c.bus.write_bytes(at & PHYSICAL, bytes);
    }
    Some([answer.status, n as u32, 0])
}

/// VBlanks the front end has timed itself and that are still to come ([`runner_times`]).
static TIMED: AtomicU32 = AtomicU32::new(0);

/// A front end that paces the game (`Engine::pace`) has just timed the next `vblanks` VBlanks
/// itself: those are not held here. Every other VBlank is: all of them under a runner that
/// only steps (headless), and under a pacing front end the ones a step spans beyond its
/// first (the game's waits). So each VBlank has one owner of its timing.
pub fn runner_times(vblanks: u32) {
    TIMED.store(vblanks, Ordering::Relaxed);
}

/// How long a VBlank lasts at a nominal VSync rate (60: 59.94 Hz).
fn vblank_at(hz: u32) -> Duration {
    Duration::from_nanos(1_001_000_000 / u64::from(hz))
}

/// The most time paid back; what is owed beyond it is dropped.
const OWED_MAX: Duration = Duration::from_millis(500);
/// Paying back makes the VBlanks come this much faster: one in so many is extra.
const ONE_EXTRA_IN: u32 = 10;

/// Race time lost to a late host, or to steps that waited for the other player's input. Both
/// games hold to real time, so one that lost some runs a little faster until it is level again.
#[derive(Default)]
struct Owed {
    time: Duration,
    /// The counts at the last VBlank, and whether a step waited then.
    last: Counts,
    waiting: bool,
    /// The steps that wait now are not owed.
    forgiven: bool,
}

impl Owed {
    /// At a VBlank that came `late`, with the game's steps so far: how long until the next one,
    /// `hold_back` longer when we are ahead of the other player.
    fn next(
        &mut self,
        counts: Counts,
        late: Duration,
        vblank: Duration,
        hold_back: Duration,
    ) -> Duration {
        let waited = counts.waited != self.last.waited;
        let racing = waited || counts.ran != self.last.ran;
        self.last = counts;
        if !racing {
            // Menus and loading: there is no race time to lose.
            (self.time, self.waiting) = (Duration::ZERO, false);
            return vblank;
        }
        if !hold_back.is_zero() {
            // A side that is ahead has nothing to make up, nor what it waits for now.
            (self.time, self.waiting, self.forgiven) = (Duration::ZERO, waited, true);
            return vblank + hold_back;
        }
        if waited && !self.waiting {
            // To wait while paying back is to be ahead of the other player, not behind. Paying
            // on would only mean waiting again, for the rest of the race.
            self.forgiven = !self.time.is_zero();
        }
        self.waiting = waited;
        if waited && self.forgiven {
            self.time = Duration::ZERO;
            return vblank;
        }
        self.time += late;
        if waited {
            self.time = (self.time + vblank).min(OWED_MAX);
            return vblank;
        }
        self.time = self.time.min(OWED_MAX);
        let paid = (vblank / (ONE_EXTRA_IN + 1)).min(self.time);
        self.time -= paid;
        vblank - paid
    }
}

/// Once the game has started the network interface, its VBlanks (this is called at each) come
/// no faster than its VSync rate in real time: the lobby and the other player run in real time,
/// and the game's waits (loading, waiting for the other player) otherwise pass at host speed,
/// with the VBlanks they span, and time out on them. Only lost race time is made up ([`Owed`]),
/// and a game that is ahead of the other player's waits `hold_back` longer.
fn keep_real_time(hold_back: Duration) {
    static HOLD: LazyLock<Mutex<(Option<Instant>, Owed)>> = LazyLock::new(Default::default);
    let (due, owed) = &mut *HOLD.lock().unwrap();
    let (now, vblank) = (Instant::now(), vblank_at(crate::machine::vsync_hz()));
    let timed = TIMED.load(Ordering::Relaxed);
    if timed > 0 {
        TIMED.store(timed - 1, Ordering::Relaxed);
        *due = Some(now + vblank);
        return;
    }
    let at = due.unwrap_or(now);
    let late = now.saturating_duration_since(at);
    if at > now {
        std::thread::sleep(at - now);
    }
    let next = owed.next(input_wait::counts(), late, vblank, hold_back);
    *due = Some(at.max(now) + next);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vblank_lasts_as_long_as_the_vsync_rate_says() {
        assert_eq!(vblank_at(60).as_micros(), 16_683);
        assert_eq!(vblank_at(120).as_micros(), 8_341);
    }

    /// A VBlank that an eleventh divides.
    const V: Duration = Duration::from_micros(8_800);
    const NONE: Duration = Duration::ZERO;

    /// Steps that run or wait, one a VBlank.
    #[derive(Default)]
    struct Race {
        owed: Owed,
        counts: Counts,
    }

    impl Race {
        fn run(&mut self, late: Duration) -> Duration {
            self.counts.ran += 1;
            self.owed.next(self.counts, late, V, NONE)
        }

        fn wait(&mut self) -> Duration {
            self.counts.waited += 1;
            self.owed.next(self.counts, NONE, V, NONE)
        }

        /// Steps that run until nothing is owed: how many came early, and the time that won.
        fn pay_back(&mut self) -> (u32, Duration) {
            let (mut steps, mut won) = (0, NONE);
            loop {
                let next = self.run(NONE);
                assert!(next >= V * 10 / 11, "{next:?}");
                if next == V {
                    return (steps, won);
                }
                (steps, won) = (steps + 1, won + (V - next));
            }
        }
    }

    #[test]
    fn a_late_vblank_is_paid_back_a_tenth_faster() {
        let mut r = Race::default();
        assert_eq!(r.run(NONE), V);
        let first = r.run(V);
        assert_eq!(first, V - V / 11);
        let (steps, won) = r.pay_back();
        assert_eq!((steps + 1, won + (V - first)), (11, V));
    }

    #[test]
    fn steps_that_waited_are_paid_back_when_the_race_runs_again() {
        let mut r = Race::default();
        r.run(NONE);
        for _ in 0..3 {
            assert_eq!(r.wait(), V, "no hurry while there is nothing to run");
        }
        assert_eq!(r.pay_back().1, V * 3);
    }

    #[test]
    fn no_more_than_half_a_second_is_owed() {
        let mut r = Race::default();
        r.run(Duration::from_secs(3));
        assert!(r.pay_back().1 <= OWED_MAX);
        for _ in 0..200 {
            r.wait();
        }
        assert_eq!(r.pay_back().1, OWED_MAX);
    }

    #[test]
    fn waiting_while_paying_back_ends_it() {
        let mut r = Race::default();
        r.run(Duration::from_millis(400));
        assert!(r.run(NONE) < V);
        r.wait();
        r.wait();
        assert_eq!(r.run(NONE), V);
        // The next wait is an ordinary one again.
        r.wait();
        assert_eq!(r.pay_back().1, V);
    }

    #[test]
    fn a_side_that_holds_back_makes_nothing_up() {
        let mut r = Race::default();
        r.run(Duration::from_millis(400));
        r.counts.ran += 1;
        assert_eq!(r.owed.next(r.counts, V, V, V / 10), V + V / 10);
        assert_eq!(r.run(NONE), V);
        // Nor the steps that wait from then on, until the race runs again.
        r.counts.waited += 1;
        assert_eq!(r.owed.next(r.counts, NONE, V, V / 10), V + V / 10);
        r.wait();
        assert_eq!(r.run(NONE), V);
        r.wait();
        assert_eq!(r.pay_back().1, V);
    }

    #[test]
    fn nothing_is_owed_outside_a_race() {
        let mut r = Race::default();
        r.run(Duration::from_millis(400));
        assert_eq!(r.owed.next(r.counts, V, V, NONE), V);
        assert_eq!(r.run(NONE), V);
    }

    /// One definition of online: only a usable lobby address in a build with an id turns it
    /// on; with it, the rate is 120 whatever the setting (`ssx3_game_base::tick::boot_rate`).
    #[test]
    fn online_is_on_only_for_a_usable_lobby_address() {
        for (spec, build, on) in [
            (None, "abc-t", false),
            (Some(""), "abc-t", false),
            (Some("not an address"), "abc-t", false),
            (Some("127.0.0.1"), "abc-t", false),
            (Some("[::1]:11000"), "abc-t", false),
            (Some("127.0.0.1:11000"), "", false),
            (Some("127.0.0.1:11000"), "abc-t", true),
            (Some("localhost:11000"), "abc-t", true),
        ] {
            let net = super::resolve(spec, build, false);
            assert_eq!(net.is_ok(), on, "{spec:?} {build:?}");
            // Unset and empty say nothing; the rest say why online is off.
            if let Err(why) = net {
                assert_eq!(why.is_none(), spec.is_none_or(str::is_empty), "{spec:?}");
            }
        }
    }
}
