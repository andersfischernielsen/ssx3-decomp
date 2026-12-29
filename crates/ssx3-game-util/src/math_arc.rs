//! The game's arcsine and arctangent, native.
//!
//! Both evaluate one series, [`series`], and differ in how they reduce their argument to it. Every
//! operation is a PS2 float operation in the compiled order: the angles steer the riders, so the
//! last bit matters. An input outside the arcsine's domain does not fault, because the PS2 square
//! root takes the magnitude of its operand.
//!
//! The coefficients are initialised data, not literals, and are read from memory on every call.
//! Left out on purpose: cycle charges and the scratch registers (no caller reads anything but
//! `f0`).

use crate::abi::{farg, ret, set_fret};
use crate::guest::Addr;
use crate::math_sincos::HALF_PI;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// The four series coefficients, lowest power first.
const COEFFICIENTS: Addr = Addr(0x004a_3ee0);
/// `sqrt(1/2)`: beyond it the arcsine goes through `pi/2 - asin(sqrt(1 - x^2))`.
const SQRT_HALF: FpuF32 = FpuF32(0x3f35_04f3);
const ONE: FpuF32 = FpuF32::ONE;

type Coefficients = [FpuF32; 4];

fn coefficients(c: &mut Cpu) -> Coefficients {
    std::array::from_fn(|i| COEFFICIENTS.off(4 * i as u32).read_fpu(c))
}

/// `t*(k0 + t*(k1 + t*(k2 + t*k3)))`: `asin(x) = x + x * series(x^2)`.
fn series(k: &Coefficients, t: FpuF32) -> FpuF32 {
    t * (k[0] + t * (k[1] + t * (k[2] + t * k[3])))
}

/// `sqrt(t) * (series(t) + 1)`: the arcsine of `sqrt(t)`.
fn arc_of_root(k: &Coefficients, t: FpuF32) -> FpuF32 {
    t.sqrt() * (series(k, t) + ONE)
}

/// `float Math_Asin(float x)` (0x31c128).
fn asin(k: &Coefficients, x: FpuF32) -> FpuF32 {
    let square = x * x;
    if x.lt(-SQRT_HALF) {
        arc_of_root(k, ONE - square) + -HALF_PI
    } else if SQRT_HALF.lt(x) {
        HALF_PI - arc_of_root(k, ONE - square)
    } else {
        series(k, square) * x + x
    }
}

/// `float Math_Atan(float x)` (0x31c228): `atan(x) = asin(x / sqrt(1 + x^2))`, through the
/// complement `1 / (1 + x^2)` where `|x| > 1`. Negative zero is not below zero and gives +0.
fn atan(k: &Coefficients, x: FpuF32) -> FpuF32 {
    let square = x * x;
    if x.lt(-ONE) {
        arc_of_root(k, ONE.div(square + ONE)) + -HALF_PI
    } else if ONE.lt(x) {
        HALF_PI - arc_of_root(k, ONE.div(square + ONE))
    } else {
        let angle = arc_of_root(k, square.div(square + ONE));
        if x.lt(FpuF32::ZERO) { -angle } else { angle }
    }
}

fn a_asin(c: &mut Cpu) {
    let k = coefficients(c);
    let angle = asin(&k, farg(c, 0));
    set_fret(c, angle);
    ret(c);
}

