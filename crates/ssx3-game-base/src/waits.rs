//! Waits: the one place for the explicit time steps of typed code.
//!
//! What code charges to `c.cycles` is not time (`Cpu::now`), and typed code charges nothing, so a
//! loop that polls the machine (a DMA channel, the IOP, the timer tick) has to move the clock
//! itself, or what it waits for never happens. Every such loop does it here: [`pass`] moves the
//! clock by a machine [`Time`] and delivers what is due, and the other steps are lengths of it.
//! How long a wait may last differs per loop, so the bound stays with the loop; [`wait_round`] is
//! the common bounded one, [`MAX_WAIT`] the common bound of the others.
//!
//! Deadlines and steps must fit in the 64-bit clock: no step here handles an overflow.
//!
//! A job that can sleep until a later VSync awaits `Ctx::sleep` instead.

use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::time::video::LINES;
/// One scanline of the NTSC frame: the step of most polls.
pub use ssx3_ee_rt::time::video::SCANLINE;
use ssx3_ee_rt::{Cpu, Time};

#[cfg(any(test, feature = "difftest"))]
pub mod testing;

/// How many rounds [`wait_round`] lets pass before it halts: about a second of scanlines.
pub const WAIT_ROUNDS: u32 = 0x4000;

/// The bound of a wait that halts: a second of scanlines (60 fields of 263).
pub const MAX_WAIT: Time = SCANLINE.times(LINES * 60);

/// What happens to `pc` when an event is delivered. Without one, nothing touches it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum At {
    /// Set to this address before the delivery, then left as the event leaves it
    /// ([`deliver_event_here`]).
    Head(u32),
    /// Delivered where it stands and put back afterwards, whatever the event did to it.
    Here,
}

/// Let `d` pass, then deliver the events that are due.
pub fn pass(c: &mut Cpu, d: Time, at: At) {
    c.pass(d);
    if !event_due(c) {
        return;
    }
    match at {
        At::Head(head) => deliver_event_here(c, head),
        At::Here => {
            let pc = c.pc;
            c.event();
            c.pc = pc;
        }
    }
}

/// Let one scanline pass, then deliver the events that are due.
pub fn pass_scanline(c: &mut Cpu, at: At) {
    pass(c, SCANLINE, at);
}

/// Let `lines` scanlines pass, delivering each event when it falls due. `pc` is left as the
/// events leave it.
pub fn pass_scanlines(c: &mut Cpu, lines: u32) {
    let target = c.now() + SCANLINE * lines as u64;
    while c.now() < target {
        let step = c.until_event().clamp(Time::CYCLE, target - c.now());
        let pc = c.pc;
        pass(c, step, At::Head(pc));
    }
}

/// The time to the next event: at least one cycle, at most a scanline.
pub fn time_to_event(c: &Cpu) -> Time {
    c.until_event().clamp(Time::CYCLE, SCANLINE)
}

/// Let time pass to the next event (at most a scanline), then deliver what is due.
pub fn pass_to_event(c: &mut Cpu, at: At) {
    pass(c, time_to_event(c), at);
}

/// Move the clock to the next event (at most a scanline) and deliver nothing: for a loop whose
/// own event check can unwind.
pub fn advance_to_event(c: &mut Cpu) {
    c.pass(time_to_event(c));
}

/// One round of a bounded poll at the loop head `head`: time passes to the next event (at most a
/// scanline) and what is due is delivered. False once [`WAIT_ROUNDS`] rounds have passed: the
/// machine has halted with `what`, and the caller must stop polling.
pub fn wait_round(c: &mut Cpu, rounds: &mut u32, head: u32, what: &str) -> bool {
    *rounds += 1;
    if *rounds > WAIT_ROUNDS {
        c.fatal(head, what);
        return false;
    }
    pass_to_event(c, At::Head(head));
    true
}

#[cfg(test)]
mod tests {
    use super::testing::{LINE, MOVED, NEVER, Watch, watch};
    use super::*;
    use ssx3_ee_rt::exec::Executor;
    use std::{cell::RefCell, rc::Rc};

