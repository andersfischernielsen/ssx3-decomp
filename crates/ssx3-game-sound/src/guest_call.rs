//! Calls from typed code into guest functions, with whole registers and the original's stack.

use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::Cpu;

/// Call `target` with whole 64-bit arguments in `a0..a3`, then `t0..t3`, and return its whole
/// `v0`. As with [`gcall`](crate::call::gcall), `a0..a3` are zero where `args` ends, and
/// `t0..t3` keep what they hold, so a register the game passes on untouched stays untouched.
/// `v0` is not set either: a caller whose callee may leave it alone sets it first.
pub(crate) fn call_words(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, reg) in REGS.into_iter().enumerate() {
        match args.get(i) {
            Some(&v) => c.g[reg][0] = v,
            None if i < 4 => c.g[reg][0] = 0,
            None => {}
        }
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with `sp` lowered by the function's frame size. `sp` comes back when `f` returns; an
/// unwind leaves it lowered.
pub(crate) fn with_stack<T>(
    c: &mut Cpu,
    size: u32,
    f: impl FnOnce(&mut Cpu) -> Result<T, Unwound>,
) -> Result<T, Unwound> {
    let stack = c.g[SP][0];
    c.g[SP][0] = sx((stack as u32).wrapping_sub(size));
    let r = f(c)?;
    c.g[SP][0] = stack;
    Ok(r)
}
