//! libgcc's soft-float and soft-double routines, its 64-bit integer routines and the libm kernels
//! built on them, native (cluster n4, list `list-n4-softfp-1.txt`).
//!
//! The soft-float number is an [`Fp`] (class, sign, unbiased exponent, fraction): `unpack_d` and
//! `unpack_f` build one from IEEE bits, `pack_d` and `pack_f` turn one back. This build has no
//! denormals on the way in (a zero exponent field is class zero) and rounds to nearest even on
//! the way out; the typed versions keep exactly that, so `negdf2`, `muldf3`, the conversions and
//! the compares are the old bodies' arithmetic on typed values, not Rust `f32`/`f64`.
//!
//! Doubles travel as raw bits in `a0`/`a1` and come back in `v0`; floats come in `f12`/`f13` and
//! go out in `f0`. The register-level soft-double routines this unit does not replace
//! (`__adddf3`, `__subdf3`, `__divdf3`, `__floatsidf`, `__floatdidf`, `__fixunsdfsi`) are
//! called by address ([`dcall`]) with the same arguments as the old bodies, so the call logs
//! match; inside this unit the unpack/pack/compare/multiply steps are plain Rust (the old bodies
//! laid the unpacked numbers out in stack frames and called `__unpack_d`, `__pack_d`,
//! `__fpcmp_parts_*` and `__muldi3` for them).
//!
//! List `softfp-2` adds the rest of the soft-double and soft-float arithmetic (`__adddf3`,
//! `__subdf3`, `__divdf3`, `__addsf3`, `__subsf3`, `__mulsf3`, `__divsf3`), the conversions
//! (`__floatsidf`, `__floatdidf`, `__fixdfsi`, `__fixunsdfsi`, `__fixunssfsi`), `__unpack_f`,
//! `__pack_f`, `__fpcmp_parts_d`, and the libm kernels `__kernel_tanf`, `__ieee754_expf`,
//! `__ieee754_logf`, `__ieee754_fmodf` (on the PS2 float, `FpuF32`) and `__ieee754_log` (the first
//! copy, sharing its body with `__ieee754_log_2`). `__fpadd_parts_*` are done inline on typed
//! values (`fpadd`); `__floatdidf` and `__ieee754_log` still call the soft-double routines by
//! address so the call logs match.
//!
//! The 64-bit division family divides with Rust where the divisor is not zero (libgcc's
//! `__udivmoddi4` with 16-bit digits gives the same quotient and remainder there) and keeps the
//! old bodies' arithmetic, step by step, for the divisor 0, where the EE's `divu` by zero turns
//! `d0 = 1 / d0` into 0xffffffff and the routine runs on (`5 / 0` is `0x1_0000_0001`, `5 % 0`
//! is 6).
//!
//! Not reproduced on purpose: cycle charges, the frames and stack slots the old bodies used
//! (the remainder routines left their result below `sp`), the scratch registers they left
//! behind (`v1`, `a0`-`a3`, `t0`-`t9`, the `s` register saves).

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// ------------------------------------------------------------------------------------------
// The unpacked number.

pub const CLASS_SNAN: u32 = 0;
pub const CLASS_QNAN: u32 = 1;
pub const CLASS_ZERO: u32 = 2;
pub const CLASS_NUMBER: u32 = 3;
pub const CLASS_INFINITY: u32 = 4;

/// `fp_number_type` (double layout) field offsets in guest memory.
const FP_CLASS: u32 = 0x0;
const FP_SIGN: u32 = 0x4;
const FP_EXP: u32 = 0x8;
const FP_FRAC_D: u32 = 0x10;

/// An unpacked soft-float number. `exp` and `frac` are meaningful only where the unpack routine
/// writes them (numbers; the NaN fraction); they are 0 otherwise. For floats `frac` holds the
/// 32-bit fraction word.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Fp {
    pub class: u32,
    pub sign: u32,
    pub exp: i32,
    pub frac: u64,
}

/// `__unpack_d`: split IEEE double bits. A zero exponent field is class zero (denormals are
/// flushed); exponent 0x7ff is infinity or a NaN (quiet when fraction bit 51 is set); normals
/// get the unbiased exponent and the mantissa `<< 8` with the implicit one at bit 60.
pub fn unpack_d(bits: u64) -> Fp {
    let fraction = bits & (u64::MAX >> 12);
    let exp = ((bits >> 52) & 0x7ff) as u32;
    let sign = (bits >> 63) as u32;
    if exp == 0 {
        Fp {
            class: CLASS_ZERO,
            sign,
            ..Fp::default()
        }
    } else if exp != 0x7ff {
        Fp {
            class: CLASS_NUMBER,
            sign,
            exp: exp as i32 - 0x3ff,
            frac: (fraction << 8) | (1u64 << 60),
        }
    } else if fraction == 0 {
        Fp {
            class: CLASS_INFINITY,
            sign,
            ..Fp::default()
        }
    } else {
        Fp {
            class: if fraction & (1u64 << 51) != 0 {
                CLASS_QNAN
            } else {
                CLASS_SNAN
            },
            sign,
            exp: 0,
            frac: fraction,
        }
    }
}

/// `__pack_d`: the inverse of [`unpack_d`]. NaNs get exponent 0x7ff and the quiet bit; infinity
/// and an exponent of 1024 or more give 0x7ff with no fraction; zero (or a zero fraction) gives
/// exponent 0. Below -1022 the fraction is shifted down to a denormal without rounding;
/// normals round to nearest even on the 8 guard bits and bump the exponent when the rounding
/// carries past bit 60.
pub fn pack_d(fp: &Fp) -> u64 {
    const MASK52: u64 = u64::MAX >> 12;
    const QUIET_NAN: u64 = 1 << 51;
    const OVERFLOW_LIMIT: u64 = u64::MAX >> 3;
    const EXP_MAX: u64 = 0x7ff;
    const EXP_MIN: i64 = -1022;

    let mut fraction = fp.frac;
    let mut exp_field: u64 = 0;
    if fp.class < CLASS_ZERO {
        exp_field = EXP_MAX;
        fraction |= QUIET_NAN;
    } else if fp.class == CLASS_INFINITY {
        exp_field = EXP_MAX;
        fraction = 0;
    } else if fp.class == CLASS_ZERO {
        fraction = 0;
    } else if fraction != 0 {
        let exp = fp.exp as i64;
        if exp < EXP_MIN {
            // denormal: shift down, nothing is rounded
            let shift = EXP_MIN - exp;
            fraction >>= (shift as u64) & 63;
            if shift >= 57 {
                fraction = 0;
            }
            fraction >>= 8;
        } else {
            exp_field = (exp + 0x3ff) as u64;
            if exp >= 1024 {
                exp_field = EXP_MAX;
                fraction = 0;
            } else {
                // round to nearest, ties to even
                if fraction & 0xff != 0x80 {
                    fraction = fraction.wrapping_add(0x7f);
                } else if fraction & 0x100 != 0 {
                    fraction = fraction.wrapping_add(0x80);
                }
                if fraction > OVERFLOW_LIMIT {
                    fraction >>= 1;
                    exp_field += 1;
                }
                fraction >>= 8;
            }
        }
    }
    let magnitude = (fraction & MASK52) | ((exp_field & EXP_MAX) << 52);
    magnitude | ((fp.sign as u64 & 1) << 63)
}

/// `__unpack_f`: split IEEE float bits (fraction with the implicit one at bit 30; NaN fractions
/// keep their raw 23 bits, bit 20 is this build's quiet bit; no denormals).
pub fn unpack_f(bits: u32) -> Fp {
    let sign = bits >> 31;
    let exponent = (bits >> 23) & 0xff;
    let fraction = bits & 0x7f_ffff;
    if exponent == 0 {
        Fp {
            class: CLASS_ZERO,
            sign,
            ..Fp::default()
        }
    } else if exponent != 0xff {
        Fp {
            class: CLASS_NUMBER,
            sign,
            exp: exponent as i32 - 0x7f,
            frac: ((fraction << 7) | 0x4000_0000) as u64,
        }
    } else if fraction != 0 {
        Fp {
            class: if fraction & 0x10_0000 != 0 {
                CLASS_QNAN
            } else {
                CLASS_SNAN
            },
            sign,
            exp: 0,
            frac: fraction as u64,
        }
    } else {
        Fp {
            class: CLASS_INFINITY,
            sign,
            ..Fp::default()
        }
    }
}

/// `__pack_f`: the inverse of [`unpack_f`] (the old body's arithmetic: NaNs get exponent 0xff
/// and bit 20 set in the fraction, a denormal result shifts down without rounding, normals round
/// to nearest even on 7 guard bits).
pub fn pack_f(fp: &Fp) -> u32 {
    let mut a1: u32 = fp.frac as u32;
    let mut exp_field: u32 = 0;
    if fp.class < CLASS_ZERO {
        exp_field = 0xff;
        a1 |= 0x10_0000;
    } else if fp.class == CLASS_INFINITY {
        exp_field = 0xff;
        a1 = 0;
    } else if fp.class == CLASS_ZERO {
        a1 = 0;
    } else if a1 == 0 {
        // a number with no fraction: exponent 0
    } else {
        let exp = fp.exp;
        if exp < -126 {
            let shift = (-126i32).wrapping_sub(exp);
            a1 >>= (shift as u32) & 31;
            if shift >= 26 {
                a1 = 0;
            }
            a1 >>= 7;
        } else {
            exp_field = exp.wrapping_add(0x7f) as u32;
            if exp < 128 {
                if a1 & 0x7f != 0x40 {
                    a1 = a1.wrapping_add(0x3f);
                } else if a1 & 0x80 != 0 {
                    a1 = a1.wrapping_add(0x40);
                }
                if (a1 as i32) >= 0 {
                    a1 >>= 7;
                } else {
                    a1 >>= 1;
                    exp_field = exp_field.wrapping_add(1);
                    a1 >>= 7;
                }
            } else {
                exp_field = 0xff;
                a1 = 0;
            }
        }
    }
    ((fp.sign & 1) << 31) | ((exp_field & 0xff) << 23) | (a1 & 0x7f_ffff)
}

/// `__fpcmp_parts_d` / `_f`: -1, 0 or 1; 1 when either is a NaN; two infinities give
/// `b.sign - a.sign`; infinities and zeros by sign; else by sign, exponent, then fraction.
fn fpcmp(a: &Fp, b: &Fp) -> i32 {
    // `pos` when the sign is clear, `-pos` when it is set.
    let by = |sign: u32, pos: i32| if sign == 0 { pos } else { -pos };
    if a.class < CLASS_ZERO || b.class < CLASS_ZERO {
        return 1;
    }
    if a.class == CLASS_INFINITY {
        if b.class == CLASS_INFINITY {
            return b.sign.wrapping_sub(a.sign) as i32;
        }
        return by(a.sign, 1);
    }
    if b.class == CLASS_INFINITY {
        return by(b.sign, -1);
    }
    if a.class == CLASS_ZERO {
        if b.class != CLASS_ZERO {
            return by(b.sign, -1);
        }
        return 0;
    }
    if b.class == CLASS_ZERO {
        return by(a.sign, 1);
    }
    if a.sign != b.sign {
        return by(a.sign, 1);
    }
    if b.exp < a.exp {
        return by(a.sign, 1);
    }
    if a.exp < b.exp {
        return by(a.sign, -1);
    }
    if b.frac < a.frac {
        return by(a.sign, 1);
    }
    if a.frac < b.frac {
        return by(a.sign, -1);
    }
    0
}

/// An `fp_number_type` (double layout) in guest memory.
fn read_fp_d(c: &mut Cpu, at: u32) -> Fp {
    Fp {
        class: c.lw(at.wrapping_add(FP_CLASS)) as u32,
        sign: c.lw(at.wrapping_add(FP_SIGN)) as u32,
        exp: c.lw(at.wrapping_add(FP_EXP)) as i32,
        frac: c.ld(at.wrapping_add(FP_FRAC_D)),
    }
}

// ------------------------------------------------------------------------------------------
// Calls into the register-level soft-double routines (doubles are 64-bit arguments).

const ADDDF3: u32 = 0x0041_1f18;
const SUBDF3: u32 = 0x0041_1f70;
const MULDF3: u32 = 0x0041_1fd8;
const DIVDF3: u32 = 0x0041_2280;
const CMPDF2: u32 = 0x0041_2500;
const FLOATSIDF: u32 = 0x0041_2550;
const FIXUNSDFSI: u32 = 0x0041_26a0;
const FLOATDIDF: u32 = 0x0041_1438;
const FIXUNSDFDI: u32 = 0x0042_d380;

/// Call the guest function at `f` with the 64-bit arguments `a0`, `a1` (the rest zeroed); its
/// whole `v0`.
fn dcall(c: &mut Cpu, f: u32, a0: u64, a1: u64) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&[a0, a1, 0, 0]))?.v0)
}

fn dcall_i32(c: &mut Cpu, f: u32, a0: u64, a1: u64) -> R<i32> {
    Ok(dcall(c, f, a0, a1)? as u32 as i32)
}

// ------------------------------------------------------------------------------------------
// 0x00420830 __hi0bits, 0x004208b8 __lo0bits (the dtoa helpers).

/// `int __hi0bits(uint32 x)`: the number of leading zero bits; 32 for 0.
pub fn hi0bits(x: u32) -> u32 {
    x.leading_zeros()
}

/// `int __lo0bits(uint32 *x)`: the number of trailing zero bits of `*x`, storing `*x >> n` back
/// (unchanged when `*x` is odd, and when `*x` is 0, which answers 32).
pub fn lo0bits(c: &mut Cpu, p: u32) -> u32 {
    let x = c.lw(p) as u32;
    if x == 0 {
        return 32;
    }
    let n = x.trailing_zeros();
    if n != 0 {
        c.sw(p, (x >> n) as u64);
    }
    n
}

// ------------------------------------------------------------------------------------------
// 64-bit integer division.

/// The divisor of the intentional division by zero: `d0 = 1 / d0` gives 0xffffffff.
const D0: u32 = u32::MAX;

fn divu32(n: u32, d: u32) -> (u32, u32) {
    if d == 0 {
        (u32::MAX, n)
    } else {
        (n / d, n % d)
    }
}

/// One 16-bit digit of `__udiv_qrnnd_c` (`d` normalized): `(top << 16 | part) / d` from the
/// estimate `top / (d >> 16)`, corrected at most twice. The digit and the remainder.
fn qrnnd_step(top: u32, part: u32, d: u32) -> (u32, u32) {
    let (mut q, r) = divu32(top, d >> 16);
    let m = q.wrapping_mul(d & 0xffff);
    let mut r = (r << 16) | part;
    if r < m {
        q = q.wrapping_sub(1);
        r = r.wrapping_add(d);
        if r >= d && r < m {
            q = q.wrapping_sub(1);
            r = r.wrapping_add(d);
        }
    }
    (q, r.wrapping_sub(m))
}

/// The last digit of a quotient-only division (the remainder is not used).
fn qrnnd_step_quotient(top: u32, part: u32, d: u32) -> u32 {
    let (mut q, r) = divu32(top, d >> 16);
    let m = q.wrapping_mul(d & 0xffff);
    let r = (r << 16) | part;
    if r < m {
        q = q.wrapping_sub(1);
        let r = r.wrapping_add(d);
        if r >= d && r < m {
            q = q.wrapping_sub(1);
        }
    }
    q
}

/// A digit of a remainder-only division: `(r - m, r)`, the corrected `r` second.
fn mod_step(top: u32, part: u32, d: u32) -> (u32, u32) {
    let (q, r) = divu32(top, d >> 16);
    let m = q.wrapping_mul(d & 0xffff);
    let mut r = (r << 16) | part;
    if r < m {
        r = r.wrapping_add(d);
        if r >= d && r < m {
            r = r.wrapping_add(d);
        }
    }
    (r.wrapping_sub(m), r)
}

/// `n / 0` the way libgcc's inlined `__udivmoddi4` computes it: `n1 -= d0` with `d0 = 0xffffffff`
/// (the high quotient word is 1), then two digits.
fn div0_quotient(n: u64) -> u64 {
    let n1 = ((n >> 32) as u32).wrapping_sub(D0);
    let n0 = n as u32;
    let (hi, r) = qrnnd_step(n1, n0 >> 16, D0);
    let lo = qrnnd_step_quotient(r, n0 & 0xffff, D0);
    (1u64 << 32) | ((hi << 16) | lo) as u64
}

/// `n % 0` the same way.
fn div0_remainder(n: u64) -> u64 {
    let n1 = ((n >> 32) as u32).wrapping_sub(D0);
    let n0 = n as u32;
    let (r, _) = mod_step(n1, n0 >> 16, D0);
    let (r0, _) = mod_step(r, n0 & 0xffff, D0);
    r0 as u64
}

fn udiv(n: u64, d: u64) -> u64 {
    if d != 0 { n / d } else { div0_quotient(n) }
}

fn urem(n: u64, d: u64) -> u64 {
    if d != 0 { n % d } else { div0_remainder(n) }
}

/// `u64 __udivdi3(u64 n, u64 d)`.
pub fn udivdi3(n: u64, d: u64) -> u64 {
    udiv(n, d)
}

/// `u64 __umoddi3(u64 n, u64 d)`.
pub fn umoddi3(n: u64, d: u64) -> u64 {
    urem(n, d)
}

/// `long long __divdi3(long long n, long long d)`: the quotient of the magnitudes, negated when
/// exactly one operand is negative (truncating toward zero; `i64::MIN` has magnitude 2^63).
pub fn divdi3(n: i64, d: i64) -> i64 {
    let q = udiv(n.unsigned_abs(), d.unsigned_abs());
    if (n < 0) != (d < 0) {
        q.wrapping_neg() as i64
    } else {
        q as i64
    }
}

/// `long long __moddi3(long long n, long long d)`: the remainder of the magnitudes, with the
/// dividend's sign.
pub fn moddi3(n: i64, d: i64) -> i64 {
    let r = urem(n.unsigned_abs(), d.unsigned_abs());
    if n < 0 {
        r.wrapping_neg() as i64
    } else {
        r as i64
    }
}

// ------------------------------------------------------------------------------------------
// Soft-double and soft-float arithmetic and conversions.

/// `int __cmpdf2(double a, double b)`: three-way compare (1 when unordered).
pub fn cmpdf2(a: u64, b: u64) -> i32 {
    fpcmp(&unpack_d(a), &unpack_d(b))
}

/// `int __cmpsf2(float a, float b)`.
pub fn cmpsf2(a: u32, b: u32) -> i32 {
    fpcmp(&unpack_f(a), &unpack_f(b))
}

/// `double __negdf2(double x)`: flip the sign of the unpacked number (a NaN comes out quiet, a
/// denormal as a signed zero).
pub fn negdf2(x: u64) -> u64 {
    let mut fp = unpack_d(x);
    fp.sign = (fp.sign < 1) as u32;
    pack_d(&fp)
}