    const START: u32 = 0x1000;
    const HEAD: u32 = 0x2000;

    fn machine() -> Box<Cpu> {
        let mut c = Cpu::detached();
        c.cycles = 1_000_000;
        c.pc = START;
        c
    }

    fn quiet(_: &mut Cpu, _: usize) {}

    /// One step with an event due after `every` cycles.
    fn step(every: u64, f: fn(&mut Cpu)) -> Watch {
        watch(&mut machine(), every, quiet, f)
    }

    /// Cycles as the watch counts them.
    fn t(n: u64) -> Time {
        Time::from_cycles(n)
    }

    #[test]
    fn a_scanline_is_the_machines() {
        assert_eq!(SCANLINE.cycles(), LINE);
        assert_eq!(MAX_WAIT.cycles(), LINE * 263 * 60);
    }

    #[test]
    fn pass_delivers_only_what_is_due() {
        let early = step(101, |c| pass(c, t(100), At::Here));
        assert_eq!((early.events.len(), early.end), (0, (100, START)));
        let due = step(100, |c| pass(c, t(100), At::Here));
        assert_eq!((due.events, due.end), (vec![(100, START)], (100, START)));
        let overdue = step(7, |c| pass(c, t(100), At::Here));
        assert_eq!(overdue.events, [(100, START)]);
    }

    /// Only `Here` undoes what the event did to `pc`.
    #[test]
    fn an_event_that_moves_pc() {
        let here = step(5, |c| pass(c, t(5), At::Here));
        assert_eq!((here.events, here.end), (vec![(5, START)], (5, START)));
        let head = step(5, |c| pass(c, t(5), At::Head(HEAD)));
        assert_eq!((head.events, head.end), (vec![(5, HEAD)], (5, MOVED)));
        let not_due = step(6, |c| pass(c, t(5), At::Head(HEAD)));
        assert_eq!(not_due.end, (5, START));
    }

    /// Two jobs take turns between their polls: each comes back to its own `pc` and registers,
    /// and finds the time the other one let pass.
    #[test]
    fn a_job_switch_between_polls() {
        const OTHER: u32 = 0x3000;
        for (at, first, second) in [
            (At::Here, [START, START], [OTHER, OTHER]),
            (At::Head(HEAD), [MOVED, MOVED], [OTHER, MOVED]),
        ] {
            let mut c = machine();
            let start = c.cycles;
            let log = Rc::new(RefCell::new(Vec::new()));
            let mut jobs = Executor::new();
            let w = watch(&mut c, 5, quiet, |c| {
                for (reg, pc, steps) in [(1, START, [5, 1]), (2, OTHER, [3, 1])] {
                    let log = log.clone();
                    jobs.spawn(c, 0, None, |mut cx| async move {
                        let c = cx.cpu();
                        c.pc = pc;
                        c.g[16][0] = reg;
                        pass(c, t(steps[0]), at);
                        cx.yield_now().await;
                        let c = cx.cpu();
                        log.borrow_mut().push((c.g[16][0], c.cycles - start, c.pc));
                        pass(c, t(steps[1]), at);
                        log.borrow_mut().push((c.g[16][0], c.cycles - start, c.pc));
                    });
                }
                assert_eq!(c.pc, START);
                jobs.poll(c);
            });
            let head = |pc| if at == At::Here { pc } else { HEAD };
            assert_eq!(w.events, [(5, head(START)), (10, head(OTHER))]);
            assert_eq!(
                *log.borrow(),
                [
                    (1, 8, first[0]),
                    (1, 9, first[1]),
                    (2, 9, second[0]),
                    (2, 10, second[1])
                ]
            );
            assert_eq!((jobs.pending(), w.end), (0, (10, START)));
        }
    }

    #[test]
    fn pass_scanline_goes_past_the_event() {
        let w = step(10, |c| pass_scanline(c, At::Here));
        assert_eq!((w.events, w.end), (vec![(LINE, START)], (LINE, START)));
    }

