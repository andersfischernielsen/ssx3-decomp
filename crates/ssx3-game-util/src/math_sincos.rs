//! `Math_SinCos` (0x31be50), native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-math-sincos`): `void Math_SinCos(float rad /*f12*/, float *out_sin /*a0*/, float *out_cos /*a1*/)`.
//!
//! [`sin_cos`] is a pure function on PS2 floats: the angle is reduced to quarter turns
//! ([`quarter_turns`]), the sine of the remainder comes from its own odd polynomial (not the one
//! of `Math_Sin`: the two differ in the last bit), the cosine is `sqrt(1 - sin^2)` (always
//! >= +0), and the quadrant permutes and negates the pair. Every multiply and add keeps the
//! > compiled operation order on [`FpuF32`] (truncating, no rounding to nearest, no inf/NaN), since
//! > the results reach guest memory. The thin adapter [`TYPED`] reads `f12`/`a0`/`a1`, stores the
//! > sine at `a0` and then the cosine at `a1` (aliased outputs: the cosine wins, as in the old
//! > body) and returns through `ra`.
//!
//! `Math_Sin` (0x31bf60) and `Math_Cos` (0x31c040), `float f(float rad /*f12*/)`, are native here
//! too ([`sin`], [`cos`]): the same [`quarter_turns`] reduction, then the quadrant picks the
//! sine or the cosine series of the remainder (`sin_series`, `cos_series`, the Horner step
//! [`horner3`] shared with [`sin_cos`]) and flips the sign. `Math_Cos` is `Math_Sin` shifted by one
//! quarter turn. Their adapters return the value in `f0` and leave what the compiled bodies leave:
//! `f1` (the series' partial sum), `f2` (its last partial sum), `f4` (the value again), `f5`
//! (`p*p`), `f12` (the remainder `p`), `v1` (`n`), `v0` (the quadrant sign test, scratch for a
//! float return), `at` (1.0f after the cosine series, else 0.5f from the rounding step), `f3`
//! (1.0 after the cosine series, else untouched) and the FCC bit (`rad < 0`). The boundary tests
//! compare `f0` bits through a RAM journal; `scalar_compat_registers` compares the whole register
//! file from a randomized state.
//!
//! Compatibility registers the `Math_SinCos` adapter still leaves exactly as the old body does (kept
//! conservatively, as the old native adapter did; the boundary oracle does not compare
//! registers, `sin_cos_compat_registers` does): `f0` and `f1`
//! (the last values the quadrant branch computed: `f1` is `cos_p`, or `-cos_p` in quadrant 2;
//! `f0` is the polynomial factor in quadrant 0, `-sin_p` in 1 and 2, `-cos_p` in 3), `v1` (the
//! quadrant, `n & 3`), `v0` (the last immediate of the quadrant dispatch: 1 for quadrants 0
//! and 1, 3 for 2 and 3; not a return value) and the FPU condition bit (`rad < 0`). Delete
//! `leave_registers` when the last register-level reader of this function is gone.
//!
//! Not reproduced on purpose in `Math_SinCos`: cycle charges, the scratch float registers
//! (`f2`-`f6`, `f12`), the unreachable fall-through of the quadrant dispatch (`n & 3` is always
//! 0-3). In `Math_Sin`/`Math_Cos`: cycle charges and `f0`'s mid-computation values (`f0` is the
//! result at the end).

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{AT, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// 2/pi (`.lit4` 0x4a0230).
pub const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
/// pi/2 (`.lit4` 0x4a0234).
pub const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
/// The sine coefficients from the highest power down (`.lit4` 0x4a0238..0x4a0244): 1/9!, -1/7!,
/// 1/5!, -1/3! as the game rounds them.
pub const SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const NEG_HALF: FpuF32 = FpuF32(0xbf00_0000);
/// The cosine coefficients from the highest power down (the `.lit4` entries `Math_Sin` and
/// `Math_Cos` each carry): `cos(p) = (((s*C0 + C1)*s + C2)*s - 1/2)*s + 1`, s = p^2.
pub const COS_POLY: [FpuF32; 3] = [
    FpuF32(0x37d0_0d03),
    FpuF32(0xbab6_0b62),
    FpuF32(0x3d2a_aaab),
];

/// Quarter-turn range reduction: `n = round(x * 2/pi)` (ties away from zero, by truncating
/// `x*2/pi` after adding or subtracting a half) and `p = x - n*pi/2`, so x = n quarter turns + p
/// with |p| <= pi/4. `n` saturates for huge inputs, as `cvt.w.s` does.
pub fn quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - HALF
    } else {
        scaled + HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * HALF_PI)
}

