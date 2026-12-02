//! The shape of a loop thread: `loop { WaitSema(sema); one pass }`. The thread runs as an async
//! job (`exec`, `game::bx::loopjobs`) that waits for the semaphore and runs the pass.

use crate::cpu::Cpu;

#[derive(Clone, Copy)]
pub struct TaskSpec {
    /// The semaphore the loop waits on, read from the thread's argument.
    pub sema: fn(&mut Cpu, u32) -> i32,
    /// One pass, from just after the wait returned. False: the loop is over.
    pub run: fn(&mut Cpu, u32) -> bool,
}