/// `float __negsf2(float x)`.
pub fn negsf2(x: u32) -> u32 {
    let mut fp = unpack_f(x);
    fp.sign = (fp.sign < 1) as u32;
    pack_f(&fp)
}

/// `double __make_dp(int cls, int sign, int exp, u64 mant)`: pack the given parts.
pub fn make_dp(cls: u32, sign: u32, exp: i32, mant: u64) -> u64 {
    pack_d(&Fp {
        class: cls,
        sign,
        exp,
        frac: mant,
    })
}

/// `float __make_fp(int cls, int sign, int exp, int mant)`.
pub fn make_fp(cls: u32, sign: u32, exp: i32, mant: u32) -> u32 {
    pack_f(&Fp {
        class: cls,
        sign,
        exp,
        frac: mant as u64,
    })
}

/// `float __truncdfsf2(double x)`: unpack, cut the fraction to 32 bits (`(frac << 2) >> 32`,
/// with the sticky bit of the low 30 bits ORed in) and pack as a float.
pub fn truncdfsf2(x: u64) -> u32 {
    let fp = unpack_d(x);
    let mant = (((fp.frac << 2) >> 32) as u32) | ((fp.frac & 0x3fff_ffff != 0) as u32);
    make_fp(fp.class, fp.sign, fp.exp, mant)
}

/// `double __extendsfdf2(float x)`: the 32-bit fraction moves up by 30 bits.
pub fn extendsfdf2(x: u32) -> u64 {
    let fp = unpack_f(x);
    make_dp(fp.class, fp.sign, fp.exp, (fp.frac & 0xffff_ffff) << 30)
}

/// `double __muldf3(double a, double b)` (fp-bit.c's `_fpmul`): a NaN operand (a first) comes
/// back with the product's sign, infinity times zero gives the canonical NaN `__thenan_df`
/// (read from guest memory), infinity or zero times a number gives that operand with the
/// product's sign; otherwise the 61-bit fractions are multiplied exactly into 128 bits,
/// normalized (down while the high word exceeds `u64::MAX >> 3`, shifting the low word only
/// when the bit shifted out of the high word is set; up while it is at most `u64::MAX >> 4`),
/// rounded to even on the 8 guard bits (a tie rounds up when bit 8 is set, or when anything is
/// left in the low word) and packed.
pub fn muldf3(c: &mut Cpu, a: u64, b: u64) -> u64 {
    /// `__thenan_df`: the canonical NaN operand.
    const THE_NAN: u32 = 0x0052_adc0;
    const HIGH_MAX: u64 = u64::MAX >> 3;
    const NORMAL_MIN: u64 = u64::MAX >> 4;
    const TOP_BIT: u64 = 1 << 63;

    let mut fa = unpack_d(a);
    let mut fb = unpack_d(b);
    let sign = ((fa.sign ^ fb.sign) != 0) as u32;
    let (class_a, class_b) = (fa.class, fb.class);
    // The special classes: the operand that is the result, with the product's sign.
    if class_a < CLASS_ZERO {
        fa.sign = sign;
        return pack_d(&fa);
    }
    if class_b < CLASS_ZERO {
        fb.sign = sign;
        return pack_d(&fb);
    }
    if class_a == CLASS_INFINITY {
        if class_b == CLASS_ZERO {
            let nan = read_fp_d(c, THE_NAN);
            return pack_d(&nan);
        }
        fa.sign = sign;
        return pack_d(&fa);
    }
    if class_b == CLASS_INFINITY {
        if class_a != CLASS_ZERO {
            fb.sign = sign;
            return pack_d(&fb);
        }
        let nan = read_fp_d(c, THE_NAN);
        return pack_d(&nan);
    }
    if class_a == CLASS_ZERO {
        fa.sign = sign;
        return pack_d(&fa);
    }
    if class_b == CLASS_ZERO {
        fb.sign = sign;
        return pack_d(&fb);
    }

    let product = fa.frac as u128 * fb.frac as u128;
    let mut high = (product >> 64) as u64;
    let mut low = product as u64;
    let mut exp = fa.exp.wrapping_add(fb.exp).wrapping_add(4);
    // Unreachable with unpacked operands (both fractions have bit 60 set, so the high word is
    // below 2^58), kept as the old body had it.
    if high > HIGH_MAX {
        loop {
            exp = exp.wrapping_add(1);
            if high & 1 != 0 {
                low = (low >> 1) | TOP_BIT;
            }
            high >>= 1;
            if high <= HIGH_MAX {
                break;
            }
        }
    }
    if high <= NORMAL_MIN {
        loop {
            let low_top = low & TOP_BIT;
            high <<= 1;
            exp = exp.wrapping_sub(1);
            if low_top != 0 {
                high |= 1;
            }
            low <<= 1;
            if high > NORMAL_MIN {
                break;
            }
        }
    }
    if high & 0xff == 0x80 && (high & 0x100 != 0 || low != 0) {
        high = high.wrapping_add(0x80);
    }
    pack_d(&Fp {
        class: CLASS_NUMBER,
        sign,
        exp,
        frac: high,
    })
}

/// `long long __fixdfdi(double x)`: the unsigned conversion of `x`, or the negated unsigned
/// conversion of `-x` when `x` compares below zero.
pub fn fixdfdi(c: &mut Cpu, x: u64) -> R<u64> {
    if dcall_i32(c, CMPDF2, x, 0)? < 0 {
        let neg = dcall(c, SUBDF3, 0, x)?;
        let v = dcall(c, FIXUNSDFDI, neg, 0)?;
        Ok(0u64.wrapping_sub(v))
    } else {
        dcall(c, FIXUNSDFDI, x, 0)
    }
}

/// `unsigned long long __fixunsdfdi(double x)`: 0 for a negative `x`; otherwise the high word is
/// `fixunsdfsi(x * 2^-32)`, converted back and subtracted, and the low word is
/// `fixunsdfsi` of the remainder (added when it is not negative, else subtracted from its
/// negation).
pub fn fixunsdfdi(c: &mut Cpu, x: u64) -> R<u64> {
    /// 2^-32 as a double.
    const TWO_M32: u64 = 0x3df0_0000_0000_0000;
    if dcall_i32(c, CMPDF2, x, 0)? < 0 {
        return Ok(0);
    }
    let scaled = dcall(c, MULDF3, x, TWO_M32)?;
    let high = dcall(c, FIXUNSDFSI, scaled, 0)? << 32;
    let high_d = if (high as i64) >= 0 {
        dcall(c, FLOATDIDF, high, 0)?
    } else {
        // the top bit is set: halve it for the signed conversion, then double the double
        let h = dcall(c, FLOATDIDF, high >> 1, 0)?;
        dcall(c, ADDDF3, h, h)?
    };
    let rem = dcall(c, SUBDF3, x, high_d)?;
    if dcall_i32(c, CMPDF2, rem, 0)? >= 0 {
        let v = dcall(c, FIXUNSDFSI, rem, 0)?;
        Ok(high.wrapping_add(v as u32 as u64))
    } else {
        let neg = dcall(c, SUBDF3, 0, rem)?;
        let v = dcall(c, FIXUNSDFSI, neg, 0)?;
        Ok(high.wrapping_sub(v as u32 as u64))
    }
}

// ------------------------------------------------------------------------------------------
// 0x0041f3a8 __ieee754_log_2: fdlibm's e_log.c on the soft-double routines.

/// The doubles of e_log.c (bit patterns).
const LOG_TWO54: u64 = 0x4350_0000_0000_0000;
const LOG_ONE: u64 = 0x3ff0_0000_0000_0000;
const LOG_TWO: u64 = 0x4000_0000_0000_0000;
const LOG_HALF: u64 = 0x3fe0_0000_0000_0000;
const LOG_THIRD: u64 = 0x3fd5_5555_5555_5555;
const LOG_LN2_HI: u64 = 0x3fe6_2e42_fee0_0000;
const LOG_LN2_LO: u64 = 0x3dea_39ef_3579_3c76;
const LOG_LG1: u64 = 0x3fe5_5555_5555_5593;
const LOG_LG2: u64 = 0x3fd9_9999_9997_fa04;
const LOG_LG3: u64 = 0x3fd2_4924_9422_9359;
const LOG_LG4: u64 = 0x3fcc_71c5_1d8e_78af;
const LOG_LG5: u64 = 0x3fc7_4664_96cb_03de;
const LOG_LG6: u64 = 0x3fc3_9a09_d078_c69f;
const LOG_LG7: u64 = 0x3fc2_f112_df3e_5244;

/// The `.lit` word holding -inf (`-two54 / zero`, folded by the compiler): read from memory as
/// the old body did.
const LOG_NEG_INF: u32 = 0x004a_0000 - 0x5790;

fn add(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    dcall(c, ADDDF3, a, b)
}
fn sub(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    dcall(c, SUBDF3, a, b)
}
fn mul(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    dcall(c, MULDF3, a, b)
}
fn div(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    dcall(c, DIVDF3, a, b)
}
fn dfloatsidf(c: &mut Cpu, k: i32) -> R<u64> {
    dcall(c, FLOATSIDF, k as i64 as u64, 0)
}

/// The doubles of e_log.c, as the two compiled copies of `__ieee754_log` get them: the second
/// copy (0x41f3a8) has them as literals, the first (0x40db58) loads them from its pool (one
/// entry per use: `ln2_hi`/`ln2_lo` once per tail, in the order of the paths below: `f == 0`,
/// `|f| < 2^-20`, `hfsq` path, plain path).
struct LogK {
    neg_inf: u64,
    third: u64,
    ln2_hi: [u64; 4],
    ln2_lo: [u64; 4],
    lg: [u64; 7],
}

/// `double __ieee754_log(double x)` (0x41f3a8), the game's second copy.
pub fn ieee754_log_2(c: &mut Cpu, x: u64) -> R<u64> {
    let kc = LogK {
        neg_inf: c.ld(LOG_NEG_INF),
        third: LOG_THIRD,
        ln2_hi: [LOG_LN2_HI; 4],
        ln2_lo: [LOG_LN2_LO; 4],
        lg: [
            LOG_LG1, LOG_LG2, LOG_LG3, LOG_LG4, LOG_LG5, LOG_LG6, LOG_LG7,
        ],
    };
    log_core(c, x, &kc)
}

/// The constant pool of the first copy: doubles at `0x4a0000 - off`.
const LOG1_POOL: u32 = 0x004a_0000;

/// `double __ieee754_log(double x)` (0x40db58): the same algorithm and call sequence as
/// [`ieee754_log_2`], with the constants read from the pool (-two54/zero, 1/3, ln2_hi/ln2_lo
/// four times, Lg1..Lg7).
pub fn ieee754_log(c: &mut Cpu, x: u64) -> R<u64> {
    let mut k = |off: u32| c.ld(LOG1_POOL - off);
    let kc = LogK {
        neg_inf: k(0x6ef0),
        third: k(0x6ed8),
        ln2_hi: [k(0x6ee8), k(0x6ed0), k(0x6e88), k(0x6e78)],
        ln2_lo: [k(0x6ee0), k(0x6ec8), k(0x6e80), k(0x6e70)],
        lg: [
            k(0x6e90),
            k(0x6eb0),
            k(0x6e98),
            k(0x6eb8),
            k(0x6ea0),
            k(0x6ec0),
            k(0x6ea8),
        ],
    };
    log_core(c, x, &kc)
}

/// `__ieee754_log` on the soft-double routines: log(+-0) = -inf, log(x < 0) =
/// (x - x) / 0, log(inf or NaN) = x + x; otherwise `x = 2^k * (1 + f)` with
/// sqrt(2)/2 < 1 + f < sqrt(2), the short series for |f| < 2^-20 and the Lg1..Lg7 polynomial in
/// `s = f / (2 + f)` for the rest. Every operation is a call of the soft-double routine, with
/// the operand order of the old body.
fn log_core(c: &mut Cpu, x: u64, kc: &LogK) -> R<u64> {
    let mut x = x;
    let mut hx = (x >> 32) as i32;
    let lx = x as u32;
    let mut k: i32 = 0;

    if hx <= 0x000f_ffff {
        // +-0: -inf
        if (hx as u32 & 0x7fff_ffff) | lx == 0 {
            return Ok(kc.neg_inf);
        }
        // x < 0: (x - x) / 0
        if hx < 0 {
            let d = sub(c, x, x)?;
            return div(c, d, 0);
        }
        // subnormal: scale up by 2^54
        k = -54;
        x = mul(c, x, LOG_TWO54)?;
        hx = (x >> 32) as i32;
    }
    // inf or NaN: x + x
    if hx > 0x7fef_ffff {
        return add(c, x, x);
    }

    // k += (hx >> 20) - 1023; x (or x / 2 past sqrt(2)) goes into [sqrt(2)/2, sqrt(2)).
    let hm = (hx as u32) & 0x000f_ffff;
    let carry = hm.wrapping_add(0x95f64) & 0x0010_0000;
    k = k.wrapping_sub(0x3ff).wrapping_add(hx >> 20);
    x = (x & 0xffff_ffff) | ((((0x3ff0_0000 ^ carry) | hm) as u64) << 32);
    k = k.wrapping_add((carry as i32) >> 20);
    let f = sub(c, x, LOG_ONE)?;

    if (hm.wrapping_add(2) & 0x000f_ffff) < 3 {
        // |f| < 2^-20
        if dcall_i32(c, CMPDF2, f, 0)? == 0 {
            if k == 0 {
                return Ok(0);
            }
            let dk = dfloatsidf(c, k)?;
            let hi = mul(c, dk, kc.ln2_hi[0])?;
            let lo = mul(c, dk, kc.ln2_lo[0])?;
            return add(c, hi, lo);
        }
        let ff = mul(c, f, f)?;
        let f3 = mul(c, f, kc.third)?;
        let h = sub(c, LOG_HALF, f3)?;
        let r = mul(c, ff, h)?;
        if k == 0 {
            return sub(c, f, r);
        }
        let dk = dfloatsidf(c, k)?;
        let hi = mul(c, dk, kc.ln2_hi[1])?;
        let lo = mul(c, dk, kc.ln2_lo[1])?;
        let t = sub(c, r, lo)?;
        let t = sub(c, t, f)?;
        return sub(c, hi, t);
    }

    // s = f / (2 + f), z = s*s, w = z*z, R = t2 + t1
    let t = add(c, f, LOG_TWO)?;
    let s = div(c, f, t)?;
    let dk = dfloatsidf(c, k)?;
    let z = mul(c, s, s)?;
    let i = (hm as i32).wrapping_sub(0x6147a);
    let w = mul(c, z, z)?;
    let j = 0x6b851i32.wrapping_sub(hm as i32);
    // t1 = w*(Lg2 + w*(Lg4 + w*Lg6))
    let mut v = mul(c, w, kc.lg[5])?;
    let ij = i | j;
    v = add(c, v, kc.lg[3])?;
    v = mul(c, w, v)?;
    v = add(c, v, kc.lg[1])?;
    v = mul(c, w, v)?;
    let t1 = v;
    // t2 = z*(Lg1 + w*(Lg3 + w*(Lg5 + w*Lg7)))
    v = mul(c, w, kc.lg[6])?;
    v = add(c, v, kc.lg[4])?;
    v = mul(c, w, v)?;
    v = add(c, v, kc.lg[2])?;
    v = mul(c, w, v)?;
    v = add(c, v, kc.lg[0])?;
    v = mul(c, z, v)?;
    let r = add(c, v, t1)?;

    if ij > 0 {
        // hfsq = 0.5*f*f
        let h = mul(c, f, LOG_HALF)?;
        let hfsq = mul(c, h, f)?;
        if k == 0 {
            // f - (hfsq - s*(hfsq + R))
            let t = add(c, hfsq, r)?;
            let t = mul(c, s, t)?;
            let t = sub(c, hfsq, t)?;
            return sub(c, f, t);
        }
        // dk*ln2_hi - ((hfsq - (s*(hfsq + R) + dk*ln2_lo)) - f)
        let hi = mul(c, dk, kc.ln2_hi[2])?;
        let t = add(c, hfsq, r)?;
        let st = mul(c, s, t)?;
        let lo = mul(c, dk, kc.ln2_lo[2])?;
        let t = add(c, st, lo)?;
        let t = sub(c, hfsq, t)?;
        let t = sub(c, t, f)?;
        return sub(c, hi, t);
    }
    if k == 0 {
        // f - s*(f - R)
        let t = sub(c, f, r)?;
        let t = mul(c, s, t)?;
        return sub(c, f, t);
    }
    // dk*ln2_hi - ((s*(f - R) - dk*ln2_lo) - f)
    let hi = mul(c, dk, kc.ln2_hi[3])?;
    let t = sub(c, f, r)?;
    let st = mul(c, s, t)?;
    let lo = mul(c, dk, kc.ln2_lo[3])?;
    let t = sub(c, st, lo)?;
    let t = sub(c, t, f)?;
    sub(c, hi, t)
}

// ------------------------------------------------------------------------------------------
// Soft-double and soft-float arithmetic, conversions and libm (list softfp-2).
//
// The unpack/pack/add/multiply/divide/compare steps of `adddf3`, `subdf3`, `divdf3`, `addsf3`,
// `subsf3`, `mulsf3`, `divsf3` and the conversions are plain Rust on [`Fp`]; the old bodies laid
// the unpacked numbers out in stack frames and called `__unpack_*`, `__pack_*`,
// `__fpadd_parts_*` and `__fpcmp_parts_*` for them (no guest call is made here). The libm
// functions (`__kernel_tanf`, `__ieee754_expf`, `_logf`, `_fmodf`) use the PS2 float type
// ([`FpuF32`]: no NaN or infinity, denormals flushed, results truncated) with the operations in
// the order of the compiled code.

const FP_FRAC_F: u32 = 0xc;

/// `__thenan_df`, `__thenan_sf`: the canonical NaN operands (`fp_number_type` in memory).
const THE_NAN_D: u32 = 0x0052_adc0;
const THE_NAN_F: u32 = 0x0052_add8;

/// An `fp_number_type` (float layout: class, sign, exponent, 32-bit fraction at +0xc).
fn read_fp_f(c: &mut Cpu, at: u32) -> Fp {
    Fp {
        class: c.lw(at.wrapping_add(FP_CLASS)) as u32,
        sign: c.lw(at.wrapping_add(FP_SIGN)) as u32,
        exp: c.lw(at.wrapping_add(FP_EXP)) as i32,
        frac: c.lw(at.wrapping_add(FP_FRAC_F)) as u32 as u64,
    }
}

/// `int __fpcmp_parts_d(const fp_number_type *a, const fp_number_type *b)`: the compare of
/// [`cmpdf2`] on two unpacked doubles in memory.
pub fn fpcmp_parts_d(c: &mut Cpu, a: u32, b: u32) -> i32 {
    let fa = read_fp_d(c, a);
    let fb = read_fp_d(c, b);
    fpcmp(&fa, &fb)
}

