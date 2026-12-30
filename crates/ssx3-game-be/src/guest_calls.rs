//! Calls from typed bodies to functions that take whole 64-bit registers, and the return to the
//! caller.

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_game_base::icall::{Args, icall};

pub(crate) type R<T> = Result<T, Unwound>;

/// Call `target` with `registers` set and every other register as it is; its whole `v0`.
///
/// A callee without a result leaves `v0` alone, and the caller then answers what was in it. So the
/// last call of a body also sets the `v0` and `v1` that the compiled code has there.
///
/// The argument registers (a0..a3, t0..t3) become the call's lanes; any other register given
/// (`v0`, `v1`, ...) is written as it is before the call.
pub(crate) fn call(c: &mut Cpu, target: u32, registers: &[(usize, u64)]) -> R<u64> {
    let mut args = Args::new();
    for &(r, v) in registers {
        match ARG_REGS.iter().position(|&a| a == r) {
            Some(lane) => args = args.int(lane, v),
            None => c.g[r][0] = v,
        }
    }
    Ok(icall(c, target, &args)?.v0)
}

/// The integer argument registers in lane order.
const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

/// Run `body` and return its value to the caller as the whole `v0`. An unwind leaves everything as
/// it is.
pub(crate) fn answer(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> R<u64>) {
    let ra = c.g[RA][0];
    if let Ok(value) = body(c) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `sp` as the tests' journals record it: anywhere in the stack window below the fixture's `sp`,
/// or at it, is one token (the original opens its frame there; the typed bodies keep nothing on
/// the guest stack, #408).
#[cfg(test)]
pub(crate) fn stack_token(sp: u64) -> u64 {
    use crate::difftest::SP as STACK;
    if (STACK - 0x4000..=STACK).contains(&(sp as u32)) {
        STACK as u64
    } else {
        sp
    }
}