/// The first three Horner steps `(s*k0 + k1)*s + k2` the sine and cosine series share in shape.
pub fn horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

/// The result and what the quadrant branch leaves in registers besides the two stores.
struct Evaluated {
    sin: FpuF32,
    cos: FpuF32,
    quadrant: u32,
    f0: FpuF32,
    f1: FpuF32,
}

fn evaluate(x: FpuF32) -> Evaluated {
    let (n, p) = quarter_turns(x);
    let s = p * p;
    let factor = (horner3(s, &SIN_POLY) * s + SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    let quadrant = (n & 3) as u32;
    let (sin, cos, f0) = match quadrant {
        0 => (sin_p, cos_p, factor),
        1 => (cos_p, -sin_p, -sin_p),
        2 => (-sin_p, -cos_p, -sin_p),
        _ => (-cos_p, sin_p, -cos_p),
    };
    Evaluated {
        sin,
        cos,
        quadrant,
        f0,
        f1: if quadrant == 2 { -cos_p } else { cos_p },
    }
}

/// `Math_SinCos(rad)`: `(sin(rad), cos(rad))` as the game computes them.
pub fn sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
    let e = evaluate(rad);
    (e.sin, e.cos)
}

/// The registers the old body leaves behind (see the module comment).
fn leave_registers(c: &mut Cpu, rad: FpuF32, e: &Evaluated) {
    abi::set_fcc(c, rad.lt(FpuF32::ZERO));
    abi::set_fpr(c, 0, e.f0);
    abi::set_fpr(c, 1, e.f1);
    abi::set_reg(c, V1, e.quadrant as u64);
    abi::set_reg(c, V0, if e.quadrant < 2 { 1 } else { 3 });
}

fn a_sin_cos(c: &mut Cpu) {
    let rad = abi::farg(c, 0);
    let out_sin = Addr(abi::arg(c, 0));
    let out_cos = Addr(abi::arg(c, 1));
    let e = evaluate(rad);
    out_sin.write_fpu(c, e.sin);
    out_cos.write_fpu(c, e.cos);
    leave_registers(c, rad, &e);
    abi::ret(c);
}

/// One series evaluation: the value and the two partial sums the compiled body leaves in `f1`
/// and `f2`.
struct Series {
    value: FpuF32,
    /// `f1`: `(s*k0 + k1)*s + k2`.
    partial: FpuF32,
    /// `f2`: `partial*s` plus the last coefficient (`S3` for the sine, -1/2 for the cosine).
    tail: FpuF32,
}

/// `sin(p)` for |p| <= pi/4 as `Math_Sin`/`Math_Cos` evaluate it (not [`sin_cos`]'s polynomial
/// form): `((((s*S0 + S1)*s + S2)*s + S3)*s)*p + p`.
fn sin_series(p: FpuF32, s: FpuF32) -> Series {
    let partial = horner3(s, &SIN_POLY);
    let tail = partial * s + SIN_POLY[3];
    Series {
        value: tail * s * p + p,
        partial,
        tail,
    }
}

/// `cos(p)` for |p| <= pi/4: `(((s*C0 + C1)*s + C2)*s - 1/2)*s + 1`.
fn cos_series(s: FpuF32) -> Series {
    let partial = horner3(s, &COS_POLY);
    let tail = partial * s + NEG_HALF;
    Series {
        value: tail * s + FpuF32::ONE,
        partial,
        tail,
    }
}

