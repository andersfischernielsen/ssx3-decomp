//! Event checks in loops: how a replacement with a loop delivers interrupts
//! and thread switches at the same points as the generated code.
//!
//! The machine delivers events (interrupts, VBlank, thread switches) only at
//! `c.event()` calls, which the generated code makes at loop back edges when
//! `c.cycles >= c.next_event`. A replacement makes the same checks with the
//! same `c.pc` at the time ([`Cpu::now`]: what it charges is not time), and
//! copies the shape of its original:
//!
//! - **Structured loops** (`'l_…: loop` in the generated code): at a back
//!   edge, `if event_due(c) { deliver_event(c, head); }`. The result of
//!   `event()` is ignored (a requested unwind is only honoured by a later
//!   check elsewhere) and the function cannot be entered in the middle.
//! - **Dispatcher loops** (`match pc`): the same check, but an unwind request
//!   makes the function return at once with `pc` still at the loop head
//!   ([`back_edge_unwinds`]). The trampoline later re-enters the function
//!   *at that head*, so the replacement must accept those resume addresses
//!   as entry points (`match c.pc { ENTRY => .., HEAD => .., pc =>
//!   c.jump_out(..) }`) and pick up its loop state from the registers. A
//!   convenient structure is one function per stage returning
//!   [`Resume<S>`], driven by a loop in the entry function.
//!
//! Either way the registers are the interface: before an event is delivered
//! every register the loop has changed holds the value the original would
//! have there (a handler or a thread switch saves the context), and after a
//! non-unwinding event the loop state is reloaded from the registers, as the
//! generated code reads them.
//!
//! Tests deliver real events mid-loop and drive re-entry with
//! `difftest::events`.

use ssx3_ee_rt::Cpu;

/// Is an event due? (`now >= next_event`, tested at back edges.) Charges do not count: they are
/// not time ([`Cpu::event_due`]).
#[inline]
pub fn event_due(c: &Cpu) -> bool {
    c.event_due()
}

/// Deliver an event with `pc` at the loop head `head`; true when the thread
/// must unwind. Callers spill their loop registers first and reload them
/// afterwards.
#[inline]
pub fn deliver_event(c: &mut Cpu, head: u32) -> bool {
    c.pc = head;
    c.event()
}

/// An event check whose caller carries on afterwards (structured loops,
/// the syscall wrappers' final check): the result of `event()` is ignored.
/// In the unwind form a thread switch there would leave the caller running
/// on the next thread's registers, so the machine keeps it (and a finished
/// frame) for the next check, which unwinds properly.
#[inline]
pub fn deliver_event_here(c: &mut Cpu, head: u32) {
    c.pc = head;
    c.event();
}

/// Deliver a due event at a back edge of a dispatcher-shaped loop (the
/// caller has spilled its registers). True when the function must return
/// now; it is re-entered at `head` later.
#[inline]
pub fn back_edge_unwinds(c: &mut Cpu, head: u32) -> bool {
    event_due(c) && deliver_event(c, head)
}

/// Where a resumable (dispatcher-shaped) function continues after a stage:
/// another stage of the original, or out.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Resume<S> {
    /// Continue with stage `S`.
    Go(S),
    /// Returned to the caller.
    Done,
    /// An event asked the thread to unwind; `pc` is the loop head to resume at.
    Unwind,
}

/// `Resume` for a stage that ended in an unwinding call.
impl<S> From<crate::call::Unwound> for Resume<S> {
    fn from(_: crate::call::Unwound) -> Self {
        Resume::Unwind
    }
}

#[cfg(all(test, feature = "difftest"))]
mod tests {
    use super::*;
    use ssx3_ee_rt::Time;
    use ssx3_ps2::machine::{VSYNC, service_events};

    /// Charges are not time: in the game they never make an event due for the checks hand-written
    /// loops use, so those deliver nothing until time passes.
    #[test]
    fn charges_do_not_make_an_event_due() {
        let mut c = crate::difftest::fresh();
        c.hooks.event = service_events;
        c.clock = Some(Time::ZERO);
        c.next_event = VSYNC.cycles();
        for _ in 0..1_000 {
            c.cycles += VSYNC.cycles();
            assert!(!back_edge_unwinds(&mut c, 0x0010_0040));
            assert!(!event_due(&c));
        }
        assert!(ssx3_ps2::mr!(c).kernel.halted.is_none());
        assert_eq!(c.now(), Time::ZERO);
        c.pass(VSYNC);
        assert!(event_due(&c));
    }

    /// Without a clock (unit tests, `SSX3_CHARGES`) charges are the time.
    #[test]
    fn charges_are_time_without_a_clock() {
        let mut c = crate::difftest::fresh();
        c.clock = None;
        c.next_event = c.cycles + 10;
        c.cycles += 9;
        assert!(!event_due(&c));
        c.cycles += 1;
        assert!(event_due(&c));
    }
}