/// `_fpadd_parts_d` / `_fpadd_parts_f` on typed values: the sum of two unpacked numbers. A NaN
/// operand is the result (`a` first); infinity plus infinity of the other sign is `nan` (the
/// canonical NaN read from memory); an infinity or zero operand gives the other one, and zero
/// plus zero is `a` with the signs and-ed. Two numbers: the fraction of the smaller exponent is
/// shifted right to align (keeping a sticky low bit, dropped when the exponents are `width`
/// or more apart); same signs add (no normalizing), different signs subtract (a negative
/// difference flips the sign) and normalize left until the implicit one is back, and a carry
/// past it shifts right once (sticky). `single` selects the float layout (32-bit fractions,
/// implicit one at bit 30) over the double one (64-bit, bit 60).
fn fpadd(a: Fp, b: Fp, nan: Fp, single: bool) -> Fp {
    if a.class < CLASS_ZERO {
        return a;
    }
    if b.class < CLASS_ZERO {
        return b;
    }
    if a.class == CLASS_INFINITY {
        if b.class != CLASS_INFINITY || a.sign == b.sign {
            return a;
        }
        return nan;
    }
    if b.class == CLASS_INFINITY {
        return b;
    }
    if b.class == CLASS_ZERO {
        if a.class != CLASS_ZERO {
            return a;
        }
        return Fp {
            sign: a.sign & b.sign,
            ..a
        };
    }
    if a.class == CLASS_ZERO {
        return b;
    }

    let (mask, width, limit, overflow) = if single {
        (0xffff_ffffu64, 32, 0x3fff_fffeu64, 0x7fff_ffffu64)
    } else {
        (u64::MAX, 64, (u64::MAX << 5) >> 4, u64::MAX >> 3)
    };
    let sticky = |f: u64| (f >> 1) | (f & 1);
    let (mut af, mut bf) = (a.frac & mask, b.frac & mask);
    let diff = a.exp.wrapping_sub(b.exp);
    let distance = if diff >= 0 { diff } else { diff.wrapping_neg() };
    let mut exp = a.exp.max(b.exp);
    if distance < width {
        if b.exp < a.exp {
            for _ in 0..a.exp.wrapping_sub(b.exp) {
                bf = sticky(bf);
            }
        } else {
            for _ in 0..b.exp.wrapping_sub(a.exp) {
                af = sticky(af);
            }
        }
    } else if b.exp < a.exp {
        bf = 0;
    } else {
        af = 0;
    }

    let sum_negative = |v: u64| {
        if single {
            (v as u32 as i32) < 0
        } else {
            (v as i64) < 0
        }
    };
    let mut r = Fp {
        class: CLASS_NUMBER,
        sign: a.sign,
        exp,
        frac: 0,
    };
    let mut frac;
    if a.sign == b.sign {
        frac = af.wrapping_add(bf) & mask;
    } else {
        let v = (if a.sign != 0 {
            bf.wrapping_sub(af)
        } else {
            af.wrapping_sub(bf)
        }) & mask;
        let negative = sum_negative(v);
        frac = if negative { v.wrapping_neg() & mask } else { v };
        r.sign = negative as u32;
        // normalize left (a zero difference is left alone)
        if limit >= frac.wrapping_sub(1) & mask {
            loop {
                frac = (frac << 1) & mask;
                exp = exp.wrapping_sub(1);
                if limit < frac.wrapping_sub(1) & mask {
                    break;
                }
            }
        }
    }
    let carried = if single {
        sum_negative(frac)
    } else {
        frac > overflow
    };
    if carried {
        frac = sticky(frac);
        exp = exp.wrapping_add(1);
    }
    r.exp = exp;
    r.frac = frac;
    r
}

/// `double __adddf3(double a, double b)`: unpack, [`fpadd`], pack.
pub fn adddf3(c: &mut Cpu, a: u64, b: u64) -> u64 {
    let nan = read_fp_d(c, THE_NAN_D);
    pack_d(&fpadd(unpack_d(a), unpack_d(b), nan, false))
}

/// `double __subdf3(double a, double b)`: as [`adddf3`] with the sign of `b` flipped.
pub fn subdf3(c: &mut Cpu, a: u64, b: u64) -> u64 {
    let nan = read_fp_d(c, THE_NAN_D);
    let mut fb = unpack_d(b);
    fb.sign ^= 1;
    pack_d(&fpadd(unpack_d(a), fb, nan, false))
}

/// `float __addsf3(float a, float b)`.
pub fn addsf3(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let nan = read_fp_f(c, THE_NAN_F);
    pack_f(&fpadd(unpack_f(a), unpack_f(b), nan, true))
}

/// `float __subsf3(float a, float b)`.
pub fn subsf3(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let nan = read_fp_f(c, THE_NAN_F);
    let mut fb = unpack_f(b);
    fb.sign ^= 1;
    pack_f(&fpadd(unpack_f(a), fb, nan, true))
}

/// `float __mulsf3(float a, float b)` (fp-bit.c's `_fpmul`, as [`muldf3`]): a NaN operand (a
/// first) comes back with the product's sign, infinity times zero is the canonical NaN, infinity
/// or zero times a number gives that operand with the product's sign; otherwise the 31-bit
/// fractions are multiplied into 64 bits, normalized up (the high word is at least 2^28 and
/// must exceed `0x3fffffff`, taking bits from the low word), rounded to even on the 7 guard bits
/// (a tie rounds up when bit 7 is set or the low word is not empty) and packed.
pub fn mulsf3(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let mut fa = unpack_f(a);
    let mut fb = unpack_f(b);
    let sign = ((fa.sign ^ fb.sign) != 0) as u32;
    let (class_a, class_b) = (fa.class, fb.class);
    if class_a < CLASS_ZERO {
        fa.sign = sign;
        return pack_f(&fa);
    }
    if class_b < CLASS_ZERO {
        fb.sign = sign;
        return pack_f(&fb);
    }
    if class_a == CLASS_INFINITY {
        if class_b == CLASS_ZERO {
            let nan = read_fp_f(c, THE_NAN_F);
            return pack_f(&nan);
        }
        fa.sign = sign;
        return pack_f(&fa);
    }
    if class_b == CLASS_INFINITY {
        if class_a != CLASS_ZERO {
            fb.sign = sign;
            return pack_f(&fb);
        }
        let nan = read_fp_f(c, THE_NAN_F);
        return pack_f(&nan);
    }
    if class_a == CLASS_ZERO {
        fa.sign = sign;
        return pack_f(&fa);
    }
    if class_b == CLASS_ZERO {
        fb.sign = sign;
        return pack_f(&fb);
    }

    let product = (fa.frac as u32 as u64) * (fb.frac as u32 as u64);
    let mut high = (product >> 32) as u32;
    let mut low = product as u32;
    let mut exp = fa.exp.wrapping_add(fb.exp).wrapping_add(2);
    // (The old body also shifted a negative high word right; with unpacked operands the high
    // word is below 2^30, so that loop never runs.)
    if high <= 0x3fff_ffff {
        loop {
            high <<= 1;
            exp = exp.wrapping_sub(1);
            if low & 0x8000_0000 != 0 {
                high |= 1;
            }
            low <<= 1;
            if high > 0x3fff_ffff {
                break;
            }
        }
    }
    if high & 0x7f == 0x40 && (high & 0x80 != 0 || low != 0) {
        high = high.wrapping_add(0x40);
    }
    pack_f(&Fp {
        class: CLASS_NUMBER,
        sign,
        exp,
        frac: high as u64,
    })
}

/// `double __divdf3(double a, double b)`: a NaN operand (a first); for an infinite or zero `a`,
/// `a` itself with the combined sign unless `b` is of the same class, which gives the canonical
/// NaN; `a / inf` is zero, `a / 0` infinity; else the quotient of the fractions by restoring long
/// division (one bit per step from bit 60, the exponent difference adjusted when `a`'s fraction
/// is the smaller), rounded to even on the guard bits (a tie rounds up when bit 8 is set or a
/// remainder is left).
pub fn divdf3(c: &mut Cpu, a: u64, b: u64) -> u64 {
    let mut fa = unpack_d(a);
    let fb = unpack_d(b);
    if fa.class < CLASS_ZERO {
        return pack_d(&fa);
    }
    if fb.class < CLASS_ZERO {
        return pack_d(&fb);
    }
    fa.sign ^= fb.sign;
    if fa.class == CLASS_INFINITY || fa.class == CLASS_ZERO {
        if fa.class != fb.class {
            return pack_d(&fa);
        }
        let nan = read_fp_d(c, THE_NAN_D);
        return pack_d(&nan);
    }
    if fb.class == CLASS_INFINITY {
        fa.frac = 0;
        fa.exp = 0;
        return pack_d(&fa);
    }
    if fb.class == CLASS_ZERO {
        fa.class = CLASS_INFINITY;
        return pack_d(&fa);
    }
    let mut exp = fa.exp.wrapping_sub(fb.exp);
    let mut num = fa.frac;
    let den = fb.frac;
    if num < den {
        exp = exp.wrapping_sub(1);
        num <<= 1;
    }
    let mut bit = 1u64 << 60;
    let mut quotient = 0u64;
    loop {
        if num >= den {
            quotient |= bit;
            num = num.wrapping_sub(den);
        }
        bit >>= 1;
        num <<= 1;
        if bit == 0 {
            break;
        }
    }
    if quotient & 0xff == 0x80 && (quotient & 0x100 != 0 || num != 0) {
        quotient = quotient.wrapping_add(0x80);
    }
    fa.exp = exp;
    fa.frac = quotient;
    pack_d(&fa)
}

/// `float __divsf3(float a, float b)`: [`divdf3`] on 32-bit fractions (the quotient bit starts at
/// bit 30, the guard bits are 7: a tie is bit 6 of the 7 and rounds up when bit 7 is set or a
/// remainder is left).
pub fn divsf3(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let mut fa = unpack_f(a);
    let fb = unpack_f(b);
    if fa.class < CLASS_ZERO {
        return pack_f(&fa);
    }
    if fb.class < CLASS_ZERO {
        return pack_f(&fb);
    }
    fa.sign ^= fb.sign;
    if fa.class == CLASS_INFINITY || fa.class == CLASS_ZERO {
        if fa.class != fb.class {
            return pack_f(&fa);
        }
        let nan = read_fp_f(c, THE_NAN_F);
        return pack_f(&nan);
    }
    if fb.class == CLASS_INFINITY {
        fa.frac = 0;
        fa.exp = 0;
        return pack_f(&fa);
    }
    if fb.class == CLASS_ZERO {
        fa.class = CLASS_INFINITY;
        return pack_f(&fa);
    }
    let mut exp = fa.exp.wrapping_sub(fb.exp);
    let mut num = fa.frac as u32;
    let den = fb.frac as u32;
    if num < den {
        exp = exp.wrapping_sub(1);
        num <<= 1;
    }
    let mut bit = 0x4000_0000u32;
    let mut quotient = 0u32;
    loop {
        if num >= den {
            quotient |= bit;
            num = num.wrapping_sub(den);
        }
        bit >>= 1;
        num <<= 1;
        if bit == 0 {
            break;
        }
    }
    if quotient & 0x7f == 0x40 && (quotient & 0x80 != 0 || num != 0) {
        quotient = quotient.wrapping_add(0x40);
    }
    fa.exp = exp;
    fa.frac = quotient as u64;
    pack_f(&fa)
}

/// `double __floatsidf(int k)`: sign and magnitude with exponent 60, shifted up until the one
/// is at bit 60 and packed; -2^31 is the constant `0xc1e0 << 48`.
pub fn floatsidf(k: i32) -> u64 {
    if k == 0 {
        return pack_d(&Fp {
            class: CLASS_ZERO,
            ..Fp::default()
        });
    }
    if k == i32::MIN {
        return 0xc1e0 << 48;
    }
    let mut frac = k.unsigned_abs() as u64;
    let mut exp = 60;
    while frac <= u64::MAX >> 4 {
        frac <<= 1;
        exp -= 1;
    }
    pack_d(&Fp {
        class: CLASS_NUMBER,
        sign: (k < 0) as u32,
        exp,
        frac,
    })
}

/// `double __floatdidf(long long x)`: the high word converted and scaled by 65536 twice, plus the
/// low word converted as signed and corrected by 2^32 when its top bit is set. The conversions
/// and the sums are calls of the register-level routines (same arguments as the old body).
pub fn floatdidf(c: &mut Cpu, x: i64) -> R<u64> {
    /// 65536.0 and 2^32 as doubles.
    const TWO_16: u64 = 0x81e0 << 47;
    const TWO_32: u64 = 0x83e0 << 47;
    let hi = dfloatsidf(c, (x >> 32) as i32)?;
    let hi = mul(c, hi, TWO_16)?;
    let hi = mul(c, hi, TWO_16)?;
    let lo = x as u32 as i32;
    let lo_d = dfloatsidf(c, lo)?;
    let lo_d = if lo < 0 { add(c, lo_d, TWO_32)? } else { lo_d };
    add(c, hi, lo_d)
}

/// `unsigned __fixunsdfsi(double x)`: 0 for zero, NaN, negative numbers and |x| < 1; 0xffffffff
/// for infinity and x >= 2^32; else the fraction shifted down to the integer part.
pub fn fixunsdfsi(x: u64) -> u32 {
    let fp = unpack_d(x);
    if fp.class <= CLASS_ZERO || fp.sign != 0 {
        return 0;
    }
    if fp.class == CLASS_INFINITY {
        return u32::MAX;
    }
    if fp.exp < 0 {
        return 0;
    }
    if fp.exp >= 32 {
        return u32::MAX;
    }
    (fp.frac >> (60 - fp.exp as u32)) as u32
}

/// `int __fixdfsi(double x)`: 0 for zero, NaN and |x| < 1; infinity and |x| >= 2^31 saturate by
/// sign; else the fraction shifted down, negated for a negative `x`.
pub fn fixdfsi(x: u64) -> i32 {
    let fp = unpack_d(x);
    if fp.class <= CLASS_ZERO {
        return 0;
    }
    let saturate = fp.class == CLASS_INFINITY || {
        if fp.exp < 0 {
            return 0;
        }
        fp.exp >= 31
    };
    if saturate {
        return if fp.sign != 0 { i32::MIN } else { i32::MAX };
    }
    let int = (fp.frac >> (60 - fp.exp as u32)) as u32;
    if fp.sign != 0 {
        int.wrapping_neg() as i32
    } else {
        int as i32
    }
}

/// `unsigned __fixunssfsi(float x)`: as [`fixunsdfsi`] (fraction bit 30, so `frac >> (30 - exp)`
/// and `frac << 1` for exponent 31).
pub fn fixunssfsi(x: u32) -> u32 {
    let fp = unpack_f(x);
    if fp.class <= CLASS_ZERO || fp.sign != 0 {
        return 0;
    }
    if fp.class == CLASS_INFINITY {
        return u32::MAX;
    }
    if fp.exp < 0 {
        return 0;
    }
    if fp.exp >= 32 {
        return u32::MAX;
    }
    let frac = fp.frac as u32;
    if fp.exp < 31 {
        frac >> (30 - fp.exp as u32)
    } else {
        frac << 1
    }
}

/// `void __unpack_f(const float *src, fp_number_type *dst)`: writes the fields the old body
/// wrote and no others (zero and infinity leave the exponent and fraction words, a NaN the
/// exponent).
fn unpack_f_a(c: &mut Cpu) {
    let src = abi::arg(c, 0);
    let dst = abi::arg(c, 1);
    let bits = c.lw(src) as u32;
    let fp = unpack_f(bits);
    c.sw(dst.wrapping_add(FP_SIGN), fp.sign as u64);
    match fp.class {
        CLASS_NUMBER => {
            c.sw(dst.wrapping_add(FP_FRAC_F), fp.frac);
            c.sw(dst.wrapping_add(FP_EXP), fp.exp as u32 as u64);
        }
        CLASS_SNAN | CLASS_QNAN => c.sw(dst.wrapping_add(FP_FRAC_F), fp.frac),
        _ => {}
    }
    c.sw(dst.wrapping_add(FP_CLASS), fp.class as u64);
    abi::ret(c);
}

// ------------------------------------------------------------------------------------------
// libm on the PS2 float: newlib's single-precision kernels.

fn ps2(bits: u32) -> FpuF32 {
    FpuF32(bits)
}

/// The coefficients `T[0..12]` of newlib's `__kernel_tanf`.
const TANF_T: u32 = 0x0049_9648;

/// `float __kernel_tanf(float x, float y, int iy)` (newlib): tan(x + y) on [-pi/4, pi/4]
/// (`iy == 1`) or -1/tan (`iy == -1`). |x| below 2^-28 gives `x` (or `1/|x|` for zero `x` with
/// `iy == -1`, else `-1/x`); above 0.6744 the argument is reduced to pi/4 - x first (and x is
/// negated with y when negative); the odd polynomial uses the 13 coefficients in memory; the
/// unreduced tail is `(1 - ((hx >> 30) & 2)) * (v - 2 (x - (w*w/(w+v) - r)))`, and `iy == -1`
/// finishes with `-1/w` computed carefully (`z`, `t` truncated to 20 bits).
pub fn kernel_tanf(c: &mut Cpu, x: u32, y: u32, iy: i32) -> R<u32> {
    let hx = x as i32;
    let ix = x & 0x7fff_ffff;
    let one = ps2(0x3f80_0000);
    let minus_one = ps2(0xbf80_0000);
    let (mut xf, mut yf) = (ps2(x), ps2(y));

    if !(ix > 0x317f_ffff || xf.to_i32() != 0) {
        // |x| < 2^-28
        if (iy as u32).wrapping_add(1) | ix == 0 {
            // x == 0 and iy == -1: 1/|x|
            crate::float_bits::call_fabsf(c, x)?;
            let ax = ps2(c.f[0]);
            return Ok(one.div(ax).0);
        }
        if iy == 1 {
            return Ok(x);
        }
        return Ok(minus_one.div(xf).0);
    }

    let reduced = ix > 0x3f2c_a13f;
    if reduced {
        if hx < 0 {
            xf = -xf;
            yf = -yf;
        }
        let z0 = ps2(0x3f49_0fda) - xf; // pio4 - x
        let w0 = ps2(0x3322_2168) - yf; // pio4lo - y
        yf = FpuF32::ZERO;
        xf = z0 + w0;
    }
    let z = xf * xf;
    let mut t = [FpuF32::ZERO; 13];
    for (i, v) in t.iter_mut().enumerate() {
        *v = ps2(c.lw(TANF_T + 4 * i as u32) as u32);
    }

    // r = y + z*(s*(r + v) + y) + T[0]*s*x with s = z*x; w = x + r; the polynomial in z*z
    let w = z * z;
    let zx = z * xf;
    let p12 = w * t[12];
    let p11 = w * t[11];
    let t0zx = t[0] * zx;
    let a10 = w * (t[10] + p12);
    let a9 = w * (t[9] + p11);
    let b8 = w * (t[8] + a10);
    let b7 = w * (t[7] + a9);
    let c6 = w * (t[6] + b8);
    let c5 = w * (t[5] + b7);
    let d4 = w * (t[4] + c6);
    let d3 = w * (t[3] + c5);
    let e2 = t[2] + d4;
    let e1 = t[1] + d3;
    let f0 = e1 + z * e2;
    let g0 = zx * f0;
    let g1 = g0 + yf;
    let g2 = z * g1;
    let r = (yf + g2) + t0zx;
    let wv = xf + r;

    let v = FpuF32::from_i32(iy);
    if reduced {
        // v - 2 (x - (w*w/(w+v) - r)), with the sign of x
        let sgn = FpuF32::from_i32(1 - ((hx >> 30) & 2));
        let q = (wv * wv).div(wv + v) - r;
        let q = xf - q;
        let q = q + q;
        let q = v - q;
        return Ok((sgn * q).0);
    }
    if iy == 1 {
        return Ok(wv.0);
    }
    // -1/w, carefully: z = w truncated, t = a = -1/w truncated, s = 1 + t*z
    let zt = ps2(wv.0 & 0xffff_f000);
    let diff = zt - xf;
    let a = minus_one.div(wv);
    let rest = r - diff;
    let tt = ps2(a.0 & 0xffff_f000);
    let s = tt * zt + one;
    let u = s + tt * rest;
    Ok((tt + a * u).0)
}