/// What `Math_Sin`/`Math_Cos` return and leave in registers besides `f0`.
struct Scalar {
    /// The result (`f0`, and `f4` after the sign step).
    value: FpuF32,
    /// `f1`: the Horner partial of the series that was evaluated.
    partial: FpuF32,
    /// `f2`: the series' last partial sum.
    tail: FpuF32,
    /// `v1`: the quarter-turn count.
    n: i32,
    /// `n` plus the function's quarter-turn shift: odd takes the cosine series, bit 1 negates.
    m: i32,
    /// `f12`: the remainder `p`.
    p: FpuF32,
    /// `f5`: `p * p`.
    s: FpuF32,
    /// Whether the cosine series ran (`f3` = 1.0 and `at` = 1.0f then; otherwise `f3` is not
    /// written and `at` still holds 0.5f from the rounding step).
    cosine: bool,
}

/// The shared body: `Math_Sin` is `shift` 0, `Math_Cos` is `shift` 1 (cos x = sin(x + pi/2)).
fn scalar(rad: FpuF32, shift: i32) -> Scalar {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let m = n.wrapping_add(shift);
    let cosine = m & 1 != 0;
    let series = if cosine {
        cos_series(s)
    } else {
        sin_series(p, s)
    };
    // A sign flip: +0 becomes -0.
    let value = if m & 2 != 0 {
        -series.value
    } else {
        series.value
    };
    Scalar {
        value,
        partial: series.partial,
        tail: series.tail,
        n,
        m,
        p,
        s,
        cosine,
    }
}

/// `Math_Sin(rad)`: the sine as the game computes it.
pub fn sin(rad: FpuF32) -> FpuF32 {
    scalar(rad, 0).value
}

/// `Math_Cos(rad)`: the cosine as the game computes it.
pub fn cos(rad: FpuF32) -> FpuF32 {
    scalar(rad, 1).value
}

/// The registers `Math_Sin`/`Math_Cos` leave behind (see the module comment); `f0` is the result.
fn leave_scalar(c: &mut Cpu, rad: FpuF32, e: &Scalar) {
    abi::set_fcc(c, rad.lt(FpuF32::ZERO));
    abi::set_fret(c, e.value);
    abi::set_fpr(c, 1, e.partial);
    abi::set_fpr(c, 2, e.tail);
    abi::set_fpr(c, 4, e.value);
    abi::set_fpr(c, 5, e.s);
    abi::set_fpr(c, 12, e.p);
    abi::set_word(c, V1, e.n as u32);
    abi::set_reg(c, V0, (e.m & 2) as u64);
    if e.cosine {
        abi::set_fpr(c, 3, FpuF32::ONE);
        abi::set_reg(c, AT, FpuF32::ONE.0 as u64);
    } else {
        abi::set_reg(c, AT, HALF.0 as u64);
    }
}

fn a_sin(c: &mut Cpu) {
    adapt(c, e_sin)
}

fn e_sin(c: &mut Cpu, a: &Args) -> Done {
    let rad = a.f(0);
    let e = scalar(rad, 0);
    leave_scalar(c, rad, &e);
    Ok(Out::VOID)
}

fn a_cos(c: &mut Cpu) {
    adapt(c, e_cos)
}

