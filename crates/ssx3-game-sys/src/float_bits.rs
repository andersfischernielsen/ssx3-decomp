//! The C library's float helpers that work on bits, native: `fabsf`, `finitef`, `floorf`,
//! `isnanf` and `copysignf`.
//!
//! They are IEEE code running on a machine without infinities or NaNs. `isnanf` and `finitef`
//! report exponent 255 as special, though the PS2 computes with it as with any other number.
//! Left out on purpose: cycle charges and the scratch registers (no caller reads anything but the
//! result).

use crate::abi::{ret, set_fret, set_ret};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

const SIGN: u32 = 0x8000_0000;
/// Exponent 255 with no fraction: IEEE infinity.
const INFINITY: u32 = 0x7f80_0000;
const FRACTION: u32 = 0x007f_ffff;
/// The bit above the fraction.
const UNIT: u32 = 0x0080_0000;
const FRACTION_BITS: i32 = 23;
const EXPONENT_BIAS: i32 = 0x7f;
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);

/// `float fabsf(float x)` (0x40f8a0).
fn fabs(x: FpuF32) -> FpuF32 {
    FpuF32(x.0 & !SIGN)
}

/// `int finitef(float x)` (0x40f8c0).
fn is_finite(x: FpuF32) -> bool {
    x.0 & !SIGN < INFINITY
}

/// `int isnanf(float x)` (0x40f9d0).
fn is_nan(x: FpuF32) -> bool {
    x.0 & !SIGN > INFINITY
}

/// `float copysignf(float x, float y)` (0x40fb58).
fn copy_sign(x: FpuF32, y: FpuF32) -> FpuF32 {
    FpuF32(x.0 & !SIGN | y.0 & SIGN)
}

/// `float floorf(float x)` (0x40f8e8). The original also tests `x + 1e30 > 0`, to raise a flag the
/// PS2 does not have. It does so only where `|x| < 2^23`, so the test always holds.
pub fn floor(x: FpuF32) -> FpuF32 {
    let exponent = (x.0 >> FRACTION_BITS & 0xff) as i32 - EXPONENT_BIAS;
    let negative = x.0 & SIGN != 0;
    if exponent >= FRACTION_BITS {
        return if x.0 & INFINITY == INFINITY { x + x } else { x };
    }
    if exponent < 0 {
        return match (negative, x.0 & !SIGN) {
            (false, _) => FpuF32::ZERO,
            (true, 0) => x,
            (true, _) => MINUS_ONE,
        };
    }
    let below_point = FRACTION >> exponent;
    if x.0 & below_point == 0 {
        return x;
    }
    let raised = if negative {
        x.0 + (UNIT >> exponent)
    } else {
        x.0
    };
    FpuF32(raised & !below_point)
}

fn a_fabsf(c: &mut Cpu) {
    adapt(c, e_fabsf)
}

fn e_fabsf(c: &mut Cpu, a: &Args) -> Done {
    let v = fabs(a.f(0));
    set_fret(c, v);
    Ok(Out::VOID)
}

fn a_finitef(c: &mut Cpu) {
    adapt(c, e_finitef)
}

fn e_finitef(c: &mut Cpu, a: &Args) -> Done {
    let v = is_finite(a.f(0));
    set_ret(c, v as u32);
    Ok(Out::VOID)
}

fn a_floorf(c: &mut Cpu) {
    adapt(c, e_floorf)
}

fn e_floorf(c: &mut Cpu, a: &Args) -> Done {
    let v = floor(a.f(0));
    set_fret(c, v);
    Ok(Out::VOID)
}

fn a_isnanf(c: &mut Cpu) {
    adapt(c, e_isnanf)
}

fn e_isnanf(c: &mut Cpu, a: &Args) -> Done {
    let v = is_nan(a.f(0));
    set_ret(c, v as u32);
    Ok(Out::VOID)
}

fn a_copysignf(c: &mut Cpu) {
    adapt(c, e_copysignf)
}

