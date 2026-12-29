//! The C library's float helpers that work on bits, native: `fabsf`, `finitef`, `floorf`,
//! `isnanf` and `copysignf`.
//!
//! They are IEEE code running on a machine without infinities or NaNs. `isnanf` and `finitef`
//! report exponent 255 as special, though the PS2 computes with it as with any other number.
//! Left out on purpose: cycle charges and the scratch registers (no caller reads anything but the
//! result).

use crate::abi::{farg, ret, set_fret, set_ret};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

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
    let v = fabs(farg(c, 0));
    set_fret(c, v);
    ret(c);
}

fn a_finitef(c: &mut Cpu) {
    let v = is_finite(farg(c, 0));
    set_ret(c, v as u32);
    ret(c);
}

fn a_floorf(c: &mut Cpu) {
    let v = floor(farg(c, 0));
    set_fret(c, v);
    ret(c);
}

fn a_isnanf(c: &mut Cpu) {
    let v = is_nan(farg(c, 0));
    set_ret(c, v as u32);
    ret(c);
}

fn a_copysignf(c: &mut Cpu) {
    let v = copy_sign(farg(c, 0), farg(c, 1));
    set_fret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, register adapter, name).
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
    use ssx3_ee::s15;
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
        (s15::f_0040f8a0__generated, a_fabsf, Answer::Float),
        (s15::f_0040f8c0__generated, a_finitef, Answer::Word),
        (s15::f_0040f8e8__generated, a_floorf, Answer::Float),
        (s15::f_0040f9d0__generated, a_isnanf, Answer::Word),
        (s15::f_0040fb58__generated, a_copysignf, Answer::Float),
    ];

    /// Every function over every exponent and sign with each single fraction bit, the fractions
    /// next to it, all ones and none, small whole numbers and halves, and random bits. In a
    /// replay each function's answers are its recorded outcome.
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
        let mut machines = [fresh(), fresh()];
        let replay = crate::difftest::vectors::replay();
        for (n, (original, typed, answer)) in CASES.into_iter().enumerate() {
            let mut digest = crate::difftest::vectors::Digest::default();
            for (i, &x) in inputs.iter().enumerate() {
                let y = inputs[(i * 7 + 3) % inputs.len()];
                let mut answer_of = |side: usize| {
                    let c = &mut machines[side];
                    c.f[0] = 0x1234_5678;
                    c.g[V0][0] = 0x1234_5678_9abc_def0;
                    c.f[12] = x;
                    c.f[13] = y;
                    [original, typed][side](c);
                    match answer {
                        Answer::Float => c.f[0] as u64,
                        Answer::Word => c.g[V0][0],
                    }
                };
                let b = answer_of(1);
                if replay {
                    digest.u64(b);
                } else {
                    let a = answer_of(0);
                    assert_eq!(a, b, "case {n}: f({x:#010x}, {y:#010x})");
                }
            }
            if replay {
                crate::difftest::vectors::check_outcome(n as u32, &digest);
            }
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
            |c| keep_results(c, 0),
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