fn e_cos(c: &mut Cpu, a: &Args) -> Done {
    let rad = a.f(0);
    let e = scalar(rad, 1);
    leave_scalar(c, rad, &e);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Math_SinCos called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sin_cos(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031be50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sin_cos)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let rad = ssx3_game_base::ps2f::FpuF32(f0);
        let out_sin = Addr(x0);
        let out_cos = Addr(x1);
        let e = evaluate(rad);
        out_sin.write_fpu(c, e.sin);
        out_cos.write_fpu(c, e.cos);
        leave_registers(c, rad, &e);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Math_Cos called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cos(c: &mut Cpu, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031c040;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cos)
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
        let rad = ssx3_game_base::ps2f::FpuF32(f0);
        let e = scalar(rad, 1);
        leave_scalar(c, rad, &e);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_be50, a_sin_cos, "Math_SinCos"),
    (0x0031_bf60, a_sin, "Math_Sin"),
    (0x0031_c040, a_cos, "Math_Cos"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng, elf_image, fresh, seed_count};
    use ssx3_ee_rt::cpu::reg::{A0, A1};
    use std::cell::Cell;

    const SEEDS: u32 = 600;
    const MAGIC: u64 = 0x5e0a_0040;
    const OUT_SIN: u32 = DATA + 0x1000;
    const OUT_COS: u32 = DATA + 0x1040;
    const FILL: u32 = 0xdead_beef;

    /// Angles every seed starts with: zeros, exact quarter turns, a few magnitudes.
    const FIXED: [u32; 10] = [
        0,
        0x8000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x4049_0fdb,
        0xc049_0fdb,
        0x40c9_0fdb,
        0x42c8_0000,
        0x7f7f_ffff,
        0xff7f_ffff,
    ];

    /// An angle biased toward the quadrant switch points (k pi/4 and its neighbours), edge float
    /// patterns (zero, denormal, exponent 255 which the PS2 treats as a number, the largest
    /// finite) and plain random values of several magnitudes (the large ones saturate `n`).
    fn angle(seed: u32, r: &mut Rng) -> u32 {
        if let Some(x) = FIXED.get(seed as usize) {
            return *x;
        }
        let sign = r.next_u32() & 0x8000_0000;
        match r.next_u32() % 12 {
            0 => sign,
            1 => sign | (r.next_u32() & 0x007f_ffff),
            2 => sign | 0x7f80_0000 | (r.next_u32() & 0x007f_ffff),
            3 => sign | 0x7f7f_ffff,
            4 => {
                let k = 1 + 2 * (r.next_u32() % 6);
                let at = (k as f32 * std::f32::consts::FRAC_PI_4).to_bits();
                sign | at.wrapping_add(r.next_u32() % 3).wrapping_sub(1)
            }
            5 => sign | ((r.next_u32() % 40 + 0x67) << 23) | (r.next_u32() & 0x007f_ffff),
            6 => r.f32(1e6),
            7 => r.f32(1e30),
            8 => r.f32(4.0),
            9 => r.f32(1.0),
            10 => r.f32(100.0),
            _ => r.f32(10.0),
        }
    }

    /// A machine with the game image (the old body reads its `.lit4` constants), scratch
    /// registers full of garbage, the angle in `f12` and the two output pointers (aliased on
    /// every eighth seed). Returns the angle and whether the outputs alias.
    fn setup(c: &mut Cpu, seed: u32) -> (u32, bool) {
        let mut r = fakes::machine(c, seed, MAGIC, 0);
        elf_image(c);
        crate::difftest::put_words(c, 0x004a_0230, &[TWO_OVER_PI.0, HALF_PI.0]);
        crate::difftest::put_words(c, 0x004a_0238, &SIN_POLY.map(|x| x.0));
        let x = angle(seed, &mut r);
        let alias = r.next_u32() % 8 == 0;
        c.f[12] = x;
        c.g[A0][0] = OUT_SIN as u64;
        let out_cos = if alias { OUT_SIN } else { OUT_COS };
        c.g[A1][0] = out_cos as u64;
        c.bus.write32(OUT_SIN, FILL);
        c.bus.write32(OUT_COS, FILL);
        (x, alias)
    }

    fn keep(_: &mut Cpu, _: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// The stores (RAM) and the calls (none: a leaf) against the generated body over: every
    /// quadrant for both signs of the angle, the quadrant boundaries, saturated and
    /// denormal angles, aliased outputs (the cosine store lands last).
    #[test]
    fn sin_cos_boundary() {
        let seen = Cell::new(0u32);
        fakes::boundary_mapped(
            a_sin_cos,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0031_be50;
                let (x, alias) = setup(c, seed);
                let x = FpuF32(x);
                let quadrant = (quarter_turns(x).0 & 3) as u32;
                let negative = x.lt(FpuF32::ZERO) as u32;
                seen.set(seen.get() | 1 << (quadrant + 4 * negative) | (alias as u32) << 8);
            },
            keep,
            &[],
        );
        if seed_count(SEEDS) == SEEDS {
            assert_eq!(
                seen.get(),
                0x1ff,
                "quadrants 0-3 for x >= 0 (low nibble) and x < 0 (next) and aliased outputs (bit 8)"
            );
        }
    }

    /// The compatibility registers (`f0`, `f1`, `v1`, `v0`, FCC, `pc`) the old body leaves and
    /// the adapter reproduces; `v0` is the dispatch residue, not a return value. Without the
    /// oracle the adapter's registers are the seed's outcome.
    #[test]
    fn sin_cos_compat_registers() {
        use crate::difftest::vectors::{self, Digest};
        let regs = |c: &Cpu| {
            (
                c.f[0],
                c.f[1],
                c.g[V1][0],
                c.g[V0][0],
                c.fcr31 & ssx3_ee_rt::fpu::FCC,
                c.pc,
            )
        };
        for seed in 0..seed_count(SEEDS) {
            let mut typed = fresh();
            setup(&mut typed, seed);
            a_sin_cos(&mut typed);
            let got = regs(&*typed);

            let (f0, f1, v1, v0, fcc, pc) = got;
            let mut d = Digest::default();
            for v in [f0 as u64, f1 as u64, v1, v0, fcc as u64, pc as u64] {
                d.u64(v);
            }
            vectors::check_outcome(seed, &d);
        }
    }

    // ---- Math_Sin / Math_Cos -------------------------------------------------------------

    const MAGIC_SIN: u64 = 0x5e0a_0041;
    const MAGIC_COS: u64 = 0x5e0a_0042;
    /// Where the wrappers journal `f0`, the returned float (RAM is what the oracle compares).
    const RESULT: u32 = DATA + 0x1080;

    /// The angles every scalar seed starts with: `FIXED`, then each multiple of pi/2 from -6 to
    /// 6 (the exact quadrant boundaries, where the remainder is zero and the sign of the zero
    /// result shows) and the float either side of it; the rest follow `angle`.
    fn scalar_angle(seed: u32, r: &mut Rng) -> u32 {
        let fixed: Vec<u32> = FIXED
            .into_iter()
            .chain((-6..=6).flat_map(|k| {
                let b = (k as f32 * std::f32::consts::FRAC_PI_2).to_bits();
                [b, b.wrapping_add(1), b.wrapping_sub(1)]
            }))
            .collect();
        match fixed.get(seed as usize) {
            Some(x) => *x,
            None => angle(FIXED.len() as u32 + seed, r),
        }
    }

    /// The game image (the old bodies read their `.lit4` constants), garbage in the scratch
    /// registers and the angle in `f12`.
    fn scalar_setup(c: &mut Cpu, seed: u32, magic: u64) -> FpuF32 {
        let mut r = fakes::machine(c, seed, magic, 0);
        elf_image(c);
        let base = if magic == MAGIC_SIN {
            0x004a_0248
        } else {
            0x004a_026c
        };
        crate::difftest::put_words(c, base, &[TWO_OVER_PI.0, HALF_PI.0]);
        let (sin, cos) = if magic == MAGIC_SIN { (20, 8) } else { (8, 24) };
        crate::difftest::put_words(c, base + sin, &SIN_POLY.map(|x| x.0));
        crate::difftest::put_words(c, base + cos, &COS_POLY.map(|x| x.0));
        let x = scalar_angle(seed, &mut r);
        c.f[12] = x;
        c.bus.write32(RESULT, FILL);
        FpuF32(x)
    }

    fn journal(c: &mut Cpu) {
        let f0 = c.f[0];
        c.bus.write32(RESULT, f0);
    }

    /// The typed side charges nothing: native code has no cycle accounting.
    fn typed_sin(c: &mut Cpu) {
        let cycles = c.cycles;
        a_sin(c);
        assert_eq!(c.cycles, cycles, "Math_Sin charged cycles");
        journal(c);
    }

    fn typed_cos(c: &mut Cpu) {
        let cycles = c.cycles;
        a_cos(c);
        assert_eq!(c.cycles, cycles, "Math_Cos charged cycles");
        journal(c);
    }

    /// The returned `f0` bits (journalled), the RAM and the calls (none: a leaf) against the
    /// generated body, over both signs of the angle in every quadrant (odd and even `n`, with and
    /// without the negation), the exact multiples of pi/2 (the sign of a zero result), the
    /// switch points between quadrants, denormal and exponent-255 angles and the saturating ones
    /// (`n` = i32::MAX/MIN). The seen bits check the coverage: 0-3 quadrants for x >= 0, 4-7
    /// for x < 0, 8 a saturated `n`, 9 a result of -0.
    fn scalar_boundary(entry: u32, typed: fn(&mut Cpu), magic: u64, shift: i32) {
        let seen = Cell::new(0u32);
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                c.pc = entry;
                let x = scalar_setup(c, seed, magic);
                let (n, _) = quarter_turns(x);
                let negative = x.lt(FpuF32::ZERO) as u32;
                let saturated = (n == i32::MAX || n == i32::MIN) as u32;
                let neg_zero = (scalar(x, shift).value.0 == 0x8000_0000) as u32;
                seen.set(
                    seen.get()
                        | 1 << ((n & 3) as u32 + 4 * negative)
                        | saturated << 8
                        | neg_zero << 9,
                );
            },
            keep,
            &[],
        );
        if seed_count(SEEDS) == SEEDS {
            assert_eq!(seen.get(), 0x3ff, "fixture coverage");
        }
    }

    #[test]
    fn sin_boundary() {
        scalar_boundary(0x0031_bf60, typed_sin, MAGIC_SIN, 0);
    }

    #[test]
    fn cos_boundary() {
        scalar_boundary(0x0031_c040, typed_cos, MAGIC_COS, 1);
    }

    /// The whole register file after `Math_Sin`/`Math_Cos` (every GPR and FPR, FCC, `pc`), noted
    /// with the recorded outcome, from the randomized state of `fakes::machine` (all GPRs, FPRs and FCC
    /// scrambled; only `f12` holds the angle): the result `f0`, the leftovers `f1`-`f5`, `f12`,
    /// `v0`, `v1`, `at`, and everything the body must not touch (`f3` and `at` after the sine
    /// series), with no cycles charged by the typed side. Both series must have run.
    fn scalar_compat(typed: fn(&mut Cpu), magic: u64, shift: i32) {
        let mut series_runs = [0u32; 2];
        for seed in 0..seed_count(SEEDS) {
            let mut t = fresh();
            use crate::difftest::vectors;
            let x = scalar_setup(&mut t, seed, magic);
            assert_ne!(
                t.g[AT],
                [0, 0],
                "seed {seed}: the state must not start at zero"
            );
            let cycles = t.cycles;
            typed(&mut t);
            assert_eq!(
                t.cycles, cycles,
                "seed {seed}: the typed side charged cycles"
            );
            series_runs[scalar(x, shift).cosine as usize] += 1;
            let fcc = ssx3_ee_rt::fpu::FCC;
            vectors::note_debug(&(&t.g, &t.f, t.fcr31 & fcc, t.pc));
            vectors::check_outcome(seed, &vectors::Digest::default());
        }
        if seed_count(SEEDS) == SEEDS {
            assert!(
                series_runs.iter().all(|&n| n > 0),
                "series runs {series_runs:?}"
            );
        }
    }

    #[test]
    fn scalar_compat_registers() {
        scalar_compat(a_sin, MAGIC_SIN, 0);
        scalar_compat(a_cos, MAGIC_COS, 1);
    }
}
