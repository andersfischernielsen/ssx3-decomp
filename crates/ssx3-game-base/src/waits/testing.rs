//! Watching a loop that lets time pass: which events it delivers, when and at which `pc`, and
//! where it halts.

use ssx3_ee_rt::Cpu;
use std::cell::RefCell;

/// One scanline, written out so that a test does not repeat the code it checks.
pub const LINE: u64 = 18_707;
/// `every` for a wait nothing interrupts.
pub const NEVER: u64 = u64::MAX;
/// Where a watched event leaves `pc`, so that a test sees whether the wait puts it back.
pub const MOVED: u32 = 0x000b_ad00;

/// What a watched wait did. Times are cycles since it began.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Watch {
    /// The time and `pc` of each event.
    pub events: Vec<(u64, u32)>,
    /// The time, address and message of each halt.
    pub halts: Vec<(u64, u32, String)>,
    /// The time and `pc` at the end.
    pub end: (u64, u32),
}

struct Script {
    start: u64,
    every: u64,
    on_event: fn(&mut Cpu, usize),
    seen: Watch,
}

thread_local! {
    static SCRIPT: RefCell<Option<Script>> = const { RefCell::new(None) };
}

fn event(c: &mut Cpu) -> bool {
    let (on_event, n) = SCRIPT.with_borrow_mut(|s| {
        let s = s.as_mut().expect("an event outside `watch`");
        s.seen.events.push((c.cycles - s.start, c.pc));
        c.next_event = c.cycles.saturating_add(s.every);
        (s.on_event, s.seen.events.len())
    });
    on_event(c, n);
    c.pc = MOVED;
    false
}

fn fatal(c: &mut Cpu, pc: u32, what: &str) {
    SCRIPT.with_borrow_mut(|s| {
        let s = s.as_mut().expect("a halt outside `watch`");
        s.seen.halts.push((c.cycles - s.start, pc, what.into()));
    });
}

/// Run `wait` with an event due `every` cycles after the start and after each event.
/// `on_event(c, n)` is what the `n`th event (from 1) does to the machine.
pub fn watch(
    c: &mut Cpu,
    every: u64,
    on_event: fn(&mut Cpu, usize),
    wait: impl FnOnce(&mut Cpu),
) -> Watch {
    let start = c.cycles;
    let hooks = (c.hooks.event, c.hooks.fatal);
    (c.hooks.event, c.hooks.fatal) = (event, fatal);
    c.next_event = start.saturating_add(every);
    SCRIPT.set(Some(Script {
        start,
        every,
        on_event,
        seen: Watch::default(),
    }));
    wait(c);
    let mut seen = SCRIPT.take().expect("the script").seen;
    (c.hooks.event, c.hooks.fatal) = hooks;
    seen.end = (c.cycles - start, c.pc);
    seen
}
