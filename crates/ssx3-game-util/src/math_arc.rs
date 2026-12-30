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

use crate::abi::{ret, set_fret};
use crate::guest::Addr;
use crate::math_sincos::HALF_PI;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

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
    adapt(c, e_asin)
}

fn e_asin(c: &mut Cpu, a: &Args) -> Done {
    let k = coefficients(c);
    let angle = asin(&k, a.f(0));
    set_fret(c, angle);
    Ok(Out::VOID)
}

fn a_atan(c: &mut Cpu) {
    adapt(c, e_atan)
}

fn e_atan(c: &mut Cpu, a: &Args) -> Done {
    let k = coefficients(c);
    let angle = atan(&k, a.f(0));
    set_fret(c, angle);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// Math_Asin called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_asin(c: &mut Cpu, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031c128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_asin)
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
        let k = coefficients(c);
        let angle = asin(&k, ssx3_game_base::ps2f::FpuF32(f0));
        set_fret(c, angle);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Math_Atan called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_atan(c: &mut Cpu, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031c228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_atan)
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
        let k = coefficients(c);
        let angle = atan(&k, ssx3_game_base::ps2f::FpuF32(f0));
        set_fret(c, angle);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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

    /// Inputs whose results one recorded outcome covers (the typed results, folded per this many
    /// inputs, are checked against the recording).
    const PER_OUTCOME: usize = 4096;

    /// Both functions over every exponent and both signs with edge mantissas, every neighbour of
    /// a switch point, and random bits: their results are the outcome.
    fn sweep(typed: GuestFn) {
        use crate::difftest::vectors::{Digest, check_outcome};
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
        let mut c = fresh();
        elf_image(&mut c);
        put_lit4(&mut c);
        crate::difftest::put_words(&mut c, COEFFICIENTS.0, &SERIES_COEFFICIENTS);
        c.g[28][0] = crate::difftest::GAME_GP as u64;
        let run = |c: &mut Cpu, f: GuestFn, x: u32| {
            c.f[0] = 0x1234_5678;
            c.f[12] = x;
            f(c);
            c.f[0]
        };
        let mut outcome = 0;
        for replaced in [false, true] {
            if replaced {
                crate::difftest::put_words(&mut c, COEFFICIENTS.0, &OTHER_COEFFICIENTS);
            }
            for chunk in inputs.chunks(PER_OUTCOME) {
                let mut d = Digest::default();
                for &x in chunk {
                    let b = run(&mut *c, typed, x);
                    d.u64(b as u64);
                }
                check_outcome(outcome, &d);
                outcome += 1;
            }
        }
    }

    #[test]
    fn asin_matches_the_original_on_every_exponent() {
        sweep(a_asin);
    }

    #[test]
    fn atan_matches_the_original_on_every_exponent() {
        sweep(a_atan);
    }

    fn boundary(entry: u32, typed: GuestFn) {
        fakes::boundary_mapped(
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
        boundary(0x0031_c128, |c| keep_result(c, a_asin));
        boundary(0x0031_c228, |c| keep_result(c, a_atan));
    }
}
