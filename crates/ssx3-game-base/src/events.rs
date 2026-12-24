//! Event checks in loops: how a replacement with a loop delivers interrupts
//! and thread switches at the same points as the generated code.
//!
//! The machine delivers events (interrupts, VBlank, thread switches) only at
//! `c.event()` calls, which the generated code makes at loop back edges when
//! `c.cycles >= c.next_event`. A replacement makes the same checks with the
//! same `c.pc` and the same cycle count, and copies the shape of its
//! original:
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

/// Is an event due? (`cycles >= next_event`, tested at back edges.) Charges alone also bring a
/// loop here; they are not time, so the machine delivers nothing, drops them, and halts a loop
/// that keeps waiting on them.
#[inline]
pub fn event_due(c: &Cpu) -> bool {
    c.cycles >= c.next_event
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
    use ssx3_ps2::machine::{FRAME_CYCLES, service_events};

    /// The checks hand-written loops use reach the machine's watchdog: time never passes here.
    #[test]
    fn a_loop_that_waits_on_charges_halts_at_its_head() {
        let checks: [fn(&mut Cpu, u32) -> bool; 2] = [back_edge_unwinds, |c, head| {
            if event_due(c) {
                deliver_event_here(c, head);
            }
            ssx3_ps2::mr!(c).kernel.halted.is_some()
        }];
        for (n, check) in checks.into_iter().enumerate() {
            let mut c = crate::difftest::fresh();
            c.hooks.event = service_events;
            c.clock = Some(0);
            c.next_event = FRAME_CYCLES;
            let halts = (0..1_000).any(|_| {
                c.cycles += FRAME_CYCLES;
                check(&mut c, 0x0010_0040)
            });
            assert!(halts, "check {n}");
            let halted = ssx3_ps2::mr!(c).kernel.halted.clone().unwrap();
            assert!(halted.ends_with("at 0x00100040"), "{halted}");
            assert_eq!(c.now(), 0);
        }
    }
}