fn e_copysignf(c: &mut Cpu, a: &Args) -> Done {
    let v = copy_sign(a.f(0), a.f(1));
    set_fret(c, v);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// fabsf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fabsf(c: &mut Cpu, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040f8a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fabsf)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(AT, [0, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = fabs(ssx3_game_base::ps2f::FpuF32(f0));
        set_fret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// copysignf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_copysignf(c: &mut Cpu, f0: u32, f1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040fb58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_copysignf)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [0, 0, 0, 0, 0, 0, 0, 0], [f0, f1, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = copy_sign(
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        set_fret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0040_f8a0, a_fabsf, "fabsf"),
    (0x0040_f8c0, a_finitef, "finitef"),
    (0x0040_f8e8, a_floorf, "floorf"),
    (0x0040_f9d0, a_isnanf, "isnanf"),
    (0x0040_fb58, a_copysignf, "copysignf"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, kernel_map};
    use crate::difftest::{DATA, Rng, fresh};
    use ssx3_ee_rt::cpu::reg::V0;

    const MAGIC: u64 = 0x5e0a_4c07;
    const RESULT: u32 = DATA + 0x1_1000;

    /// What a function answers with.
    #[derive(Clone, Copy)]
    enum Answer {
        Float,
        Word,
    }

    const CASES: [(GuestFn, GuestFn, Answer); 5] = [
        (
            ssx3_game_base::difftest::fakes::deleted_body,
            a_fabsf,
            Answer::Float,
        ),
        (
            ssx3_game_base::difftest::fakes::deleted_body,
            a_finitef,
            Answer::Word,
        ),
        (
            ssx3_game_base::difftest::fakes::deleted_body,
            a_floorf,
            Answer::Float,
        ),
        (
            ssx3_game_base::difftest::fakes::deleted_body,
            a_isnanf,
            Answer::Word,
        ),
        (
            ssx3_game_base::difftest::fakes::deleted_body,
            a_copysignf,
            Answer::Float,
        ),
    ];

    /// Every function over every exponent and sign with each single fraction bit, the fractions
    /// next to it, all ones and none, small whole numbers and halves, and random bits. Each
    /// function's answers are its recorded outcome.
    #[test]
    fn every_exponent_matches_the_original() {
        let mut inputs = vec![];
        for high in 0..0x200u32 {
            inputs.extend([0, FRACTION, FRACTION - 1].map(|m| high << 23 | m));
            for bit in 0..23 {
                let m = 1u32 << bit;
                inputs
                    .extend([m, m - 1, FRACTION ^ m, FRACTION & !(m - 1)].map(|m| high << 23 | m));
            }
        }
        for k in -300..300 {
            inputs.extend([k as f32, k as f32 + 0.5].map(f32::to_bits));
        }
        let mut r = Rng(0x9e37_79b9_0000_4c07);
        for _ in 0..50_000 {
            inputs.extend([r.next_u32(), r.f32(1000.0)]);
        }
        let mut c = fresh();
        for (n, (_, typed, answer)) in CASES.into_iter().enumerate() {
            let mut digest = crate::difftest::vectors::Digest::default();
            for (i, &x) in inputs.iter().enumerate() {
                let y = inputs[(i * 7 + 3) % inputs.len()];
                c.f[0] = 0x1234_5678;
                c.g[V0][0] = 0x1234_5678_9abc_def0;
                c.f[12] = x;
                c.f[13] = y;
                typed(&mut c);
                digest.u64(match answer {
                    Answer::Float => c.f[0] as u64,
                    Answer::Word => c.g[V0][0],
                });
            }
            crate::difftest::vectors::check_outcome(n as u32, &digest);
        }
    }

    fn keep_results(c: &mut Cpu, side: usize) {
        for (i, (original, typed, answer)) in CASES.into_iter().enumerate() {
            let x = c.f[12];
            [original, typed][side](c);
            let v = match answer {
                Answer::Float => c.f[0] as u64,
                Answer::Word => c.g[V0][0],
            };
            let pc = c.pc;
            c.bus.write64(RESULT + 16 * i as u32, v);
            c.bus.write32(RESULT + 16 * i as u32 + 8, pc);
            // `floorf` leaves its result in `f12`.
            c.f[12] = x;
        }
    }

    /// No call, no store, and a return to the caller.
    #[test]
    fn all_are_leaves() {
        fakes::boundary_mapped(
            |c| keep_results(c, 1),
            100,
            &|c, seed| {
                c.pc = 0x0040_f8a0;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            kernel_map,
            &[],
        );
    }
}
