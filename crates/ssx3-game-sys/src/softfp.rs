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
//! The 64-bit division family divides with Rust where the divisor is not zero (libgcc's
//! `__udivmoddi4` with 16-bit digits gives the same quotient and remainder there) and keeps the
//! old bodies' arithmetic, step by step, for the divisor 0, where the EE's `divu` by zero turns
//! `d0 = 1 / d0` into 0xffffffff and the routine runs on (`5 / 0` is `0x1_0000_0001`, `5 % 0`
//! is 6).
//!
//! Not reproduced on purpose: cycle charges, the frames and stack slots the old bodies used
//! (the remainder routines left their result below `sp`), the scratch registers they left
//! behind (`v1`, `a0`-`a3`, `t0`-`t9`, the `s` register saves).

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

use crate::abi;
use crate::call::{call_ptr, Unwound, JOB_RA};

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
    c.g[A0][0] = a0;
    c.g[A1][0] = a1;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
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
    if d != 0 {
        n / d
    } else {
        div0_quotient(n)
    }
}

fn urem(n: u64, d: u64) -> u64 {
    if d != 0 {
        n % d
    } else {
        div0_remainder(n)
    }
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
fn floatsidf(c: &mut Cpu, k: i32) -> R<u64> {
    dcall(c, FLOATSIDF, k as i64 as u64, 0)
}

/// `double __ieee754_log(double x)`, the game's second copy: log(+-0) = -inf, log(x < 0) =
/// (x - x) / 0, log(inf or NaN) = x + x; otherwise `x = 2^k * (1 + f)` with
/// sqrt(2)/2 < 1 + f < sqrt(2), the short series for |f| < 2^-20 and the Lg1..Lg7 polynomial in
/// `s = f / (2 + f)` for the rest. Every operation is a call of the soft-double routine, with
/// the operand order of the old body.
pub fn ieee754_log_2(c: &mut Cpu, x: u64) -> R<u64> {
    let mut x = x;
    let mut hx = (x >> 32) as i32;
    let lx = x as u32;
    let mut k: i32 = 0;

    if hx <= 0x000f_ffff {
        // +-0: -inf
        if (hx as u32 & 0x7fff_ffff) | lx == 0 {
            return Ok(c.ld(LOG_NEG_INF));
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
            let dk = floatsidf(c, k)?;
            let hi = mul(c, dk, LOG_LN2_HI)?;
            let lo = mul(c, dk, LOG_LN2_LO)?;
            return add(c, hi, lo);
        }
        let ff = mul(c, f, f)?;
        let f3 = mul(c, f, LOG_THIRD)?;
        let h = sub(c, LOG_HALF, f3)?;
        let r = mul(c, ff, h)?;
        if k == 0 {
            return sub(c, f, r);
        }
        let dk = floatsidf(c, k)?;
        let hi = mul(c, dk, LOG_LN2_HI)?;
        let lo = mul(c, dk, LOG_LN2_LO)?;
        let t = sub(c, r, lo)?;
        let t = sub(c, t, f)?;
        return sub(c, hi, t);
    }

    // s = f / (2 + f), z = s*s, w = z*z, R = t2 + t1
    let t = add(c, f, LOG_TWO)?;
    let s = div(c, f, t)?;
    let dk = floatsidf(c, k)?;
    let z = mul(c, s, s)?;
    let i = (hm as i32).wrapping_sub(0x6147a);
    let w = mul(c, z, z)?;
    let j = 0x6b851i32.wrapping_sub(hm as i32);
    // t1 = w*(Lg2 + w*(Lg4 + w*Lg6))
    let mut v = mul(c, w, LOG_LG6)?;
    let ij = i | j;
    v = add(c, v, LOG_LG4)?;
    v = mul(c, w, v)?;
    v = add(c, v, LOG_LG2)?;
    v = mul(c, w, v)?;
    let t1 = v;
    // t2 = z*(Lg1 + w*(Lg3 + w*(Lg5 + w*Lg7)))
    v = mul(c, w, LOG_LG7)?;
    v = add(c, v, LOG_LG5)?;
    v = mul(c, w, v)?;
    v = add(c, v, LOG_LG3)?;
    v = mul(c, w, v)?;
    v = add(c, v, LOG_LG1)?;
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
        let hi = mul(c, dk, LOG_LN2_HI)?;
        let t = add(c, hfsq, r)?;
        let st = mul(c, s, t)?;
        let lo = mul(c, dk, LOG_LN2_LO)?;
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
    let hi = mul(c, dk, LOG_LN2_HI)?;
    let t = sub(c, f, r)?;
    let st = mul(c, s, t)?;
    let lo = mul(c, dk, LOG_LN2_LO)?;
    let t = sub(c, st, lo)?;
    let t = sub(c, t, f)?;
    sub(c, hi, t)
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
    let n = lo0bits(c, abi::arg(c, 0));
    set_v0_32(c, n);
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
    set_v0_64(c, extendsfdf2(c.f[12]));
}
fn muldf3_a(c: &mut Cpu) {
    let v = muldf3(c, arg64(c, 0), arg64(c, 1));
    set_v0_64(c, v);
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

/// The replacements of this unit: (address, register adapter, name).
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{boundary_mapped, Map, MapFn};
    use crate::difftest::{scramble, Rng, DATA};
    use ssx3_ee::s15 as g;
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
        ($old:ident, $new:ident, $gen:path, $adapter:path, $kind:expr) => {
            fn $old(c: &mut Cpu) {
                $gen(c);
                observe(c, $kind);
            }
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
    fn run(
        old: fn(&mut Cpu),
        new: fn(&mut Cpu),
        entry: u32,
        map: MapFn,
        setup: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        boundary_mapped(
            old,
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

    pair!(o_udiv, n_udiv, g::f_00411538__generated, udivdi3_a, V64);
    #[test]
    fn udivdi3_matches() {
        run(o_udiv, n_udiv, 0x0041_1538, keep, &two_ints);
    }

    pair!(o_umod, n_umod, g::f_0042dad8__generated, umoddi3_a, V64);
    #[test]
    fn umoddi3_matches() {
        run(o_umod, n_umod, 0x0042_dad8, keep, &two_ints);
    }

    pair!(o_div, n_div, g::f_0040fcb0__generated, divdi3_a, V64);
    #[test]
    fn divdi3_matches() {
        run(o_div, n_div, 0x0040_fcb0, keep, &two_ints);
    }

    pair!(o_mod, n_mod, g::f_0042d470__generated, moddi3_a, V64);
    #[test]
    fn moddi3_matches() {
        run(o_mod, n_mod, 0x0042_d470, keep, &two_ints);
    }

    // ---------------------------------------------------------------- dtoa bit helpers

    pair!(o_hi0, n_hi0, g::f_00420830__generated, hi0bits_a, V32);
    #[test]
    fn hi0bits_matches() {
        run(o_hi0, n_hi0, 0x0042_0830, keep, &|c, r, _| {
            let x = match r.next_u32() % 6 {
                0 => 0,
                1 => 1u32 << (r.next_u32() % 32),
                2 => u32::MAX >> (r.next_u32() % 32),
                _ => r.next_u32() >> (r.next_u32() % 32),
            };
            c.g[A0][0] = sx(x);
        });
    }

    pair!(o_lo0, n_lo0, g::f_004208b8__generated, lo0bits_a, V32);
    #[test]
    fn lo0bits_matches() {
        run(o_lo0, n_lo0, 0x0042_08b8, keep, &|c, r, _| {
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

    pair!(
        o_unpack,
        n_unpack,
        g::f_00411c38__generated,
        unpack_d_a,
        NONE
    );
    #[test]
    fn unpack_d_matches() {
        run(o_unpack, n_unpack, 0x0041_1c38, keep, &|c, r, _| {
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

    pair!(o_pack, n_pack, g::f_00411b08__generated, pack_d_a, V64);
    #[test]
    fn pack_d_matches() {
        run(o_pack, n_pack, 0x0041_1b08, keep, &|c, r, seed| {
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

    pair!(o_cmpdf2, n_cmpdf2, g::f_00412500__generated, cmpdf2_a, V32);
    #[test]
    fn cmpdf2_matches() {
        run(o_cmpdf2, n_cmpdf2, 0x0041_2500, inner, &two_doubles);
    }

    pair!(o_negdf2, n_negdf2, g::f_00412740__generated, negdf2_a, V64);
    #[test]
    fn negdf2_matches() {
        run(o_negdf2, n_negdf2, 0x0041_2740, inner, &|c, r, _| {
            c.g[A0][0] = edge_f64(r);
        });
    }

    pair!(
        o_make_dp,
        n_make_dp,
        g::f_00412778__generated,
        make_dp_a,
        V64
    );
    #[test]
    fn make_dp_matches() {
        run(o_make_dp, n_make_dp, 0x0041_2778, inner, &|c, r, seed| {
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

    pair!(o_trunc, n_trunc, g::f_004127a8__generated, truncdfsf2_a, F0);
    #[test]
    fn truncdfsf2_matches() {
        run(o_trunc, n_trunc, 0x0041_27a8, inner, &|c, r, seed| {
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

    pair!(o_mul, n_mul, g::f_00411fd8__generated, muldf3_a, V64);
    #[test]
    fn muldf3_matches() {
        run(o_mul, n_mul, 0x0041_1fd8, inner, &|c, r, seed| {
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

    pair!(o_cmpsf2, n_cmpsf2, g::f_00413860__generated, cmpsf2_a, V32);
    #[test]
    fn cmpsf2_matches() {
        run(o_cmpsf2, n_cmpsf2, 0x0041_3860, inner, &two_floats);
    }

    pair!(o_negsf2, n_negsf2, g::f_00413a90__generated, negsf2_a, F0);
    #[test]
    fn negsf2_matches() {
        run(o_negsf2, n_negsf2, 0x0041_3a90, inner, &|c, r, _| {
            c.f[12] = edge_f32(r);
        });
    }

    pair!(
        o_make_fp,
        n_make_fp,
        g::f_00413ac8__generated,
        make_fp_a,
        F0
    );
    #[test]
    fn make_fp_matches() {
        run(o_make_fp, n_make_fp, 0x0041_3ac8, inner, &|c, r, seed| {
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

    pair!(
        o_extend,
        n_extend,
        g::f_00413af8__generated,
        extendsfdf2_a,
        V64
    );
    #[test]
    fn extendsfdf2_matches() {
        run(o_extend, n_extend, 0x0041_3af8, inner, &|c, r, _| {
            c.f[12] = edge_f32(r);
        });
    }

    // ---------------------------------------------------------------- double to 64-bit integer

    pair!(
        o_fixdfdi,
        n_fixdfdi,
        g::f_0042d320__generated,
        fixdfdi_a,
        V64
    );
    #[test]
    fn fixdfdi_matches() {
        run(o_fixdfdi, n_fixdfdi, 0x0042_d320, keep, &|c, r, _| {
            c.g[A0][0] = edge_f64(r);
        });
    }

    pair!(
        o_fixunsdfdi,
        n_fixunsdfdi,
        g::f_0042d380__generated,
        fixunsdfdi_a,
        V64
    );
    #[test]
    fn fixunsdfdi_matches() {
        run(o_fixunsdfdi, n_fixunsdfdi, 0x0042_d380, keep, &|c, r, _| {
            c.g[A0][0] = edge_f64(r);
        });
    }

    // ---------------------------------------------------------------- log

    pair!(o_log, n_log, g::f_0041f3a8__generated, ieee754_log_2_a, V64);
    #[test]
    fn ieee754_log_2_matches() {
        run(o_log, n_log, 0x0041_f3a8, keep, &|c, r, seed| {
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
}