fn a_atan(c: &mut Cpu) {
    let k = coefficients(c);
    let angle = atan(&k, farg(c, 0));
    set_fret(c, angle);
    ret(c);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_c128, a_asin, "Math_Asin"),
    (0x0031_c228, a_atan, "Math_Atan"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, kernel_map};
    use crate::difftest::{DATA, Rng, elf_image, fresh};

    const SEEDS: u32 = 200;
    const MAGIC: u64 = 0x5e0a_4c01;
    /// Where the boundary wrappers store the result.
    const RESULT: u32 = DATA + 0x1_1000;
    /// Coefficients unlike the game's, so that a hard-coded or swapped one shows.
    const OTHER_COEFFICIENTS: [u32; 4] = [0x3f40_0000, 0xbe99_999a, 0x3f8c_cccd, 0xbf19_999a];
    /// In place of the game's coefficients (the synthetic image has hash words there): the
    /// arcsine's Taylor terms `1/6, 3/40, 15/336, 105/3456`, so the angles are real ones.
    const SERIES_COEFFICIENTS: [u32; 4] = [0x3e2a_aaab, 0x3d99_999a, 0x3d36_db6e, 0x3cf8_e38e];

    /// The old bodies' `.lit4` constants (at `gp - 0x2e60`): the switch points and the
    /// quarter turns the typed code hardcodes.
    fn put_lit4(c: &mut Cpu) {
        crate::difftest::put_words(
            c,
            0x004a_0290,
            &[
                (-SQRT_HALF).0,
                (-HALF_PI).0,
                SQRT_HALF.0,
                HALF_PI.0,
                (-HALF_PI).0,
                HALF_PI.0,
            ],
        );
    }

    /// Inputs whose results one recorded outcome covers (a replay has no original to compare
    /// with: it checks the typed results, folded per this many inputs, against the recording).
    const PER_OUTCOME: usize = 4096;

    /// Both functions against their originals over every exponent and both signs with edge
    /// mantissas, every neighbour of a switch point, and random bits. Without the oracle
    /// (replay, record) the typed side runs alone and its results are the outcome.
    fn sweep(original: GuestFn, typed: GuestFn) {
        use crate::difftest::vectors::{self, Digest, check_outcome};
        const MANTISSAS: [u32; 7] = [0, 1, 2, 0x3f_ffff, 0x40_0000, 0x7f_fffe, 0x7f_ffff];
        const SWITCHES: [u32; 5] = [0, 0x3f35_04f3, 0x3f80_0000, 0x3fc9_0fdb, 0x7f80_0000];
        let mut inputs = vec![];
        for high in 0..0x200u32 {
            inputs.extend(MANTISSAS.map(|m| high << 23 | m));
        }
        for at in SWITCHES {
            for near in 0..17u32 {
                let x = at.wrapping_add(near).wrapping_sub(8);
                inputs.extend([x, x ^ 0x8000_0000]);
            }
        }
        let mut r = Rng(0x9e37_79b9_0000_4c01);
        for _ in 0..20_000 {
            inputs.extend([r.next_u32(), r.f32(1.0), r.f32(4.0)]);
        }
        let mut machines = [fresh(), fresh()];
        for c in &mut machines {
            elf_image(c);
            put_lit4(c);
            crate::difftest::put_words(c, COEFFICIENTS.0, &SERIES_COEFFICIENTS);
            c.g[28][0] = crate::difftest::GAME_GP as u64;
        }
        let alone = vectors::replay();
        let run = |c: &mut Cpu, f: GuestFn, x: u32| {
            c.f[0] = 0x1234_5678;
            c.f[12] = x;
            f(c);
            c.f[0]
        };
        let mut outcome = 0;
        for replaced in [false, true] {
            if replaced {
                for c in &mut machines {
                    crate::difftest::put_words(c, COEFFICIENTS.0, &OTHER_COEFFICIENTS);
                }
            }
            for chunk in inputs.chunks(PER_OUTCOME) {
                let mut d = Digest::default();
                for &x in chunk {
                    let b = run(&mut *machines[1], typed, x);
                    if !alone {
                        let a = run(&mut *machines[0], original, x);
                        assert_eq!(a, b, "f({x:#010x}) with other coefficients: {replaced}");
                    }
                    d.u64(b as u64);
                }
                check_outcome(outcome, &d);
                outcome += 1;
            }
        }
    }

    #[test]
    fn asin_matches_the_original_on_every_exponent() {
        sweep(ssx3_ee::s10::f_0031c128__generated, a_asin);
    }

    #[test]
    fn atan_matches_the_original_on_every_exponent() {
        sweep(ssx3_ee::s10::f_0031c228__generated, a_atan);
    }

    fn boundary(entry: u32, original: GuestFn, typed: GuestFn) {
        fakes::boundary_mapped(
            original,
            typed,
            SEEDS,
            &|c, seed| {
                c.pc = entry;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                elf_image(c);
                put_lit4(c);
                crate::difftest::put_words(c, COEFFICIENTS.0, &OTHER_COEFFICIENTS);
                c.f[12] = r.edge_f32();
            },
            kernel_map,
            &[],
        );
    }

    fn keep_result(c: &mut Cpu, f: GuestFn) {
        f(c);
        let (result, pc) = (c.f[0], c.pc);
        c.bus.write32(RESULT, result);
        c.bus.write32(RESULT + 4, pc);
    }

    /// No call, no store, and a return to the caller.
    #[test]
    fn both_are_leaves() {
        boundary(
            0x0031_c128,
            |c| keep_result(c, ssx3_ee::s10::f_0031c128__generated),
            |c| keep_result(c, a_asin),
        );
        boundary(
            0x0031_c228,
            |c| keep_result(c, ssx3_ee::s10::f_0031c228__generated),
            |c| keep_result(c, a_atan),
        );
    }
}