    #[test]
    fn pass_to_event_stops_at_the_event_or_the_scanline() {
        for (every, passed, events) in [
            (0, 1, 1),
            (1, 1, 1),
            (10, 10, 1),
            (LINE, LINE, 1),
            (LINE + 1, LINE, 0),
            (NEVER, LINE, 0),
        ] {
            let w = step(every, |c| pass_to_event(c, At::Here));
            assert_eq!(
                (w.end.0, w.events.len()),
                (passed, events),
                "due in {every}"
            );
            let w = step(every, advance_to_event);
            assert_eq!(
                (w.end, w.events.len()),
                ((passed, START), 0),
                "due in {every}"
            );
        }
    }

    /// In the game, what register-level code charged before a wait is not time: it neither makes
    /// an event due nor counts towards the wait.
    #[test]
    fn a_wait_starts_from_the_time() {
        let steps: [(fn(&mut Cpu), u64, usize); 5] = [
            (|c| pass(c, t(9), At::Here), 9, 0),
            (|c| pass_scanline(c, At::Here), LINE, 1),
            (|c| pass_scanlines(c, 2), 2 * LINE, 3),
            (|c| pass_to_event(c, At::Here), 12_000, 1),
            (advance_to_event, 12_000, 0),
        ];
        for (n, (wait, passed, events)) in steps.into_iter().enumerate() {
            let mut c = machine();
            c.start_clock();
            let w = watch(&mut c, 12_000, quiet, |c| {
                c.cycles += 500_000;
                wait(c);
            });
            assert_eq!((w.end.0, w.events.len()), (passed, events), "step {n}");
            assert_eq!(c.now().cycles(), c.cycles, "step {n}");
        }
    }

    #[test]
    fn an_overdue_event_takes_one_cycle() {
        let mut c = machine();
        c.next_event = c.cycles - 500;
        assert_eq!(time_to_event(&c), Time::CYCLE);
    }

    #[test]
    fn pass_scanlines_stops_at_each_event_and_at_the_end() {
        let w = step(LINE + 7, |c| pass_scanlines(c, 3));
        assert_eq!(
            (w.events, w.end),
            (
                vec![(LINE + 7, START), (2 * LINE + 14, MOVED)],
                (3 * LINE, MOVED)
            )
        );
        let on_the_end = step(2 * LINE, |c| pass_scanlines(c, 2));
        assert_eq!(on_the_end.events, [(2 * LINE, START)]);
        let overdue = step(0, |c| pass_scanlines(c, 1));
        assert_eq!((overdue.events.len(), overdue.end.0), (LINE as usize, LINE));
        let none = step(0, |c| pass_scanlines(c, 0));
        assert_eq!((none.events.len(), none.end), (0, (0, START)));
        // From the clock's first cycle, as a new machine starts.
        let mut c = machine();
        c.cycles = 0;
        let first = watch(&mut c, NEVER, quiet, |c| pass_scanlines(c, 1));
        assert_eq!((first.events.len(), first.end), (0, (LINE, START)));
    }

    /// Every round passes until the bound; the next one halts at the head and takes no time.
    #[test]
    fn wait_round_halts_after_its_bound() {
        let mut rounds = 0;
        let w = watch(&mut machine(), NEVER, quiet, |c| {
            while wait_round(c, &mut rounds, HEAD, "stuck") {}
        });
        let passed = 0x4000 * LINE;
        assert_eq!(rounds, 0x4001);
        assert_eq!(w.halts, [(passed, HEAD, "stuck".into())]);
        assert_eq!((w.events.len(), w.end), (0, (passed, START)));
    }

    #[test]
    fn wait_round_ends_with_the_event_it_waits_for() {
        let w = watch(
            &mut machine(),
            30_000,
            |c, n| c.g[2][0] = (n == 2) as u64,
            |c| {
                let mut rounds = 0;
                while c.g[2][0] == 0 {
                    assert!(wait_round(c, &mut rounds, HEAD, "stuck"));
                }
                assert_eq!(rounds, 4);
            },
        );
        assert_eq!(w.events, [(30_000, HEAD), (60_000, HEAD)]);
        assert_eq!((w.halts.len(), w.end), (0, (60_000, MOVED)));
    }
}