/// `expf` constants (newlib `e_expf.c`).
mod expf_k {
    pub const LIMIT: u32 = 0x42b1_7217;
    pub const INF: u32 = 0x7f80_0000;
    pub const O_THRESHOLD: u32 = 0x42b1_7180;
    pub const U_THRESHOLD: u32 = 0xc2cf_f1b5;
    pub const HALF_LN2: u32 = 0x3eb1_7218;
    pub const THREE_HALVES_LN2: u32 = 0x3f85_1591;
    pub const TINY: u32 = 0x317f_ffff;
    pub const HUGE: u32 = 0x7149_f2ca;
    pub const INVLN2: u32 = 0x3fb8_aa3b;
    pub const TWOM100: u32 = 0x0d80_0000;
    pub const ONE: u32 = 0x3f80_0000;
    pub const TWO: u32 = 0x4000_0000;
    /// P1..P5
    pub const P: [u32; 5] = [
        0x3331_bb4c,
        0xb5dd_ea0e,
        0x388a_b355,
        0xbb36_0b61,
        0x3e2a_aaab,
    ];
    /// `.rodata`: `halF[2]`, `ln2HI[2]`, `ln2LO[2]` and the overflow result `huge * huge`.
    pub const HALF_F: u32 = 0x0049_91a0;
    pub const LN2_HI: u32 = 0x0049_91b8;
    pub const LN2_LO: u32 = 0x0049_91c0;
    pub const OVERFLOW: u32 = 0x0049_91e0;
    /// `k` below which the result is scaled through 2^-100.
    pub const K_SUBNORMAL: i32 = -125;
}

/// `float __ieee754_expf(float x)` (fdlibm): e^x. |x| above ~88.7 overflows to the table value
/// or underflows to 0 (infinity gives infinity or 0, a NaN pattern `x + x`); otherwise
/// x = k ln2 + r (k from `invln2*x + halF[sign]` for |x| > 1.5 ln2, else +-1; none for
/// |x| <= 0.5 ln2), e^r by the rational approximation, scaled by 2^k through the exponent
/// field (through 2^-100 below k = -125). |x| < 2^-28 gives `1 + x` (the compare against
/// `huge + x` is always true, so the reduction path after it is not reproduced).
pub fn ieee754_expf(c: &mut Cpu, bits: u32) -> u32 {
    use expf_k::*;
    let x = ps2(bits);
    let xsb = bits >> 31;
    let hx = bits & 0x7fff_ffff;

    if hx > LIMIT {
        if hx > INF {
            return (x + x).0;
        }
        if hx == INF {
            return if xsb == 0 { bits } else { 0 };
        }
        if ps2(O_THRESHOLD).lt(x) {
            return c.lw(OVERFLOW) as u32;
        }
        if x.lt(ps2(U_THRESHOLD)) {
            return 0;
        }
    }

    // x = hi - lo = x - k ln2; t = x*x
    let xr;
    let hi;
    let lo;
    let k;
    if hx > HALF_LN2 {
        if hx > THREE_HALVES_LN2 {
            let half = ps2(c.lw(HALF_F + 4 * xsb) as u32);
            let kf = x * ps2(INVLN2) + half;
            k = kf.to_i32();
            let kn = FpuF32::from_i32(k);
            hi = x - kn * ps2(c.lw(LN2_HI) as u32);
            lo = kn * ps2(c.lw(LN2_LO) as u32);
        } else {
            hi = x - ps2(c.lw(LN2_HI + 4 * xsb) as u32);
            lo = ps2(c.lw(LN2_LO + 4 * xsb) as u32);
            k = 1 - xsb as i32 - xsb as i32;
        }
        xr = hi - lo;
    } else if hx > TINY {
        xr = x;
        hi = FpuF32::ZERO;
        lo = FpuF32::ZERO;
        k = 0;
    } else {
        // |x| < 2^-28: 1 + x (the compare below is true for any x)
        if ps2(ONE).lt(x + ps2(HUGE)) {
            return (x + ps2(ONE)).0;
        }
        xr = x;
        hi = FpuF32::ZERO;
        lo = FpuF32::ZERO;
        k = 0;
    }
    let t = xr * xr;

    // c = x - t*(P1 + t*(P2 + t*(P3 + t*(P4 + t*P5)))), applied P1 first as the code does
    let mut poly = t * ps2(P[0]);
    for p in &P[1..] {
        poly = t * (poly + ps2(*p));
    }
    let cc = xr - poly;
    let two = ps2(TWO);
    let one = ps2(ONE);
    if k != 0 {
        // y = 1 - ((lo - x*c/(2-c)) - hi), scaled by 2^k
        let y = one - ((lo - (xr * cc).div(two - cc)) - hi);
        if k < K_SUBNORMAL {
            let e = (k as u32).wrapping_add(100) << 23;
            (ps2(y.0.wrapping_add(e)) * ps2(TWOM100)).0
        } else {
            y.0.wrapping_add((k as u32) << 23)
        }
    } else {
        // y = 1 - ((x*c)/(c-2) - x)
        (one - ((xr * cc).div(cc - two) - xr)).0
    }
}

/// `-huge`, the result of log(0), at `0x4a0000 - 0x6ddc`.
const LOGF_NEG_HUGE: u32 = 0x004a_0000 - 0x6ddc;
/// ln2_hi, ln2_lo (newlib's split of ln 2).
const LOGF_LN2_HI: u32 = 0x3f31_7180;
const LOGF_LN2_LO: u32 = 0x3717_f7d1;

/// `float __ieee754_logf(float x)` (newlib): x = 2^k (1 + f). Subnormals are scaled by 2^25
/// first; log(+-0) is the constant in memory (-huge), log(x < 0) = (x - x) / 0, a pattern above
/// `0x7f7fffff` gives `x + x`. For |f| < 2^-20 a short polynomial; else s = f / (2 + f) and the
/// Lg1..Lg7 series in s^2, combined with k ln 2 (split hi/lo) the fdlibm way (`hfsq` when
/// `i | j > 0`).
pub fn ieee754_logf(c: &mut Cpu, bits: u32) -> u32 {
    let mut hx = bits as i32;
    let mut k: i32 = 0;
    if hx <= 0x7f_ffff {
        if (hx as u32) & 0x7fff_ffff == 0 {
            return c.lw(LOGF_NEG_HUGE) as u32;
        }
        k = -25;
        if hx < 0 {
            let x = ps2(bits);
            // `x - x` on purpose: the PS2 float result of the reference's NaN recipe.
            #[allow(clippy::eq_op)]
            let zero = x - x;
            return zero.div(FpuF32::ZERO).0;
        }
        // subnormal: x * 2^25
        hx = (ps2(bits) * ps2(0x4c00_0000)).0 as i32;
    }
    if hx > 0x7f7f_ffff {
        let x = ps2(hx as u32);
        return (x + x).0;
    }

    // k, the mantissa normalized into [sqrt(2)/2, sqrt(2)), f = x - 1
    let mant = (hx as u32) & 0x7f_ffff;
    let i = mant.wrapping_add(0x4a_fb20) & 0x80_0000;
    k = k
        .wrapping_sub(0x7f)
        .wrapping_add(hx >> 23)
        .wrapping_add((i as i32) >> 23);
    let f = ps2(mant | (i ^ 0x3f80_0000)) - ps2(0x3f80_0000);
    let tiny = (mant.wrapping_add(0xf) & 0x7f_ffff) < 16;
    let k_zero = k == 0;
    let dk = FpuF32::from_i32(k);
    let (ln2_hi, ln2_lo) = (ps2(LOGF_LN2_HI), ps2(LOGF_LN2_LO));

    if tiny {
        // |f| < 2^-20
        if f.eq_s(FpuF32::ZERO) {
            if k_zero {
                return 0;
            }
            return (dk * ln2_hi + dk * ln2_lo).0;
        }
        // R = f^2 (0.5 - f / 3)
        let r = (f * f) * (ps2(0x3f00_0000) - f * ps2(0x3eaa_aaab));
        if k_zero {
            return (f - r).0;
        }
        return (dk * ln2_hi - ((r - dk * ln2_lo) - f)).0;
    }

    // s = f / (2 + f), R = the series in s^2
    let s = f.div(f + ps2(0x4000_0000));
    let j = (mant.wrapping_add(0xffcf_5c30) | 0x35_c288u32.wrapping_sub(mant)) as i32;
    let z = s * s;
    let w = z * z;
    let a7 = w * ps2(0x3e17_8897); // Lg7
    let a6 = w * ps2(0x3e1c_d04f); // Lg6
    let b5 = w * (a7 + ps2(0x3e3a_3325)); // Lg5
    let b4 = w * (a6 + ps2(0x3e63_8e29)); // Lg4
    let c3 = w * (b5 + ps2(0x3e92_4925)); // Lg3
    let t1 = w * (b4 + ps2(0x3ecc_cccd)); // Lg2
    let t2 = z * (c3 + ps2(0x3f2a_aaab)); // Lg1
    let r = t2 + t1;

    if j <= 0 {
        // f - s (f - R)
        let d = f - r;
        if k_zero {
            return (f - s * d).0;
        }
        return (dk * ln2_hi - ((s * d - dk * ln2_lo) - f)).0;
    }
    // hfsq = f^2 / 2
    let hfsq = (f * ps2(0x3f00_0000)) * f;
    if k_zero {
        return (f - (hfsq - s * (hfsq + r))).0;
    }
    (dk * ln2_hi - ((hfsq - (s * (hfsq + r) + dk * ln2_lo)) - f)).0
}

/// `{0.0, -0.0}`: the exact-remainder result by sign, at `0x4a0000 - 0x6e10`.
const FMODF_ZERO: u32 = 0x004a_0000 - 0x6e10;

/// `float __ieee754_fmodf(float x, float y)` (fdlibm): the remainder. Zero or NaN `y`, or
/// infinite or NaN `x`: `x*y / (x*y)`; |x| < |y|: `x`; |x| == |y| or an exactly zero remainder:
/// the signed zero from memory; otherwise both are aligned (the unbiased exponents; subnormals
/// shifted up by counting) and the mantissas reduced by one subtraction per exponent step, the
/// remainder shifted back up and rebuilt, with the sign of `x`.
pub fn ieee754_fmodf(c: &mut Cpu, x: u32, y: u32) -> u32 {
    let sign = x & 0x8000_0000;
    let hx = x ^ sign;
    let hy = y & 0x7fff_ffff;
    if hy == 0 || hx > 0x7f7f_ffff || hy > 0x7f80_0000 {
        let p = ps2(x) * ps2(y);
        return p.div(p).0;
    }
    if hx < hy {
        return x;
    }
    let zero = |c: &mut Cpu| c.lw(FMODF_ZERO + (sign >> 31) * 4) as u32;
    if hx == hy {
        return zero(c);
    }

    // the unbiased exponents (subnormals: counted down from -126 over the leading zeros)
    let mut ix: i32;
    if hx > 0x7f_ffff {
        ix = (hx >> 23) as i32 - 0x7f;
    } else {
        ix = -126;
        let mut i = (hx << 8) as i32;
        while i > 0 {
            ix -= 1;
            i <<= 1;
        }
    }
    let mut iy: i32;
    if hy > 0x7f_ffff {
        iy = (hy >> 23) as i32 - 0x7f;
    } else {
        iy = -126;
        let mut i = (hy << 8) as i32;
        while i >= 0 {
            iy -= 1;
            i <<= 1;
        }
    }
    // the mantissas with the implicit one (subnormals shifted up)
    let mut mx = if ix >= -126 {
        (hx & 0x7f_ffff) | 0x80_0000
    } else {
        hx << ((-126 - ix) as u32 & 31)
    };
    let my = if iy >= -126 {
        (hy & 0x7f_ffff) | 0x80_0000
    } else {
        hy << ((-126 - iy) as u32 & 31)
    };
    // fixed-point mod: one subtraction trial per exponent step
    let mut n = ix.wrapping_sub(iy);
    loop {
        let step = n;
        n = n.wrapping_sub(1);
        if step == 0 {
            break;
        }
        let hz = mx.wrapping_sub(my) as i32;
        mx <<= 1;
        if hz >= 0 {
            if hz == 0 {
                return zero(c);
            }
            mx = (hz as u32) << 1;
        }
    }
    let hz = mx.wrapping_sub(my) as i32;
    if hz >= 0 {
        mx = hz as u32;
    }
    if mx == 0 {
        return zero(c);
    }
    // shift up until the implicit one is back
    while !(0x7f_ffff < mx as i32) {
        mx <<= 1;
        iy -= 1;
    }
    // rebuild
    let r = if iy >= -126 {
        mx.wrapping_sub(0x80_0000) | (((iy + 0x7f) as u32) << 23)
    } else {
        ((mx as i32) >> ((-126 - iy) as u32 & 31)) as u32
    };
    r | sign
}

// ------------------------------------------------------------------------------------------
// List softfp-3: the float compare/conversions, the unpacked adders, `fmod` and `log10`.

/// `int __fpcmp_parts_f(const fp_number_type *a, const fp_number_type *b)`: [`fpcmp`] on two
/// unpacked floats in memory. The old body compares the fraction words as the sign-extended
/// loads they are (they differ from the 32-bit compare only when bit 31 is set).
pub fn fpcmp_parts_f(c: &mut Cpu, a: u32, b: u32) -> i32 {
    let mut rd = |at: u32| Fp {
        class: c.lw(at.wrapping_add(FP_CLASS)) as u32,
        sign: c.lw(at.wrapping_add(FP_SIGN)) as u32,
        exp: c.lw(at.wrapping_add(FP_EXP)) as u32 as i32,
        frac: c.lw(at.wrapping_add(FP_FRAC_F)) as u32 as i32 as i64 as u64,
    };
    let fa = rd(a);
    let fb = rd(b);
    fpcmp(&fa, &fb)
}

/// `float __floatsisf(int x)`: sign and magnitude with exponent 30, shifted up until the one is
/// at bit 30 and packed; -2^31 is the constant `0xcf000000` (no pack), zero packs as +0.
pub fn floatsisf(k: i32) -> u32 {
    if k == 0 {
        return pack_f(&Fp {
            class: CLASS_ZERO,
            ..Fp::default()
        });
    }
    if k == i32::MIN {
        return 0xcf00_0000;
    }
    let mut frac = k.unsigned_abs();
    let mut exp = 0x1e;
    while frac <= 0x3fff_ffff {
        frac <<= 1;
        exp -= 1;
    }
    pack_f(&Fp {
        class: CLASS_NUMBER,
        sign: (k < 0) as u32,
        exp,
        frac: frac as u64,
    })
}

/// `int __fixsfsi(float x)`: as [`fixdfsi`] (fraction bit 30: `frac >> (30 - exp)`); 0 for zero,
/// NaN and |x| < 1, saturating for infinity and |x| >= 2^31.
pub fn fixsfsi(x: u32) -> i32 {
    let fp = unpack_f(x);
    if fp.class <= CLASS_ZERO {
        return 0;
    }
    let saturate = fp.class == CLASS_INFINITY || {
        if fp.exp < 0 {
            return 0;
        }
        fp.exp >= 31
    };
    if saturate {
        return if fp.sign != 0 { i32::MIN } else { i32::MAX };
    }
    let int = (fp.frac as u32) >> (30 - fp.exp as u32);
    if fp.sign != 0 {
        int.wrapping_neg() as i32
    } else {
        int as i32
    }
}

/// `_fpadd_parts_d` / `_fpadd_parts_f` on memory: the pointer the routine returns and the words
/// it writes into `tmp`. A NaN operand comes back as that operand (`a` first); infinity plus
/// infinity of the other sign is the canonical NaN in memory; an infinity, or a number against a
/// zero, gives the other operand's pointer; zero plus zero copies `a` into `tmp` (16 bytes for
/// the float layout, 24 for the double one) with the signs and-ed; two numbers are added by
/// [`fpadd`] into `tmp` (class, sign, exponent, fraction).
fn fpadd_parts(c: &mut Cpu, a: u32, b: u32, tmp: u32, single: bool) -> u32 {
    let (fa, fb) = if single {
        (read_fp_f(c, a), read_fp_f(c, b))
    } else {
        (read_fp_d(c, a), read_fp_d(c, b))
    };
    if fa.class < CLASS_ZERO {
        return a;
    }
    if fb.class < CLASS_ZERO {
        return b;
    }
    if fa.class == CLASS_INFINITY {
        if fb.class != CLASS_INFINITY || fa.sign == fb.sign {
            return a;
        }
        return if single { THE_NAN_F } else { THE_NAN_D };
    }
    if fb.class == CLASS_INFINITY {
        return b;
    }
    if fb.class == CLASS_ZERO {
        if fa.class != CLASS_ZERO {
            return a;
        }
        if single {
            for off in [0, 4, 8, 12] {
                let w = c.lw(a.wrapping_add(off));
                c.sw(tmp.wrapping_add(off), w);
            }
        } else {
            for off in [0, 8, 0x10] {
                let w = c.ld(a.wrapping_add(off));
                c.sd(tmp.wrapping_add(off), w);
            }
        }
        c.sw(tmp.wrapping_add(FP_SIGN), (fa.sign & fb.sign) as u64);
        return tmp;
    }
    if fa.class == CLASS_ZERO {
        return b;
    }
    let r = fpadd(fa, fb, Fp::default(), single);
    c.sw(tmp.wrapping_add(FP_CLASS), CLASS_NUMBER as u64);
    c.sw(tmp.wrapping_add(FP_SIGN), r.sign as u64);
    c.sw(tmp.wrapping_add(FP_EXP), r.exp as u32 as u64);
    if single {
        c.sw(tmp.wrapping_add(FP_FRAC_F), r.frac);
    } else {
        c.sd(tmp.wrapping_add(FP_FRAC_D), r.frac);
    }
    tmp
}

