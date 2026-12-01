//! Kernel tasks: threads whose whole life is `loop { WaitSema(sema); one pass }`.
//!
//! No context, no stack switch, no thread: `StartThread` of the entry only
//! records the argument, a signal of the semaphore counts a pending pass, and
//! the frame driver runs the pass natively (`docs/plans/single-loop.md`).

use crate::cpu::Cpu;

#[derive(Clone, Copy)]
pub struct TaskSpec {
    /// The semaphore the loop waits on, read from the thread's argument.
    pub sema: fn(&mut Cpu, u32) -> i32,
    /// One pass, from just after the wait returned. False: the task is over
    /// (the thread's exit path was taken).
    pub run: fn(&mut Cpu, u32) -> bool,
}
