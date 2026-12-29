//! Calls from typed bodies to functions that take whole 64-bit registers.

use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;

pub(crate) type R<T> = Result<T, Unwound>;

/// Call `target` with `registers` set and every other register as it is; its whole `v0`.
///
/// A callee without a result leaves `v0` alone, and the caller then answers what was in it. So the
/// last call of a body also sets the `v0` and `v1` that the compiled code has there.
pub(crate) fn call(c: &mut Cpu, target: u32, registers: &[(usize, u64)]) -> R<u64> {
    for &(r, v) in registers {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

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