/// `fp_number_type *_fpadd_parts_d(const fp_number_type *a, const fp_number_type *b,
/// fp_number_type *tmp)`.
pub fn fpadd_parts_d(c: &mut Cpu, a: u32, b: u32, tmp: u32) -> u32 {
    fpadd_parts(c, a, b, tmp, false)
}

/// `fp_number_type *_fpadd_parts_f(const fp_number_type *a, const fp_number_type *b,
/// fp_number_type *tmp)`.
pub fn fpadd_parts_f(c: &mut Cpu, a: u32, b: u32, tmp: u32) -> u32 {
    fpadd_parts(c, a, b, tmp, true)
}

/// `{0.0, -0.0}`: the exact-remainder result by sign (`Zero[sx >> 31]`), at `0x4a0000 - 0x57f8`.
const FMOD_ZERO: u32 = 0x004a_0000 - 0x57f8;

/// `double __ieee754_fmod(double x, double y)` (fdlibm e_fmod.c, on the two 32-bit words): a zero
/// or NaN `y`, or an infinite or NaN `x`, gives `x*y / (x*y)` (three soft-double calls); |x| <
/// |y| gives `x`; |x| == |y| or an exactly zero remainder the signed zero from memory;
/// otherwise both are aligned (the unbiased exponents, subnormals counted down from -1022 or,
/// for a zero high word, -1043 over the low word, then shifted up) and reduced by one
/// subtraction trial per exponent step, the remainder normalized back up and rebuilt, as a
/// subnormal when the exponent falls below -1022, with the sign of `x`.
pub fn ieee754_fmod(c: &mut Cpu, x: u64, y: u64) -> R<u64> {
    let hx0 = (x >> 32) as u32;
    let sx = hx0 & 0x8000_0000;
    let mut hx = (hx0 ^ sx) as i32;
    let mut lx = x as u32;
    let mut hy = ((y >> 32) as u32 & 0x7fff_ffff) as i32;
    let mut ly = y as u32;
    let zero = |c: &mut Cpu| c.ld(FMOD_ZERO + (sx >> 31) * 8);

    // zero or NaN y, infinite or NaN x
    if (hy as u32 | ly) == 0
        || hx > 0x7fef_ffff
        || (hy as u32 | ((ly | ly.wrapping_neg()) >> 31)) > 0x7ff0_0000
    {
        let p = mul(c, x, y)?;
        let q = mul(c, x, y)?;
        return div(c, p, q);
    }
    if hx <= hy {
        if hx < hy || lx < ly {
            return Ok(x);
        }
        if lx == ly {
            return Ok(zero(c));
        }
    }

    // ilogb of both
    let ilogb = |h: i32, l: u32| -> i32 {
        if h > 0xf_ffff {
            return (h >> 20) - 0x3ff;
        }
        let (mut e, mut i) = if h != 0 {
            (-1022, h << 11)
        } else {
            (-1043, l as i32)
        };
        while i > 0 {
            e -= 1;
            i <<= 1;
        }
        e
    };
    let ix = ilogb(hx, lx);
    let mut iy = ilogb(hy, ly);

    // the mantissas with the implicit one (subnormals shifted up; a shift of 32 or more moves
    // the low word into the high one)
    let align = |h: i32, l: u32, e: i32| -> (i32, u32) {
        if e >= -1022 {
            return (0x10_0000 | (h & 0xf_ffff), l);
        }
        let n = -1022 - e;
        let sh = n as u32 & 31;
        if n < 32 {
            (
                (((h as u32) << sh) | (l >> (n.wrapping_neg() as u32 & 31))) as i32,
                l << sh,
            )
        } else {
            ((l << sh) as i32, 0)
        }
    };
    (hx, lx) = align(hx, lx, ix);
    (hy, ly) = align(hy, ly, iy);

    // fixed-point mod: one subtraction trial per exponent step
    let mut n = ix.wrapping_sub(iy);
    loop {
        let step = n;
        n = n.wrapping_sub(1);
        if step == 0 {
            break;
        }
        let hz = hx.wrapping_sub(hy).wrapping_sub((lx < ly) as i32);
        let lz = lx.wrapping_sub(ly);
        if hz < 0 {
            hx = hx.wrapping_shl(1).wrapping_add((lx >> 31) as i32);
            lx <<= 1;
        } else {
            if (hz as u32 | lz) == 0 {
                return Ok(zero(c));
            }
            hx = hz.wrapping_shl(1).wrapping_add((lz >> 31) as i32);
            lx = lz << 1;
        }
    }
    let hz = hx.wrapping_sub(hy).wrapping_sub((lx < ly) as i32);
    let lz = lx.wrapping_sub(ly);
    if hz >= 0 {
        hx = hz;
        lx = lz;
    }
    if (hx as u32 | lx) == 0 {
        return Ok(zero(c));
    }
    // shift up until the implicit one is back
    while hx <= 0xf_ffff {
        hx = hx.wrapping_shl(1).wrapping_add((lx >> 31) as i32);
        lx <<= 1;
        iy -= 1;
    }
    let (h, l);
    if iy >= -1022 {
        h = (hx.wrapping_sub(0x10_0000) as u32) | ((iy.wrapping_add(0x3ff) as u32) << 20);
        l = lx;
    } else {
        // subnormal result
        let n = -1022 - iy;
        let sh = n as u32 & 31;
        let back = n.wrapping_neg() as u32 & 31;
        if n < 21 {
            l = (lx >> sh) | ((hx as u32) << back);
            h = (hx >> sh) as u32;
        } else if n < 32 {
            l = ((hx as u32) << back) | (lx >> sh);
            h = sx;
        } else {
            l = (hx >> sh) as u32;
            h = sx;
        }
    }
    Ok((((h | sx) as u64) << 32) | l as u64)
}

/// `-two54 / zero` folded by the compiler: -inf, at `0x4a0000 - 0x5770`.
const LOG10_NEG_INF: u32 = 0x004a_0000 - 0x5770;
/// `__ieee754_log` as called by `log10` (the second copy, [`ieee754_log_2`]).
const IEEE754_LOG_2: u32 = 0x0041_f3a8;
/// `log10_2lo`, `ivln10` and `log10_2hi` as the compiler built them in `a1`.
const LOG10_2LO: u64 = (((((0xf567u64 << 16) | 0xfbcc) << 17) | 0x8f89) << 13) | 0xb36;
const IVLN10: u64 = (((((0xff6fu64 << 18) | 0xb7b1) << 17) | 0xa4dc) << 11) | 0x50e;
const LOG10_2HI: u64 = ((((0xff4du64 << 19) | 0x826a) << 19) | 0x9f60) << 8;

/// `double __ieee754_log10(double x)` (fdlibm e_log10.c): log10(+-0) = -inf (from memory),
/// log10(x < 0) = (x - x) / 0, a subnormal x is scaled up by 2^54 (k = -54), inf or NaN gives
/// x + x; otherwise `x = 2^k * m` with m in [1, 2) (or [0.5, 1) for negative k, `i` = the sign
/// of k), `y = k + i` and the result is `y * log10_2lo + ivln10 * log(m)` plus `y * log10_2hi`.
/// Every operation is a call of the soft-double routine in the old body's operand order.
pub fn ieee754_log10(c: &mut Cpu, x: u64) -> R<u64> {
    let mut x = x;
    let mut hx = (x >> 32) as i32;
    let lx = x as u32;
    let mut k: i32 = 0;
    if hx <= 0xf_ffff {
        if (hx as u32 & 0x7fff_ffff) | lx == 0 {
            return Ok(c.ld(LOG10_NEG_INF));
        }
        if hx < 0 {
            let d = sub(c, x, x)?;
            return div(c, d, 0);
        }
        k = -54;
        x = mul(c, x, LOG_TWO54)?;
        hx = (x >> 32) as i32;
    }
    if hx > 0x7fef_ffff {
        return add(c, x, x);
    }
    k = k.wrapping_sub(0x3ff).wrapping_add(hx >> 20);
    let i = (k as u32) >> 31;
    let hm = (hx as u32 & 0xf_ffff) | ((0x3ff - i) << 20);
    let y = dfloatsidf(c, k.wrapping_add(i as i32))?;
    x = (x & 0xffff_ffff) | ((hm as u64) << 32);
    let l = dcall(c, IEEE754_LOG_2, x, 0)?;
    let lo = mul(c, y, LOG10_2LO)?;
    let t = mul(c, l, IVLN10)?;
    let z = add(c, lo, t)?;
    let hi = mul(c, y, LOG10_2HI)?;
    add(c, z, hi)
}

// ------------------------------------------------------------------------------------------
// Register adapters.

/// Run a typed body that makes guest calls as the register-level function it replaces: the
/// result goes to `v0`, `ra` survives the calls, the function returns. An unwound body leaves
/// the machine as it is.
fn adapt64(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> R<u64>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn set_v0_64(c: &mut Cpu, v: u64) {
    c.g[V0][0] = v;
    abi::ret(c);
}

fn set_v0_32(c: &mut Cpu, v: u32) {
    abi::set_ret(c, v);
    abi::ret(c);
}

fn set_f0(c: &mut Cpu, bits: u32) {
    c.f[0] = bits;
    abi::ret(c);
}

fn arg64(c: &Cpu, i: usize) -> u64 {
    abi::arg64(c, i)
}

fn udivdi3_a(c: &mut Cpu) {
    set_v0_64(c, udivdi3(arg64(c, 0), arg64(c, 1)));
}
fn umoddi3_a(c: &mut Cpu) {
    set_v0_64(c, umoddi3(arg64(c, 0), arg64(c, 1)));
}
fn divdi3_a(c: &mut Cpu) {
    set_v0_64(c, divdi3(arg64(c, 0) as i64, arg64(c, 1) as i64) as u64);
}
fn moddi3_a(c: &mut Cpu) {
    set_v0_64(c, moddi3(arg64(c, 0) as i64, arg64(c, 1) as i64) as u64);
}
fn hi0bits_a(c: &mut Cpu) {
    set_v0_32(c, hi0bits(abi::arg(c, 0)));
}
fn lo0bits_a(c: &mut Cpu) {
    adapt(c, lo0bits_a_entry)
}

fn lo0bits_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lo0bits(c, a.w(0))))
}
fn cmpdf2_a(c: &mut Cpu) {
    set_v0_32(c, cmpdf2(arg64(c, 0), arg64(c, 1)) as u32);
}
fn cmpsf2_a(c: &mut Cpu) {
    set_v0_32(c, cmpsf2(c.f[12], c.f[13]) as u32);
}
fn negdf2_a(c: &mut Cpu) {
    set_v0_64(c, negdf2(arg64(c, 0)));
}
fn negsf2_a(c: &mut Cpu) {
    set_f0(c, negsf2(c.f[12]));
}
fn make_dp_a(c: &mut Cpu) {
    let v = make_dp(
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2) as i32,
        arg64(c, 3),
    );
    set_v0_64(c, v);
}
fn make_fp_a(c: &mut Cpu) {
    let v = make_fp(
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2) as i32,
        abi::arg(c, 3),
    );
    set_f0(c, v);
}
fn truncdfsf2_a(c: &mut Cpu) {
    set_f0(c, truncdfsf2(arg64(c, 0)));
}
fn extendsfdf2_a(c: &mut Cpu) {
    set_v0_64(c, extendsfdf2(abi::farg(c, 0).0));
}
fn muldf3_a(c: &mut Cpu) {
    adapt(c, muldf3_a_entry)
}

fn muldf3_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(muldf3(c, a.d(0), a.d(1))))
}
fn fixdfdi_a(c: &mut Cpu) {
    adapt64(c, |c| fixdfdi(c, arg64(c, 0)));
}
fn fixunsdfdi_a(c: &mut Cpu) {
    adapt64(c, |c| fixunsdfdi(c, arg64(c, 0)));
}
fn ieee754_log_2_a(c: &mut Cpu) {
    adapt64(c, |c| ieee754_log_2(c, arg64(c, 0)));
}

/// `void __unpack_d(const double *src, fp_number_type *dst)` (0x411c38): writes the fields the
/// old body wrote and no others (zero and infinity leave the exponent and fraction words as
/// they were, a NaN the exponent).
fn unpack_d_a(c: &mut Cpu) {
    let src = abi::arg(c, 0);
    let dst = abi::arg(c, 1);
    let fp = unpack_d(c.ld(src));
    c.sw(dst.wrapping_add(FP_SIGN), fp.sign as u64);
    match fp.class {
        CLASS_NUMBER => {
            c.sd(dst.wrapping_add(FP_FRAC_D), fp.frac);
            c.sw(dst.wrapping_add(FP_EXP), fp.exp as u32 as u64);
        }
        CLASS_SNAN | CLASS_QNAN => c.sd(dst.wrapping_add(FP_FRAC_D), fp.frac),
        _ => {}
    }
    c.sw(dst.wrapping_add(FP_CLASS), fp.class as u64);
    abi::ret(c);
}

/// `double __pack_d(const fp_number_type *src)` (0x411b08).
fn pack_d_a(c: &mut Cpu) {
    let fp = read_fp_d(c, abi::arg(c, 0));
    set_v0_64(c, pack_d(&fp));
}

/// Like [`adapt64`], for a float result (`f0`).
fn adapt_f0(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> R<u32>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        c.f[0] = v;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fpcmp_parts_d_a(c: &mut Cpu) {
    let v = fpcmp_parts_d(c, abi::arg(c, 0), abi::arg(c, 1));
    set_v0_32(c, v as u32);
}
fn floatsidf_a(c: &mut Cpu) {
    set_v0_64(c, floatsidf(abi::arg(c, 0) as i32));
}
fn fixunsdfsi_a(c: &mut Cpu) {
    set_v0_32(c, fixunsdfsi(arg64(c, 0)));
}
fn fixdfsi_a(c: &mut Cpu) {
    set_v0_32(c, fixdfsi(arg64(c, 0)) as u32);
}
fn fixunssfsi_a(c: &mut Cpu) {
    set_v0_32(c, fixunssfsi(abi::farg(c, 0).0));
}
fn pack_f_a(c: &mut Cpu) {
    let fp = read_fp_f(c, abi::arg(c, 0));
    set_f0(c, pack_f(&fp));
}
fn floatdidf_a(c: &mut Cpu) {
    adapt64(c, |c| floatdidf(c, arg64(c, 0) as i64));
}
fn adddf3_a(c: &mut Cpu) {
    adapt(c, adddf3_a_entry)
}

fn adddf3_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(adddf3(c, a.d(0), a.d(1))))
}
fn subdf3_a(c: &mut Cpu) {
    adapt(c, subdf3_a_entry)
}

fn subdf3_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(subdf3(c, a.d(0), a.d(1))))
}
fn divdf3_a(c: &mut Cpu) {
    adapt(c, divdf3_a_entry)
}

fn divdf3_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(divdf3(c, a.d(0), a.d(1))))
}
fn addsf3_a(c: &mut Cpu) {
    let (a, b) = (c.f[12], c.f[13]);
    let v = addsf3(c, a, b);
    set_f0(c, v);
}
fn subsf3_a(c: &mut Cpu) {
    let (a, b) = (c.f[12], c.f[13]);
    let v = subsf3(c, a, b);
    set_f0(c, v);
}
fn mulsf3_a(c: &mut Cpu) {
    let (a, b) = (c.f[12], c.f[13]);
    let v = mulsf3(c, a, b);
    set_f0(c, v);
}
fn divsf3_a(c: &mut Cpu) {
    let (a, b) = (c.f[12], c.f[13]);
    let v = divsf3(c, a, b);
    set_f0(c, v);
}
fn kernel_tanf_a(c: &mut Cpu) {
    let (x, y, iy) = (c.f[12], c.f[13], abi::arg(c, 0) as i32);
    adapt_f0(c, |c| kernel_tanf(c, x, y, iy));
}
fn ieee754_expf_a(c: &mut Cpu) {
    let x = c.f[12];
    let v = ieee754_expf(c, x);
    set_f0(c, v);
}
fn ieee754_logf_a(c: &mut Cpu) {
    let x = c.f[12];
    let v = ieee754_logf(c, x);
    set_f0(c, v);
}
fn ieee754_fmodf_a(c: &mut Cpu) {
    let (x, y) = (c.f[12], c.f[13]);
    let v = ieee754_fmodf(c, x, y);
    set_f0(c, v);
}
fn ieee754_log_a(c: &mut Cpu) {
    adapt64(c, |c| ieee754_log(c, arg64(c, 0)));
}

fn fpcmp_parts_f_a(c: &mut Cpu) {
    let v = fpcmp_parts_f(c, abi::arg(c, 0), abi::arg(c, 1));
    set_v0_32(c, v as u32);
}
fn floatsisf_a(c: &mut Cpu) {
    let v = floatsisf(abi::arg(c, 0) as i32);
    set_f0(c, v);
}
fn fixsfsi_a(c: &mut Cpu) {
    set_v0_32(c, fixsfsi(c.f[12]) as u32);
}
fn fpadd_parts_d_a(c: &mut Cpu) {
    adapt(c, fpadd_parts_d_a_entry)
}

fn fpadd_parts_d_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fpadd_parts_d(c, a.w(0), a.w(1), a.w(2))))
}
fn fpadd_parts_f_a(c: &mut Cpu) {
    adapt(c, fpadd_parts_f_a_entry)
}

fn fpadd_parts_f_a_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fpadd_parts_f(c, a.w(0), a.w(1), a.w(2))))
}
fn ieee754_fmod_a(c: &mut Cpu) {
    adapt64(c, |c| ieee754_fmod(c, arg64(c, 0), arg64(c, 1)));
}
fn ieee754_log10_a(c: &mut Cpu) {
    adapt64(c, |c| ieee754_log10(c, arg64(c, 0)));
}

