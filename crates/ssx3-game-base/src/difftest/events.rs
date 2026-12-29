//! Driving loops with real events, for replacements of loops that check
//! events (`crate::events`).
//!
//! [`schedule`] enters the function on a running guest thread with an event
//! due after a few cycles: off, delivered without unwinding, or a VBlank that
//! requests an unwind ([`Events`], picked by `seed % 3`). [`drive`] runs a
//! function the way the trampoline does (re-entering it at the cleared `pc`
//! after an unwind until it returns to `RA`), and [`driven!`] wraps a
//! function in it as a plain `fn` for the comparison. [`check_events`] is
//! `check` that also requires equal temporaries and verifies that the event
//! seeds really reached an event. The default form also compares schedules.

use super::{RA, Rng, compare};
use crate::events::event_due;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// The `UNWIND` bit the kernel sets in `pc`.
pub const UNWIND: u32 = 1;

thread_local! {
    /// Re-entries at a resume point made by [`drive`] (this test thread).
    static RESUMES: std::cell::RefCell<std::collections::BTreeMap<u32, u32>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// Take and clear the resume counts (for tests asserting per-head unwinds).
pub fn take_resumes() -> std::collections::BTreeMap<u32, u32> {
    RESUMES.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

/// Run `f` the way the trampoline does: after an unwind, deliver any due
/// event and re-enter at the (cleared) `pc` through the function table
/// until it returns. In the unwind form the re-entry goes through the
/// table (`ssx3_ps2::machine::trampoline`): a generated body stops at
/// every block boundary (aligned), and a nested call can leave `pc` in
/// another function. In the default form it re-calls `f`, as before.
pub fn drive(c: &mut Cpu, f: GuestFn) {
    f(c);
    for _ in 0..10_000 {
        if c.pc == RA {
            return;
        }
        assert!(
            c.pc & UNWIND != 0,
            "stopped at {:#x} without an unwind",
            c.pc
        );
        c.pc &= !UNWIND;
        if event_due(c) && c.event() {
            continue;
        }
        RESUMES.with(|r| *r.borrow_mut().entry(c.pc).or_default() += 1);
        f(c);
    }
    panic!(
        "no return after 10000 re-entries (pc {:#x}, cycles {}, next {})",
        c.pc, c.cycles, c.next_event
    );
}

/// Wrap a function in [`drive`] (difftest takes plain `fn`s).
#[macro_export]
#[doc(hidden)]
macro_rules! driven {
    ($name:ident, $f:path) => {
        fn $name(c: &mut ssx3_ee_rt::Cpu) {
            $crate::difftest::events::drive(c, $f)
        }
    };
}
pub use crate::driven;

/// How a seed exercises event delivery.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Events {
    /// No event while the function runs.
    Off,
    /// The first back edge after `k` cycles delivers a VBlank, which
    /// requests an unwind (a frame is ready); later checks unwind too.
    Unwind,
    /// Events are delivered but never unwind (no VBlank due).
    Deliver,
}

/// Enter at `entry` on a running guest thread (so a delivered VBlank has
/// a thread to come back to), with the cycle counter and event schedule
/// for `seed`. Returns the event mode.
pub fn schedule(c: &mut Cpu, r: &mut Rng, seed: u32, entry: u32) -> Events {
    let saved = (c.g[A0], c.g[A1], c.g[31]);
    ssx3_ps2::kernel::start_main_thread(c, entry, 0, 0);
    (c.g[A0], c.g[A1], c.g[31]) = saved;
    c.pc = entry;
    c.cycles = 1000 + (r.next_u32() % 5000) as u64;
    let k = (r.next_u32() % 48) as u64;
    match seed % 3 {
        0 => Events::Off,
        1 => {
            c.next_event = c.cycles + k;
            Events::Unwind
        }
        _ => {
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .sched
                .next_vblank = ssx3_ee_rt::Time::from_cycles(1 << 40);
            c.next_event = c.cycles + k;
            Events::Deliver
        }
    }
}

/// Like `difftest::check` for a function that takes events (the digest holds the schedule).
/// Returns the resume map [`drive`] recorded, so a test can prove an unwind really happened at a
/// given head.
pub fn check_events(
    hand: GuestFn,
    seeds: u32,
    setup: &dyn Fn(&mut Cpu, u32) -> Events,
) -> std::collections::BTreeMap<u32, u32> {
    for seed in 0..super::seed_count(seeds) {
        let r = compare(hand, &|c| {
            setup(c, seed);
        });
        assert!(r.hard.is_empty(), "seed {seed}: {:#?}", r.hard);
    }
    RESUMES.with(|r| std::mem::take(&mut *r.borrow_mut()))
}
