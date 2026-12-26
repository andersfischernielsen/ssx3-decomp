//! Calls from typed code into guest functions, with whole registers and the original's stack.

use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

/// Stops the game with a message where the port does not know what the game would do.
pub(crate) fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, what);
    Unwound
}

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

/// Call a method of the object whose address is the first of `args`. Its entry in the table of
/// methods, at `entry`, is a halfword to add to that address, and the function.
pub(crate) fn call_method<const N: usize>(
    c: &mut Cpu,
    entry: u32,
    mut args: [u64; N],
) -> Result<u64, Unwound> {
    let offset = c.lh(entry) as u32;
    let function = c.lw(entry.wrapping_add(4)) as u32;
    args[0] = sx((args[0] as u32).wrapping_add(offset));
    call_words(c, function, &args)
}

/// Store what `sprintf` makes of the format at `format` and `args` at `to`, with its NUL.
pub(crate) fn put_text(c: &mut Cpu, to: u32, format: u32, args: &[Arg]) {
    let text = sprintf_guest_format(c, format, args);
    put_bytes(c, to, &text);
}

/// Store `text` at `to`, with a NUL.
pub(crate) fn put_bytes(c: &mut Cpu, to: u32, text: &[u8]) {
    for (i, &byte) in (0..).zip(text.iter().chain(&[0])) {
        c.sb(to.wrapping_add(i), byte.into());
    }
}

/// The text at `at` without its NUL, or its first `longest` bytes.
pub(crate) fn text_at(c: &mut Cpu, at: u32, longest: usize) -> Vec<u8> {
    let bytes = (0..longest as u32).map(|i| c.lbu(at.wrapping_add(i)) as u8);
    bytes.take_while(|&byte| byte != 0).collect()
}

/// The word at `offset` from `gp`, as `lw` loads it.
pub(crate) fn gp_word(c: &mut Cpu, offset: u32) -> u64 {
    c.lw((c.g[GP][0] as u32).wrapping_add(offset))
}

/// The event check of the game's loop at `head`. The caller goes on afterwards, also where the
/// game would stop and resume at `head`: the frame driver never asks for that.
pub(crate) fn loop_head(c: &mut Cpu, head: u32) {
    if event_due(c) {
        deliver_event_here(c, head);
    }
}

/// Return from an adapter to the caller at `ra`.
pub(crate) fn return_to(c: &mut Cpu, ra: u64) {
    c.g[RA][0] = ra;
    c.pc = ra as u32;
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