/// The replacements of this unit: (address, register adapter, name).
/// __hi0bits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_hi0bits_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420830;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(hi0bits_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_v0_32(c, hi0bits(x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __lo0bits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lo0bits_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004208b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(lo0bits_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let n = lo0bits(c, x0);
        set_v0_32(c, n);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __fixunssfsi called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fixunssfsi_a(c: &mut Cpu, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004139f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fixunssfsi_a)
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
        set_v0_32(c, fixunssfsi(ssx3_game_base::ps2f::FpuF32(f0).0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_1538, udivdi3_a, "__udivdi3"),
    (0x0041_2500, cmpdf2_a, "__cmpdf2"),
    (0x0041_2740, negdf2_a, "__negdf2"),
    (0x0041_2778, make_dp_a, "__make_dp"),
    (0x0041_27a8, truncdfsf2_a, "__truncdfsf2"),
    (0x0040_fcb0, divdi3_a, "__divdi3"),
    (0x0041_f3a8, ieee754_log_2_a, "__ieee754_log_2"),
    (0x0042_d470, moddi3_a, "__moddi3"),
    (0x0041_3860, cmpsf2_a, "__cmpsf2"),
    (0x0041_3a90, negsf2_a, "__negsf2"),
    (0x0041_3ac8, make_fp_a, "__make_fp"),
    (0x0041_3af8, extendsfdf2_a, "__extendsfdf2"),
    (0x0042_0830, hi0bits_a, "__hi0bits"),
    (0x0042_08b8, lo0bits_a, "__lo0bits"),
    (0x0042_d320, fixdfdi_a, "__fixdfdi"),
    (0x0042_d380, fixunsdfdi_a, "__fixunsdfdi"),
    (0x0042_dad8, umoddi3_a, "__umoddi3"),
    (0x0041_1c38, unpack_d_a, "__unpack_d"),
    (0x0041_1b08, pack_d_a, "__pack_d"),
    (0x0041_1fd8, muldf3_a, "__muldf3"),
    (0x0040_f5a8, kernel_tanf_a, "__kernel_tanf"),
    (0x0041_23e8, fpcmp_parts_d_a, "__fpcmp_parts_d"),
    (0x0041_2550, floatsidf_a, "__floatsidf"),
    (0x0040_e048, ieee754_expf_a, "__ieee754_expf"),
    (0x0040_e550, ieee754_logf_a, "__ieee754_logf"),
    (0x0041_26a0, fixunsdfsi_a, "__fixunsdfsi"),
    (0x0041_3068, unpack_f_a, "__unpack_f"),
    (0x0041_1438, floatdidf_a, "__floatdidf"),
    (0x0041_1f70, subdf3_a, "__subdf3"),
    (0x0041_39f8, fixunssfsi_a, "__fixunssfsi"),
    (0x0041_1f18, adddf3_a, "__adddf3"),
    (0x0041_2280, divdf3_a, "__divdf3"),
    (0x0041_2608, fixdfsi_a, "__fixdfsi"),
    (0x0040_db58, ieee754_log_a, "__ieee754_log"),
    (0x0040_e300, ieee754_fmodf_a, "__ieee754_fmodf"),
    (0x0041_2f58, pack_f_a, "__pack_f"),
    (0x0041_3330, addsf3_a, "__addsf3"),
    (0x0041_3388, subsf3_a, "__subsf3"),
    (0x0041_33f0, mulsf3_a, "__mulsf3"),
    (0x0041_35e8, divsf3_a, "__divsf3"),
    (0x0041_3748, fpcmp_parts_f_a, "__fpcmp_parts_f"),
    (0x0041_38b0, floatsisf_a, "__floatsisf"),
    (0x0041_3968, fixsfsi_a, "__fixsfsi"),
    (0x0041_ef50, ieee754_fmod_a, "__ieee754_fmod"),
    (0x0041_f9d8, ieee754_log10_a, "__ieee754_log10"),
    (0x0041_1cd8, fpadd_parts_d_a, "_fpadd_parts_d"),
    (0x0041_30f8, fpadd_parts_f_a, "_fpadd_parts_f"),
];

