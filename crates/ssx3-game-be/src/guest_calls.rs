//! Calls from typed bodies to functions that take whole 64-bit registers, and the frame around them.

use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};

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

/// Run `f` with the guest stack lowered by `size`. An unwind leaves `sp` lowered, as compiled code
/// does.
pub(crate) fn in_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu) -> R<T>) -> R<T> {
    let sp = c.g[SP][0];
    c.g[SP][0] = sx((sp as u32).wrapping_sub(size));
    let value = f(c)?;
    c.g[SP][0] = sp;
    Ok(value)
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
