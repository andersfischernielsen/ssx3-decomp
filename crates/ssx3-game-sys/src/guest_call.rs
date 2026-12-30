//! Calls from typed code into guest functions, with whole registers.

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::icall::{Args, icall};

/// Call `target` with whole 64-bit arguments in `a0..a3`, then `t0..t3`, and return its whole
/// `v0`. As with [`gcall`](crate::call::gcall), `a0..a3` are zero where `args` ends, and
/// `t0..t3` keep what they hold, so a register the game passes on untouched stays untouched.
/// `v0` is not set either: a caller whose callee may leave it alone sets it first.
pub(crate) fn call_words(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}