// =============================================================================================
// Tests: each adapter against the generated twin at the boundary (`boundary_mapped`): the guest
// calls, the RAM outside the stack window, and the result, which the wrappers store in RAM
// (`v0` as 32 or 64 bits, or `f0`). Inputs are edge values: zeros, denormals, infinities, NaNs
// (quiet and signalling), +-1, powers of two, exact halves and rounding ties, exponents at both
// ends, the 64-bit limits and random bits.
//
// `unpack_d`, `pack_d`, `muldf3`, the compares and the float conversions run their old callees
// (`__unpack_*`, `__pack_*`, `__fpcmp_parts_*`, `__muldi3`, `__make_*`) for real on the old side
// and not at all on the typed side: `inner` drops those calls from the old side's log. The
// functions that call the other soft-double routines (`fixdfdi`, `fixunsdfdi`,
// `ieee754_log_2`) keep every call (same targets, same arguments); those callees are real code
// on both sides.
//
// Not reachable by any fixture: the `high > u64::MAX >> 3` loop of `muldf3` (the product of two
// unpacked fractions is below 2^122, so the high word is below 2^58).
// `unpack_f`, `pack_f` and `fpcmp` are covered through their callers (`negsf2`, `cmpsf2`,
// `make_fp`, `truncdfsf2`, `extendsfdf2`).
// The 64-bit divisions are compared with `d = 0` in one seed in eight and with `n1 = 0xfffffffe`
// (where the intentional division by zero hits a digit estimate whose precondition fails).
// =============================================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{Map, MapFn, boundary_mapped};
    use crate::difftest::{DATA, Rng, scramble};
    use ssx3_ee_rt::cpu::sx;

    /// Where the wrappers store the observed result.
    const RES: u32 = DATA + 0xf000;
    const SRC: u32 = DATA + 0x100;
    const DST: u32 = DATA + 0x200;

    const SEEDS: u32 = 600;

    /// Which result the wrappers store.
    const V64: u8 = 0;
    const V32: u8 = 1;
    const F0: u8 = 2;
    const NONE: u8 = 3;

    fn observe(c: &mut Cpu, kind: u8) {
        match kind {
            V64 => {
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
            V32 => {
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
            F0 => {
                let v = c.f[0];
                c.bus.write32(RES, v);
            }
            _ => {}
        }
    }

    macro_rules! pair {
        ($new:ident, $adapter:path, $kind:expr) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                observe(c, $kind);
            }
        };
    }

    fn keep(_: &mut Cpu, _: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// The register-level helpers the old bodies called for what the typed side does inline.
    fn inner(_: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0041_1c38 | 0x0041_1b08 | 0x0041_14d0 | 0x0041_23e8 | 0x0041_3068 | 0x0041_2f58
            | 0x0041_3748 | 0x0041_2778 | 0x0041_3ac8 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    fn rng(seed: u32, salt: u64) -> Rng {
        let mut r = Rng((seed as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ salt);
        r.next_u32();
        r.next_u32();
        r
    }

    fn r64(r: &mut Rng) -> u64 {
        let hi = r.next_u32() as u64;
        (hi << 32) | r.next_u32() as u64
    }

    /// Scrambled registers, the generated body's entry as `pc`.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = rng(seed, entry as u64);
        scramble(c, &mut r);
        c.pc = entry;
        r
    }

    /// A double bit pattern biased to the edges.
    fn edge_f64(r: &mut Rng) -> u64 {
        let sign = (r.next_u32() as u64 & 1) << 63;
        let frac = r64(r) & (u64::MAX >> 12);
        let e = r.next_u32() as u64;
        let sh = r.next_u32() % 64;
        let any = r64(r);
        match r.next_u32() % 20 {
            0 => sign,
            1 => sign | frac,                            // zero exponent: flushed
            2 => sign | (0x7ffu64 << 52),                // infinity
            3 => sign | (0x7ffu64 << 52) | frac | 1,     // NaN
            4 => sign | (0x7ffu64 << 52) | (1u64 << 51), // quiet NaN
            5 => sign | (0x3ffu64 << 52),                // 1.0
            6 => sign | ((0x3ff + e % 70 - 35) << 52),   // powers of two
            7 => sign | ((0x3ff + e % 70 - 35) << 52) | (1u64 << 51), // 1.5 * 2^n
            8 => sign | (1u64 << 52),                    // the smallest normal
            9 => sign | (0x7feu64 << 52) | frac,         // the largest exponent
            10 => sign | ((1 + e % 4) << 52) | frac,     // tiny exponents
            11 => sign | ((0x3ff + e % 8) << 52) | (frac & 0xff), // few bits set
            12 => sign | ((0x3ff + e % 8) << 52) | (frac & !0xff_ffffu64), // few low bits
            13 => ((any >> sh) as f64).to_bits() | sign, // integers
            14 => sign | ((0x3ff + e % 70) << 52) | (frac & !0x7u64), // large values
            15 => sign | ((0x3ff - e % 70) << 52) | frac,
            16 => sign | ((0x3ff + e % 3) << 52) | (frac | 0xfff),
            _ => sign | ((e % 0x7ff) << 52) | frac,
        }
    }

    /// A float bit pattern biased to the edges.
    fn edge_f32(r: &mut Rng) -> u32 {
        let sign = (r.next_u32() & 1) << 31;
        let frac = r.next_u32() & 0x7f_ffff;
        let e = r.next_u32();
        match r.next_u32() % 16 {
            0 => sign,
            1 => sign | frac,
            2 => sign | 0x7f80_0000,
            3 => sign | 0x7f80_0000 | frac | 1,
            4 => sign | 0x7f80_0000 | 0x10_0000, // this build's quiet bit
            5 => sign | 0x3f80_0000,
            6 => sign | ((0x7f + e % 60 - 30) << 23),
            7 => sign | ((0x7f + e % 60 - 30) << 23) | 0x40_0000,
            8 => sign | 0x0080_0000,
            9 => sign | (0xfe << 23) | frac,
            10 => sign | ((1 + e % 4) << 23) | frac,
            11 => sign | ((0x7f + e % 8) << 23) | (frac & 0x7f), // ties and near-ties
            12 => sign | ((0x7f + e % 8) << 23) | (frac & 0x7f) | 0x40,
            _ => sign | ((e % 0xff) << 23) | frac,
        }
    }

    /// A 64-bit integer biased to the edges.
    fn edge_u64(r: &mut Rng) -> u64 {
        let a = r64(r);
        let k = r.next_u32() % 64;
        match r.next_u32() % 20 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => u64::MAX,
            4 => i64::MIN as u64,
            5 => i64::MAX as u64,
            6 => 1 << 32,
            7 => (1 << 32) - 1,
            8 => (1 << 32) + 1,
            9 => 0xffff_fffe_0000_0000 | (a & 0xffff_ffff),
            10 => 0xffff_fffe_ffff_ffff,
            11 => a >> k,
            12 => (a >> k).wrapping_neg(),
            13 => 1u64 << k,
            14 => (1u64 << k).wrapping_sub(1),
            15 => a & 0xffff_ffff,
            16 => (a & 0xffff) << 16,
            17 => 0x8000_0000,
            _ => a,
        }
    }

    /// Run one pair over `SEEDS` seeds with `setup(c, rng, seed)` after `base`.
    fn run(new: fn(&mut Cpu), entry: u32, map: MapFn, setup: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        boundary_mapped(
            new,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, entry);
                setup(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// Two doubles in `a0`/`a1`, the second equal to, or one ulp from, the first in some seeds.
    fn two_doubles(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let a = edge_f64(r);
        let b = match seed % 5 {
            0 => a,
            1 => a ^ (1 << 63),
            2 => a.wrapping_add(1),
            _ => edge_f64(r),
        };
        c.g[A0][0] = a;
        c.g[A1][0] = b;
    }

    fn two_floats(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let a = edge_f32(r);
        let b = match seed % 5 {
            0 => a,
            1 => a ^ (1 << 31),
            2 => a.wrapping_add(1),
            _ => edge_f32(r),
        };
        c.f[12] = a;
        c.f[13] = b;
    }

    /// `__clz_tab` (libgcc's `count_leading_zeros` reads the bit length of a byte from it; the
    /// test machine's RAM starts empty, which would make the old bodies normalize wrongly).
    fn clz_tab(c: &mut Cpu) {
        // Each routine has its own copy of the table (`0x4a0000 - off`).
        for off in [0x6860u32, 0x6960, 0x51e8, 0x50e8] {
            for i in 0..256u32 {
                c.bus
                    .write8(0x004a_0000 - off + i, (32 - i.leading_zeros()) as u8);
            }
        }
    }

    fn two_ints(c: &mut Cpu, r: &mut Rng, seed: u32) {
        clz_tab(c);
        let n = edge_u64(r);
        let d = if seed % 8 == 0 { 0 } else { edge_u64(r) };
        c.g[A0][0] = n;
        c.g[A1][0] = d;
    }

    // ---------------------------------------------------------------- 64-bit division

    pair!(n_udiv, udivdi3_a, V64);
    #[test]
    fn udivdi3_matches() {
        run(n_udiv, 0x0041_1538, keep, &two_ints);
    }

    pair!(n_umod, umoddi3_a, V64);
    #[test]
    fn umoddi3_matches() {
        run(n_umod, 0x0042_dad8, keep, &two_ints);
    }

    pair!(n_div, divdi3_a, V64);
    #[test]
    fn divdi3_matches() {
        run(n_div, 0x0040_fcb0, keep, &two_ints);
    }

    pair!(n_mod, moddi3_a, V64);
    #[test]
    fn moddi3_matches() {
        run(n_mod, 0x0042_d470, keep, &two_ints);
    }

    // ---------------------------------------------------------------- dtoa bit helpers

    pair!(n_hi0, hi0bits_a, V32);
    #[test]
    fn hi0bits_matches() {
        run(n_hi0, 0x0042_0830, keep, &|c, r, _| {
            let x = match r.next_u32() % 6 {
                0 => 0,
                1 => 1u32 << (r.next_u32() % 32),
                2 => u32::MAX >> (r.next_u32() % 32),
                _ => r.next_u32() >> (r.next_u32() % 32),
            };
            c.g[A0][0] = sx(x);
        });
    }

    pair!(n_lo0, lo0bits_a, V32);
    #[test]
    fn lo0bits_matches() {
        run(n_lo0, 0x0042_08b8, keep, &|c, r, _| {
            let x = match r.next_u32() % 7 {
                0 => 0,
                1 => 1u32 << (r.next_u32() % 32),
                2 => u32::MAX << (r.next_u32() % 32),
                3 => r.next_u32() | 1,
                _ => r.next_u32() << (r.next_u32() % 32),
            };
            c.bus.write32(SRC, x);
            c.g[A0][0] = SRC as u64;
        });
    }

    // ---------------------------------------------------------------- unpack / pack

    pair!(n_unpack, unpack_d_a, NONE);
    #[test]
    fn unpack_d_matches() {
        run(n_unpack, 0x0041_1c38, keep, &|c, r, _| {
            let v = edge_f64(r);
            c.bus.write64(SRC, v);
            for i in 0..12 {
                let w = r.next_u32();
                c.bus.write32(DST + 4 * i, w);
            }
            c.g[A0][0] = SRC as u64;
            c.g[A1][0] = DST as u64;
        });
    }

    pair!(n_pack, pack_d_a, V64);
    #[test]
    fn pack_d_matches() {
        run(n_pack, 0x0041_1b08, keep, &|c, r, seed| {
            let class = match r.next_u32() % 9 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 4,
                4 => 0xffff_fff0,
                5 => 7,
                _ => 3,
            };
            let sign = match r.next_u32() % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => r.next_u32(),
            };
            let exp = match r.next_u32() % 12 {
                0 => -1022i32,
                1 => -1023,
                2 => 1023,
                3 => 1024,
                4 => -1022 - (r.next_u32() % 70) as i32,
                5 => i32::MIN,
                6 => i32::MAX,
                7 => 0,
                _ => (r.next_u32() % 2100) as i32 - 1060,
            };
            let a = r64(r);
            let frac = match seed % 8 {
                0 => 0,
                1 => (1u64 << 60) | (a & ((1 << 60) - 1)),
                // a tie with bit 8 clear / set
                2 => (1u64 << 60) | (a & ((1 << 52) - 1) & !0x1ffu64) | 0x80,
                3 => (1u64 << 60) | (a & ((1 << 52) - 1) & !0x1ffu64) | 0x180,
                // near the carry out of bit 60
                4 => ((u64::MAX >> 3) & !0xffu64) | 0x80 | (r.next_u32() as u64 & 0x100),
                5 => (u64::MAX >> 3) - (r.next_u32() % 0x100) as u64,
                6 => a,
                _ => (1u64 << 60) | (a & 0xff) | ((a >> 16) & 0xffff_ff00),
            };
            c.bus.write32(SRC, class);
            c.bus.write32(SRC + 4, sign);
            c.bus.write32(SRC + 8, exp as u32);
            c.bus.write64(SRC + 0x10, frac);
            c.g[A0][0] = SRC as u64;
        });
    }

    // ---------------------------------------------------------------- double arithmetic

    pair!(n_cmpdf2, cmpdf2_a, V32);
    #[test]
    fn cmpdf2_matches() {
        run(n_cmpdf2, 0x0041_2500, inner, &two_doubles);
    }

    pair!(n_negdf2, negdf2_a, V64);
    #[test]
    fn negdf2_matches() {
        run(n_negdf2, 0x0041_2740, inner, &|c, r, _| {
            c.g[A0][0] = edge_f64(r);
        });
    }

    pair!(n_make_dp, make_dp_a, V64);
    #[test]
    fn make_dp_matches() {
        run(n_make_dp, 0x0041_2778, inner, &|c, r, seed| {
            c.g[A0][0] = (seed % 6) as u64;
            c.g[A1][0] = r.next_u32() as u64 & 1;
            c.g[A2][0] = sx((r.next_u32() % 2200).wrapping_sub(1100));
            let m = match seed % 4 {
                0 => (1u64 << 60) | (r64(r) & ((1 << 60) - 1)),
                1 => (1u64 << 60) | 0x80 | (r.next_u32() as u64 & 0x100),
                2 => 0,
                _ => r64(r),
            };
            c.g[A3][0] = m;
        });
    }

    pair!(n_trunc, truncdfsf2_a, F0);
    #[test]
    fn truncdfsf2_matches() {
        run(n_trunc, 0x0041_27a8, inner, &|c, r, seed| {
            let v = if seed % 3 == 0 {
                // doubles that are floats, and their neighbours
                let f = edge_f32(r);
                let d = f32::from_bits(f) as f64;
                d.to_bits() ^ (r.next_u32() as u64 & 3)
            } else {
                edge_f64(r)
            };
            c.g[A0][0] = v;
        });
    }

    pair!(n_mul, muldf3_a, V64);
    #[test]
    fn muldf3_matches() {
        run(n_mul, 0x0041_1fd8, inner, &|c, r, seed| {
            // `__thenan_df` is read from guest memory by the infinity-times-zero path.
            c.bus.write32(0x0052_adc0, 1);
            c.bus.write32(0x0052_adc4, 0);
            c.bus.write32(0x0052_adc8, 0);
            c.bus.write64(0x0052_add0, 1 << 59);
            let a = edge_f64(r);
            let b = match seed % 4 {
                0 => a,
                1 => (edge_f64(r) & !(1u64 << 63)) | (a & (1u64 << 63)),
                _ => edge_f64(r),
            };
            c.g[A0][0] = a;
            c.g[A1][0] = b;
        });
    }

    // ---------------------------------------------------------------- float conversions

    pair!(n_cmpsf2, cmpsf2_a, V32);
    #[test]
    fn cmpsf2_matches() {
        run(n_cmpsf2, 0x0041_3860, inner, &two_floats);
    }

    pair!(n_negsf2, negsf2_a, F0);
    #[test]
    fn negsf2_matches() {
        run(n_negsf2, 0x0041_3a90, inner, &|c, r, _| {
            c.f[12] = edge_f32(r);
        });
    }

    pair!(n_make_fp, make_fp_a, F0);
    #[test]
    fn make_fp_matches() {
        run(n_make_fp, 0x0041_3ac8, inner, &|c, r, seed| {
            c.g[A0][0] = (seed % 6) as u64;
            c.g[A1][0] = r.next_u32() as u64 & 1;
            c.g[A2][0] = sx((r.next_u32() % 330).wrapping_sub(165));
            let m = match seed % 5 {
                0 => 0x4000_0000 | (r.next_u32() & 0x3fff_ffff),
                1 => 0x4000_0000 | 0x40 | (r.next_u32() & 0x80),
                2 => 0,
                3 => 0x7fff_ffc0 | (r.next_u32() & 0x80),
                _ => r.next_u32(),
            };
            c.g[A3][0] = sx(m);
        });
    }

    pair!(n_extend, extendsfdf2_a, V64);
    #[test]
    fn extendsfdf2_matches() {
        run(n_extend, 0x0041_3af8, inner, &|c, r, _| {
            c.f[12] = edge_f32(r);
        });
    }

    // ---------------------------------------------------------------- double to 64-bit integer

    pair!(n_fixdfdi, fixdfdi_a, V64);
    #[test]
    fn fixdfdi_matches() {
        run(n_fixdfdi, 0x0042_d320, keep, &|c, r, _| {
            c.g[A0][0] = edge_f64(r);
        });
    }

    pair!(n_fixunsdfdi, fixunsdfdi_a, V64);
    #[test]
    fn fixunsdfdi_matches() {
        run(n_fixunsdfdi, 0x0042_d380, keep, &|c, r, _| {
            c.g[A0][0] = edge_f64(r);
        });
    }

    // ---------------------------------------------------------------- log

    pair!(n_log, ieee754_log_2_a, V64);
    #[test]
    fn ieee754_log_2_matches() {
        run(n_log, 0x0041_f3a8, keep, &|c, r, seed| {
            // -inf comes from the .lit pool word the body reads.
            c.bus.write64(LOG_NEG_INF, 0xfff0_0000_0000_0000);
            let frac = r64(r) & (u64::MAX >> 12);
            let e = r.next_u32() as u64;
            let sign = (r.next_u32() as u64 & 1) << 63;
            let v = match seed % 10 {
                // 1 + f with |f| < 2^-20 (the short series), both sides of 1
                0 => (0x3ffu64 << 52) | (frac >> 34),
                1 => (0x3feu64 << 52) | ((u64::MAX >> 12) - (frac >> 34)),
                // around sqrt(2): the halve-and-bump path
                2 => (0x3ffu64 << 52) | (0x6a09e_667f_3bccu64 + (frac >> 50)),
                3 => (0x3ffu64 << 52) | (0x6a09e_667f_3bccu64 - (frac >> 50)),
                // +-0 and tiny denormals (flushed to zero by the soft routines' inputs)
                4 => sign | (frac >> 49),
                // negative
                5 => (1u64 << 63) | ((0x3ff + e % 30) << 52) | frac,
                // a subnormal
                6 => frac >> 12,
                // inf and NaN
                7 => (0x7ffu64 << 52) | if e & 1 == 1 { frac } else { 0 },
                // ordinary positives, any exponent
                _ => ((e % 0x7fe + 1) << 52) | frac,
            };
            c.g[A0][0] = v;
        });
    }

    // ================================================================ list softfp-2

    /// `__thenan_df` and `__thenan_sf`: the canonical NaN operands read from memory by the
    /// infinity paths.
    fn the_nans(c: &mut Cpu) {
        c.bus.write32(0x0052_adc0, 1);
        c.bus.write32(0x0052_adc4, 0);
        c.bus.write32(0x0052_adc8, 0);
        c.bus.write64(0x0052_add0, 1 << 59);
        c.bus.write32(0x0052_add8, 1);
        c.bus.write32(0x0052_addc, 0);
        c.bus.write32(0x0052_ade0, 0);
        c.bus.write32(0x0052_ade4, 0x10_0000);
    }

    /// `inner` plus the unpacked-number adders the typed bodies do inline.
    fn inner_add(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0041_1cd8 | 0x0041_30f8 => Map::Drop(0),
            _ => inner(c, r),
        }
    }

    /// Two doubles for the adders and the divider: equal, opposite, one ulp apart, nearly
    /// cancelling, exponents a few steps or far apart, and random.
    fn doubles_pair(c: &mut Cpu, r: &mut Rng, seed: u32) {
        the_nans(c);
        let a = edge_f64(r);
        let low = r.next_u32() as u64 % 3;
        let frac = r64(r) & (u64::MAX >> 12);
        let ea = (a >> 52) & 0x7ff;
        let d = r.next_u32() as u64 % 140;
        let b = match seed % 9 {
            0 => a,
            1 => a ^ (1 << 63),
            2 => a.wrapping_add(1),
            3 => (a ^ (1 << 63)).wrapping_add(1 + low),
            4 => a.wrapping_sub(1 + low) ^ (1 << 63),
            5 => a ^ (r64(r) & 0xffff),
            6 => (a & (1 << 63)) | (((ea + d).wrapping_sub(70) & 0x7ff) << 52) | frac,
            7 => {
                (((ea + d).wrapping_sub(70) & 0x7ff) << 52)
                    | frac
                    | ((r.next_u32() as u64 & 1) << 63)
            }
            _ => edge_f64(r),
        };
        c.g[A0][0] = a;
        c.g[A1][0] = b;
    }

    fn floats_pair(c: &mut Cpu, r: &mut Rng, seed: u32) {
        the_nans(c);
        let a = edge_f32(r);
        let low = r.next_u32() % 3;
        let frac = r.next_u32() & 0x7f_ffff;
        let ea = (a >> 23) & 0xff;
        let d = r.next_u32() % 70;
        let b = match seed % 9 {
            0 => a,
            1 => a ^ (1 << 31),
            2 => a.wrapping_add(1),
            3 => (a ^ (1 << 31)).wrapping_add(1 + low),
            4 => a.wrapping_sub(1 + low) ^ (1 << 31),
            5 => a ^ (r.next_u32() & 0xff),
            6 => (a & (1 << 31)) | (((ea + d).wrapping_sub(35) & 0xff) << 23) | frac,
            7 => (((ea + d).wrapping_sub(35) & 0xff) << 23) | frac | ((r.next_u32() & 1) << 31),
            _ => edge_f32(r),
        };
        c.f[12] = a;
        c.f[13] = b;
    }

    /// A double around the integer range: |x| < 1 up to 2^35, boundaries 2^31 and 2^32.
    fn int_range_f64(r: &mut Rng) -> u64 {
        let sign = (r.next_u32() as u64 & 1) << 63;
        let frac = r64(r) & (u64::MAX >> 12);
        let e = r.next_u32() as u64;
        match r.next_u32() % 4 {
            0 => edge_f64(r),
            1 => sign | ((0x3ff + 29 + e % 5) << 52) | frac,
            _ => sign | ((0x3ff + e % 40 - 4) << 52) | frac,
        }
    }

    fn int_range_f32(r: &mut Rng) -> u32 {
        let sign = (r.next_u32() & 1) << 31;
        let frac = r.next_u32() & 0x7f_ffff;
        let e = r.next_u32();
        match r.next_u32() % 4 {
            0 => edge_f32(r),
            1 => sign | ((0x7f + 29 + e % 5) << 23) | frac,
            _ => sign | ((0x7f + e % 40 - 4) << 23) | frac,
        }
    }

    /// An unpacked number's words for the `__fpcmp_parts_*`/`__pack_f` fixtures.
    fn fp_parts(r: &mut Rng, wide: bool) -> (u32, u32, i32, u64) {
        let class = match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 4,
            4 => 5,
            _ => 3,
        };
        let sign = match r.next_u32() % 5 {
            0 | 1 => 0,
            2 | 3 => 1,
            _ => r.next_u32(),
        };
        let exp = (r.next_u32() % 5) as i32 - 2
            + if r.next_u32() % 4 == 0 {
                (r.next_u32() % 200) as i32 - 100
            } else {
                0
            };
        let frac = if wide {
            (1u64 << 60) | (r64(r) & ((1 << 60) - 1))
        } else {
            0x4000_0000 | (r.next_u32() & 0x3fff_ffff) as u64
        };
        (class, sign, exp, frac)
    }

    // ---------------------------------------------------------------- fpcmp_parts_d

    pair!(n_fpcmp_d, fpcmp_parts_d_a, V32);
    // Reaches: NaN either side, infinity pairs (same and opposite signs), infinity against a
    // number or zero, zero against zero and a number, numbers by sign, exponent, fraction (a
    // fraction one apart, equal numbers), and classes outside 0..4.
    #[test]
    fn fpcmp_parts_d_matches() {
        run(n_fpcmp_d, 0x0041_23e8, keep, &|c, r, seed| {
            let a = fp_parts(r, true);
            let b = match seed % 6 {
                0 => a,
                1 => (a.0, a.1 ^ 1, a.2, a.3),
                2 => (a.0, a.1, a.2, a.3.wrapping_add(1 + (seed as u64 % 2))),
                3 => (a.0, a.1, a.2 + 1 - 2 * (seed as i32 / 6 % 2), a.3),
                _ => fp_parts(r, true),
            };
            for (at, p) in [(SRC, a), (DST, b)] {
                c.bus.write32(at, p.0);
                c.bus.write32(at + 4, p.1);
                c.bus.write32(at + 8, p.2 as u32);
                c.bus.write64(at + 0x10, p.3);
            }
            c.g[A0][0] = SRC as u64;
            c.g[A1][0] = DST as u64;
        });
    }

    // ---------------------------------------------------------------- double conversions

    pair!(n_floatsidf, floatsidf_a, V64);
    // Reaches: zero, INT_MIN, positive and negative values of every bit length.
    #[test]
    fn floatsidf_matches() {
        run(n_floatsidf, 0x0041_2550, inner, &|c, r, seed| {
            let k = match seed % 8 {
                0 => 0i32,
                1 => i32::MIN,
                2 => i32::MIN + 1,
                3 => i32::MAX,
                4 => (1i32 << (r.next_u32() % 31)).wrapping_neg(),
                5 => 1i32 << (r.next_u32() % 31),
                _ => (r.next_u32() as i32) >> (r.next_u32() % 32),
            };
            c.g[A0][0] = sx(k as u32);
        });
    }

    pair!(n_fixunsdfsi, fixunsdfsi_a, V32);
    // Reaches: zero, NaN, negative, infinity, |x| < 1, |x| >= 2^32 and every exponent between.
    #[test]
    fn fixunsdfsi_matches() {
        run(n_fixunsdfsi, 0x0041_26a0, inner, &|c, r, _| {
            c.g[A0][0] = int_range_f64(r);
        });
    }

    pair!(n_fixdfsi, fixdfsi_a, V32);
    // Reaches: zero, NaN, |x| < 1, infinity and |x| >= 2^31 of both signs, and every exponent
    // below with both signs.
    #[test]
    fn fixdfsi_matches() {
        run(n_fixdfsi, 0x0041_2608, inner, &|c, r, _| {
            c.g[A0][0] = int_range_f64(r);
        });
    }

    pair!(n_floatdidf, floatdidf_a, V64);
    // The calls of `__floatsidf`, `__muldf3` and `__adddf3` are compared (same arguments).
    #[test]
    fn floatdidf_matches() {
        run(n_floatdidf, 0x0041_1438, inner, &|c, r, _| {
            the_nans(c);
            c.g[A0][0] = edge_u64(r);
        });
    }

    // ---------------------------------------------------------------- double arithmetic

    pair!(n_adddf3, adddf3_a, V64);
    // Reaches: NaN either side, infinities (same sign and opposite: the canonical NaN), zeros
    // (zero + zero with all sign mixes), exponents equal / 1..63 apart / far apart, same signs,
    // different signs with either larger (a negative difference), exact cancellation, a carry
    // past bit 60 (same sign), normalizing left by many places.
    #[test]
    fn adddf3_matches() {
        run(n_adddf3, 0x0041_1f18, inner_add, &doubles_pair);
    }

    pair!(n_subdf3, subdf3_a, V64);
    #[test]
    fn subdf3_matches() {
        run(n_subdf3, 0x0041_1f70, inner_add, &doubles_pair);
    }

    pair!(n_divdf3, divdf3_a, V64);
    // Reaches: NaN either side, infinity or zero over each class (same class: the NaN), a / inf,
    // a / 0, numerator smaller or larger than the denominator, exact quotients, rounding.
    // (A tie on the guard bits is only reached by chance.)
    #[test]
    fn divdf3_matches() {
        run(n_divdf3, 0x0041_2280, inner_add, &doubles_pair);
    }

    // ---------------------------------------------------------------- float arithmetic

    pair!(n_addsf3, addsf3_a, F0);
    #[test]
    fn addsf3_matches() {
        run(n_addsf3, 0x0041_3330, inner_add, &floats_pair);
    }

    pair!(n_subsf3, subsf3_a, F0);
    #[test]
    fn subsf3_matches() {
        run(n_subsf3, 0x0041_3388, inner_add, &floats_pair);
    }

    pair!(n_mulsf3, mulsf3_a, F0);
    // Reaches every special class pair of `_fpmul` (NaN first / second, infinity times zero,
    // infinity or zero times a number) and the product: normalizing up by one and two places,
    // rounding ties. (The old body's loop for a negative high word cannot run.)
    #[test]
    fn mulsf3_matches() {
        run(n_mulsf3, 0x0041_33f0, inner_add, &floats_pair);
    }

    pair!(n_divsf3, divsf3_a, F0);
    #[test]
    fn divsf3_matches() {
        run(n_divsf3, 0x0041_35e8, inner_add, &floats_pair);
    }

    // ---------------------------------------------------------------- float unpack / pack

    pair!(n_unpack_f, unpack_f_a, NONE);
    #[test]
    fn unpack_f_matches() {
        run(n_unpack_f, 0x0041_3068, keep, &|c, r, _| {
            let v = edge_f32(r);
            c.bus.write32(SRC, v);
            for i in 0..8 {
                let w = r.next_u32();
                c.bus.write32(DST + 4 * i, w);
            }
            c.g[A0][0] = SRC as u64;
            c.g[A1][0] = DST as u64;
        });
    }

    pair!(n_pack_f, pack_f_a, F0);
    // Reaches: NaN classes (quiet bit set), infinity, zero, class 7, a zero fraction, exponents
    // from the denormal range (shifted down) to overflow (exponent 128 and above), rounding
    // ties with bit 7 clear and set, and the carry out of bit 30.
    #[test]
    fn pack_f_matches() {
        run(n_pack_f, 0x0041_2f58, keep, &|c, r, seed| {
            let class = match r.next_u32() % 9 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 4,
                4 => 0xffff_fff0,
                5 => 7,
                _ => 3,
            };
            let sign = match r.next_u32() % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => r.next_u32(),
            };
            let exp = match r.next_u32() % 12 {
                0 => -126i32,
                1 => -127,
                2 => 127,
                3 => 128,
                4 => -126 - (r.next_u32() % 40) as i32,
                5 => i32::MIN,
                6 => i32::MAX,
                7 => 0,
                _ => (r.next_u32() % 300) as i32 - 150,
            };
            let a = r.next_u32();
            let frac = match seed % 8 {
                0 => 0,
                1 => 0x4000_0000 | (a & 0x3fff_ffff),
                // a tie with bit 7 clear / set
                2 => 0x4000_0000 | (a & 0x3fff_ff00) | 0x40,
                3 => 0x4000_0000 | (a & 0x3fff_ff00) | 0xc0,
                // near the carry out of bit 30
                4 => 0x7fff_ff80 | (a & 0x7f),
                5 => 0x7fff_ffff - (a % 0x80),
                6 => a,
                _ => 0x4000_0000 | (a & 0x7f) | ((a >> 8) & 0x3fff_ff80),
            };
            c.bus.write32(SRC, class);
            c.bus.write32(SRC + 4, sign);
            c.bus.write32(SRC + 8, exp as u32);
            c.bus.write32(SRC + 0xc, frac);
            c.g[A0][0] = SRC as u64;
        });
    }

    // ---------------------------------------------------------------- float conversion

    pair!(n_fixunssfsi, fixunssfsi_a, V32);
    // Reaches: zero, NaN, negative, infinity, |x| < 1, |x| >= 2^32, exponents below 31 and 31.
    #[test]
    fn fixunssfsi_matches() {
        run(n_fixunssfsi, 0x0041_39f8, inner, &|c, r, _| {
            c.f[12] = int_range_f32(r);
        });
    }

    // ---------------------------------------------------------------- libm on the PS2 float

    /// A float in `lo..hi` (bit pattern).
    fn f32_in(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        let t = (r.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
        (lo + t * (hi - lo)).to_bits()
    }

    pair!(n_ktanf, kernel_tanf_a, F0);
    // Reaches: |x| < 2^-28 with iy = 1 (x) and iy = -1 (-1/x, and 1/|x| for zero), the plain
    // polynomial for iy = 1 and iy = -1 (the careful -1/w), the reduction above 0.6744 for both
    // signs of x and both iy, and the boundaries of both thresholds.
    #[test]
    fn kernel_tanf_matches() {
        run(n_ktanf, 0x0040_f5a8, keep, &|c, r, seed| {
            const T: [u32; 13] = [
                0x3eaa_aaab,
                0x3e08_8889,
                0x3d5d_0dd1,
                0x3cb3_27a4,
                0x3c11_371f,
                0x3b6b_6916,
                0x3abe_de48,
                0x3a1a_26c8,
                0x3981_37b9,
                0x38a3_f445,
                0x3895_c07a,
                0xb79b_ae5f,
                0x37d9_5384,
            ];
            for (i, w) in T.iter().enumerate() {
                c.bus.write32(0x0049_9648 + 4 * i as u32, *w);
            }
            let x = match seed % 8 {
                0 => 0,
                1 => 0x8000_0000,
                2 => f32_in(r, -1e-9, 1e-9),
                3 => f32_in(r, -0.67, 0.67),
                4 => f32_in(r, -0.8, 0.8),
                5 => {
                    [
                        0x3f2c_a13e,
                        0x3f2c_a13f,
                        0x3f2c_a140,
                        0x317f_ffff,
                        0x3180_0000,
                    ][(r.next_u32() % 5) as usize]
                        | ((r.next_u32() & 1) << 31)
                }
                6 => f32_in(r, 0.6745, 0.79) ^ ((r.next_u32() & 1) << 31),
                _ => r.next_u32(),
            };
            let y = f32_in(r, -1e-7, 1e-7);
            c.f[12] = x;
            c.f[13] = y;
            c.g[A0][0] = sx(if (seed / 8) % 2 == 0 { 1u32 } else { u32::MAX });
        });
    }

    pair!(n_expf, ieee754_expf_a, F0);
    // Reaches: NaN patterns, +-infinity, overflow and underflow (and the values just inside
    // each threshold, scaled through 2^-100 below k = -125), |x| < 2^-28, the three reduction
    // ranges (none, k = +-1, k from the product with halF), and k = 0 and k != 0 tails.
    #[test]
    fn ieee754_expf_matches() {
        run(n_expf, 0x0040_e048, keep, &|c, r, seed| {
            // .rodata: halF[2], ln2HI[2], ln2LO[2], huge*huge
            for (at, w) in [
                (0x0049_91a0u32, 0x3f00_0000u32),
                (0x0049_91a4, 0xbf00_0000),
                (0x0049_91b8, 0x3f31_7180),
                (0x0049_91bc, 0xbf31_7180),
                (0x0049_91c0, 0x3717_f7d1),
                (0x0049_91c4, 0xb717_f7d1),
                (0x0049_91e0, 0x7f7f_ffff),
            ] {
                c.bus.write32(at, w);
            }
            let neg = (r.next_u32() & 1) << 31;
            let x = match seed % 14 {
                0 => 0,
                1 => 0x7f80_0000 | neg,
                2 => 0x7fc0_0000 | (r.next_u32() & 0x3fffff) | neg,
                3 => f32_in(r, 88.0, 89.5),
                4 => f32_in(r, -105.0, -86.0),
                5 => f32_in(r, -103.9, -88.0),
                6 => f32_in(r, -1e-8, 1e-8),
                7 => f32_in(r, -0.34, 0.34),
                8 => f32_in(r, -1.03, 1.03),
                9 => f32_in(r, -50.0, 50.0),
                10 => [
                    0x42b1_7217u32,
                    0x42b1_7218,
                    0x42b1_7180,
                    0x42b1_7181,
                    0xc2cf_f1b5,
                    0xc2cf_f1b4,
                ][(r.next_u32() % 6) as usize],
                11 => {
                    [
                        0x3eb1_7218u32,
                        0x3eb1_7219,
                        0x3f85_1591,
                        0x3f85_1592,
                        0x317f_ffff,
                        0x3180_0000,
                    ][(r.next_u32() % 6) as usize]
                        | neg
                }
                12 => f32_in(r, -90.0, -87.0),
                _ => r.next_u32(),
            };
            c.f[12] = x;
        });
    }

    pair!(n_logf, ieee754_logf_a, F0);
    // Reaches: zero (the table word), negative, subnormal, a pattern above 0x7f7fffff, the
    // short series (f == 0 with k == 0 and k != 0, f != 0), both i|j branches with k == 0 and
    // k != 0, around the sqrt(2) normalization boundary.
    #[test]
    fn ieee754_logf_matches() {
        run(n_logf, 0x0040_e550, keep, &|c, r, seed| {
            c.bus.write32(0x004a_0000 - 0x6ddc, 0xff7f_ffff);
            let e = if r.next_u32() % 3 == 0 {
                127
            } else {
                1 + r.next_u32() % 254
            };
            let m = r.next_u32() & 0x7f_ffff;
            let near = |centre: u32, r: &mut Rng| {
                (centre + r.next_u32() % 80).wrapping_sub(40) & 0x7f_ffff
            };
            let x = match seed % 13 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 0x8000_0000 | r.next_u32(),
                3 => m,
                4 => 0x3f80_0000u32.wrapping_sub(r.next_u32() % 20),
                5 => (e << 23) | near(0x3504f3, r),
                6 => (e << 23) | near(0x30a3d0, r),
                7 => (e << 23) | near(0x35c288, r),
                8 => 0x7f80_0000 + r.next_u32() % 0x1000,
                9 => 0x3f80_0000u32
                    .wrapping_add(r.next_u32() % 40)
                    .wrapping_sub(20),
                10 => (e << 23) | (0x7f_ffff - r.next_u32() % 20),
                _ => (e << 23) | m,
            };
            c.f[12] = x;
        });
    }

    pair!(n_fmodf, ieee754_fmodf_a, F0);
    // Reaches: y zero, NaN or infinite operands (x*y/(x*y)), |x| < |y|, |x| == |y|, exact
    // remainders (zero from the table, both signs), subnormal x and y (the shift-up counting),
    // the subnormal and the normal rebuild, and the shift-up of the remainder.
    #[test]
    fn ieee754_fmodf_matches() {
        run(n_fmodf, 0x0040_e300, keep, &|c, r, seed| {
            c.bus.write32(0x004a_0000 - 0x6e10, 0);
            c.bus.write32(0x004a_0000 - 0x6e0c, 0x8000_0000);
            let sx_ = (r.next_u32() & 1) << 31;
            let sy = (r.next_u32() & 1) << 31;
            let ex = 1 + r.next_u32() % 254;
            let ey = 1 + r.next_u32() % 254;
            let mx = r.next_u32() & 0x7f_ffff;
            let my = r.next_u32() & 0x7f_ffff;
            let (x, y) = match seed % 12 {
                0 => (sx_ | (ex << 23) | mx, sy | (ey << 23) | my),
                1 => (sx_ | (ex << 23) | mx, sy | (ex << 23) | mx),
                // x = y * 2^k: the remainder is exactly zero
                2 => {
                    let k = r.next_u32() % 12;
                    let ey = 1 + r.next_u32() % 100;
                    (sx_ | ((ey + k) << 23) | my, sy | (ey << 23) | my)
                }
                3 => {
                    let d = r.next_u32() % 30;
                    let ex = 40 + r.next_u32() % 200;
                    (sx_ | (ex << 23) | mx, sy | ((ex - d) << 23) | my)
                }
                // subnormal x (exponent field 0)
                4 => (sx_ | mx, sy | (ey << 23) | my),
                5 => (sx_ | mx, sy | my),
                6 => (
                    sx_ | (ex << 23) | mx,
                    sy | (r.next_u32() % 3) * 0x7f80_0000 | ((r.next_u32() & 1) * my),
                ),
                7 => (
                    sx_ | (ex << 23) | mx,
                    sy | (ex.saturating_sub(1 + r.next_u32() % 3) << 23) | my,
                ),
                8 => (
                    sx_ | (0x7f80_0000 | (r.next_u32() % 3) << 21),
                    sy | (ey << 23) | my,
                ),
                9 => (sx_ | (ex << 23) | mx, sy | (0x7f80_0000 + r.next_u32() % 4)),
                // x slightly larger than y: a few steps, often a remainder with leading zeros
                10 => (
                    sx_ | ((ey + r.next_u32() % 3) << 23) | mx,
                    sy | (ey << 23) | (mx ^ (r.next_u32() & 0xff)),
                ),
                _ => (
                    sx_ | (ex << 23) | mx,
                    sy | ((ex.saturating_sub(r.next_u32() % 24)) << 23) | my,
                ),
            };
            c.f[12] = x;
            c.f[13] = y;
        });
    }

    pair!(n_log1, ieee754_log_a, V64);
    // The same fixtures as `ieee754_log_2_matches`, with the constants in the first copy's pool
    // (every call of the soft-double routines is compared).
    #[test]
    fn ieee754_log_matches() {
        run(n_log1, 0x0040_db58, keep, &|c, r, seed| {
            for (off, v) in [
                (0x6ef0u32, 0xfff0_0000_0000_0000u64),
                (0x6ee8, LOG_LN2_HI),
                (0x6ee0, LOG_LN2_LO),
                (0x6ed8, LOG_THIRD),
                (0x6ed0, LOG_LN2_HI),
                (0x6ec8, LOG_LN2_LO),
                (0x6ec0, LOG_LG6),
                (0x6eb8, LOG_LG4),
                (0x6eb0, LOG_LG2),
                (0x6ea8, LOG_LG7),
                (0x6ea0, LOG_LG5),
                (0x6e98, LOG_LG3),
                (0x6e90, LOG_LG1),
                (0x6e88, LOG_LN2_HI),
                (0x6e80, LOG_LN2_LO),
                (0x6e78, LOG_LN2_HI),
                (0x6e70, LOG_LN2_LO),
            ] {
                c.bus.write64(0x004a_0000 - off, v);
            }
            let frac = r64(r) & (u64::MAX >> 12);
            let e = r.next_u32() as u64;
            let sign = (r.next_u32() as u64 & 1) << 63;
            let v = match seed % 10 {
                0 => (0x3ffu64 << 52) | (frac >> 34),
                1 => (0x3feu64 << 52) | ((u64::MAX >> 12) - (frac >> 34)),
                2 => (0x3ffu64 << 52) | (0x6a09e_667f_3bccu64 + (frac >> 50)),
                3 => (0x3ffu64 << 52) | (0x6a09e_667f_3bccu64 - (frac >> 50)),
                4 => sign | (frac >> 49),
                5 => (1u64 << 63) | ((0x3ff + e % 30) << 52) | frac,
                6 => frac >> 12,
                7 => (0x7ffu64 << 52) | if e & 1 == 1 { frac } else { 0 },
                _ => ((e % 0x7fe + 1) << 52) | frac,
            };
            c.g[A0][0] = v;
        });
    }

    // ================================================================ list softfp-3

    /// An unpacked number's words at `at`: class, sign, exponent, fraction (double layout: 64-bit
    /// at +0x10, padding word at +0xc; float layout: 32-bit at +0xc, padding word at +0x10).
    fn put_fp(c: &mut Cpu, at: u32, p: (u32, u32, i32, u64), wide: bool) {
        c.bus.write32(at, p.0);
        c.bus.write32(at + 4, p.1);
        c.bus.write32(at + 8, p.2 as u32);
        if wide {
            c.bus.write32(at + 0xc, 0x1234_5678);
            c.bus.write64(at + 0x10, p.3);
        } else {
            c.bus.write32(at + 0xc, p.3 as u32);
            c.bus.write32(at + 0x10, 0x8765_4321);
        }
    }

    // ---------------------------------------------------------------- fpcmp_parts_f

    pair!(n_fpcmp_f, fpcmp_parts_f_a, V32);
    // Reaches (as `fpcmp_parts_d_matches`, float layout): NaN either side, infinity pairs, infinity
    // against a number or zero, zero against zero and a number, numbers by sign, exponent, fraction
    // (one apart, equal), classes outside 0..4; fractions with bit 31 set in some seeds.
    #[test]
    fn fpcmp_parts_f_matches() {
        run(n_fpcmp_f, 0x0041_3748, keep, &|c, r, seed| {
            let a = fp_parts(r, false);
            let b = match seed % 7 {
                0 => a,
                1 => (a.0, a.1 ^ 1, a.2, a.3),
                2 => (a.0, a.1, a.2, a.3.wrapping_add(1 + (seed as u64 % 2))),
                3 => (a.0, a.1, a.2 + 1 - 2 * (seed as i32 / 7 % 2), a.3),
                4 => (a.0, a.1, a.2, a.3 | 0x8000_0000),
                _ => fp_parts(r, false),
            };
            put_fp(c, SRC, a, false);
            put_fp(c, DST, b, false);
            c.g[A0][0] = SRC as u64;
            c.g[A1][0] = DST as u64;
        });
    }

    // ---------------------------------------------------------------- floatsisf, fixsfsi

    pair!(n_floatsisf, floatsisf_a, F0);
    // Reaches: zero, INT_MIN (no pack), positive and negative values of every bit length.
    #[test]
    fn floatsisf_matches() {
        run(n_floatsisf, 0x0041_38b0, inner, &|c, r, seed| {
            let k = match seed % 8 {
                0 => 0i32,
                1 => i32::MIN,
                2 => i32::MIN + 1,
                3 => i32::MAX,
                4 => (1i32 << (r.next_u32() % 31)).wrapping_neg(),
                5 => 1i32 << (r.next_u32() % 31),
                _ => (r.next_u32() as i32) >> (r.next_u32() % 32),
            };
            c.g[A0][0] = sx(k as u32);
        });
    }

    pair!(n_fixsfsi, fixsfsi_a, V32);
    // Reaches: zero, NaN, |x| < 1, infinity and |x| >= 2^31 of both signs, and every exponent
    // below with both signs.
    #[test]
    fn fixsfsi_matches() {
        run(n_fixsfsi, 0x0041_3968, inner, &|c, r, _| {
            c.f[12] = int_range_f32(r);
        });
    }

    // ---------------------------------------------------------------- _fpadd_parts_d / _f

    const TMP: u32 = DATA + 0x300;

    /// Two unpacked numbers and a result slot: equal, opposite signs, nearly cancelling, exponents
    /// one or many apart, zero + zero (signs mixed), infinity pairs, an infinity or zero against a
    /// number, and random classes (NaNs, class values outside 0..4).
    fn add_parts_setup(c: &mut Cpu, r: &mut Rng, seed: u32, wide: bool) {
        the_nans(c);
        let mut a = fp_parts(r, wide);
        let delta = r64(r) & 0xff;
        let far = (r.next_u32() % 70) as i32 - 35;
        let sgn = r.next_u32();
        let mut b;
        match seed % 12 {
            0..=5 => {
                a.0 = 3;
                a.1 &= 1;
                b = match seed % 12 {
                    0 => a,
                    1 => (3, a.1 ^ 1, a.2, a.3),
                    2 => (3, a.1 ^ 1, a.2, a.3 ^ delta), // near cancellation
                    3 => (3, a.1, a.2 + 1, a.3),
                    4 => (3, a.1 ^ 1, a.2 - 1, a.3),
                    _ => (3, sgn & 1, a.2 + far, a.3),
                };
            }
            6 => {
                a.0 = 2;
                b = (2, sgn, a.2, a.3);
            }
            7 => {
                a.0 = 4;
                b = (4, a.1 ^ (sgn & 1), a.2, a.3);
            }
            8 => {
                a.0 = [4, 2][(sgn & 1) as usize];
                b = fp_parts(r, wide);
                b.0 = 3;
            }
            9 => {
                b = fp_parts(r, wide);
                b.0 = [4, 2][(sgn & 1) as usize];
                a.0 = 3;
            }
            _ => b = fp_parts(r, wide),
        }
        put_fp(c, SRC, a, wide);
        put_fp(c, DST, b, wide);
        for i in 0..8 {
            c.bus.write32(TMP + 4 * i, 0xa5a5_0000 + i);
        }
        c.g[A0][0] = SRC as u64;
        c.g[A1][0] = DST as u64;
        c.g[A2][0] = TMP as u64;
    }

    pair!(n_fpadd_d, fpadd_parts_d_a, V32);
    // Reaches: NaN either side (a first), infinity pairs of both sign mixes (the canonical NaN's
    // address), infinity or zero against a number, zero + zero with all sign mixes, two numbers:
    // exponents equal / one / many / 64 or more apart, same signs (carry past bit 60), different
    // signs with either larger (negative difference), exact cancellation, normalizing left.
    #[test]
    fn fpadd_parts_d_matches() {
        run(n_fpadd_d, 0x0041_1cd8, keep, &|c, r, seed| {
            add_parts_setup(c, r, seed, true)
        });
    }

    pair!(n_fpadd_f, fpadd_parts_f_a, V32);
    // As `fpadd_parts_d_matches` with 32-bit fractions (distances of 32 or more drop the smaller).
    #[test]
    fn fpadd_parts_f_matches() {
        run(n_fpadd_f, 0x0041_30f8, keep, &|c, r, seed| {
            add_parts_setup(c, r, seed, false)
        });
    }

    // ---------------------------------------------------------------- fmod, log10

    /// A double bit pattern for the libm routines: subnormals (also with a zero high word),
    /// tiny and ordinary exponents, zeros, infinities, NaNs.
    fn libm_f64(r: &mut Rng) -> u64 {
        let sign = (r.next_u32() as u64 & 1) << 63;
        let frac = r64(r) & (u64::MAX >> 12);
        let e = r.next_u32() as u64;
        match r.next_u32() % 12 {
            0 => sign,
            1 => sign | frac,                                           // subnormal
            2 => sign | (frac & 0xffff_ffff),                           // subnormal, zero high word
            3 => sign | (frac & 0xf_ffff_0000_0000),                    // subnormal, zero low word
            4 => sign | ((1 + e % 6) << 52) | frac,                     // tiny exponents
            5 => sign | (0x7ffu64 << 52) | (frac & (e & 1) * u64::MAX), // infinity or NaN
            6 => sign | ((0x3ff + e % 40 - 20) << 52) | frac,           // around one
            7 => sign | ((0x3ff + e % 40 - 20) << 52),                  // powers of two
            _ => sign | ((e % 0x7ff) << 52) | frac,
        }
    }

    pair!(n_fmod, ieee754_fmod_a, V64);
    // Reaches: y zero / NaN, x infinite / NaN (the three calls), |x| < |y| by the high word and by
    // the low word, |x| == |y| (the signed zero), subnormal x and y (zero and nonzero high words,
    // both ilogb loops), the aligned loop with an exactly zero remainder (y = x with a smaller
    // exponent), both signs of the intermediate difference, the normalize-up loop, a normal result
    // and subnormal results with n < 21, 21 <= n < 32 and n >= 32.
    #[test]
    fn ieee754_fmod_matches() {
        run(n_fmod, 0x0041_ef50, inner_add, &|c, r, seed| {
            c.bus.write64(FMOD_ZERO, 0);
            c.bus.write64(FMOD_ZERO + 8, 1 << 63);
            let x = libm_f64(r);
            let k = r.next_u32() as u64 % 60;
            let y = match seed % 10 {
                0 => x,
                1 => x ^ (1 << 63),
                2 => x.wrapping_sub(1),
                // y = x with a smaller exponent: x mod y is exactly zero
                3 => {
                    (x & !(0x7ffu64 << 52)) | ((((x >> 52) & 0x7ff).wrapping_sub(k) & 0x7ff) << 52)
                }
                // y subnormal, x ordinary: the remainder comes out subnormal
                4 => (r64(r) & (u64::MAX >> 12)) | (x & (1 << 63)),
                5 => r64(r) & (u64::MAX >> 12) & ((1u64 << (1 + k % 52)) - 1),
                6 => ((x >> 52) & 0x7ff).wrapping_sub(k % 5) << 52 | (r64(r) & (u64::MAX >> 12)),
                _ => libm_f64(r),
            };
            c.g[A0][0] = x;
            c.g[A1][0] = y;
        });
    }

    pair!(n_log10, ieee754_log10_a, V64);
    // Reaches: +-0 (-inf from memory), negative x ((x - x) / 0), a subnormal (scaled by 2^54: the
    // multiply's answer decides what follows), inf / NaN (x + x), and ordinary x with k of both
    // signs (the log call, the three multiplies and two adds).
    #[test]
    fn ieee754_log10_matches() {
        run(n_log10, 0x0041_f9d8, inner_add, &|c, r, seed| {
            c.bus.write64(LOG10_NEG_INF, 0xfff0_0000_0000_0000);
            let x = match seed % 6 {
                0 => libm_f64(r),
                1 => (r.next_u32() as u64 & 1) << 63 | (r64(r) & (u64::MAX >> 12)),
                _ => {
                    let e = r.next_u32() as u64;
                    ((e % 0x7fe + 1) << 52) | (r64(r) & (u64::MAX >> 12))
                }
            };
            c.g[A0][0] = x;
        });
    }
}
