//! The soft-double arithmetic the game's `%e %f %g` path runs on (libgcc's `fp-bit.c` as the EE
//! build links it, `ssx3-game-sys/src/softfp.rs` is the authority): denormal inputs are flushed to
//! zero, denormal results are shifted down without rounding, sums and products round to even on 8
//! guard bits. These are *not* the IEEE results of Rust's `f64` operations in every case, so the
//! digit generator (`float.rs`) calls these and never `f64` arithmetic.
//!
//! Doubles are bit patterns (`u64`).

const CLASS_SNAN: u32 = 0;
const CLASS_QNAN: u32 = 1;
const CLASS_ZERO: u32 = 2;
const CLASS_NUMBER: u32 = 3;
const CLASS_INFINITY: u32 = 4;

/// An unpacked number (`fp_number_type`, double layout).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Fp {
    class: u32,
    sign: u32,
    exp: i32,
    frac: u64,
}

/// `__thenan_df` (0x52adc0, in `.bss`: all zero, class `SNAN`): the NaN operand `inf - inf`,
/// `inf * 0` and `0 / 0` produce.
const THE_NAN: Fp = Fp {
    class: CLASS_SNAN,
    sign: 0,
    exp: 0,
    frac: 0,
};

/// `__unpack_d`: a zero exponent field is class zero (denormals flushed); exponent 0x7ff is
/// infinity or a NaN (quiet when fraction bit 51 is set); normals get the unbiased exponent and
/// the mantissa `<< 8` with the implicit one at bit 60.
fn unpack_d(bits: u64) -> Fp {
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

/// `__pack_d`: NaNs get exponent 0x7ff and the quiet bit; infinity (or an exponent of 1024 or
/// more) gives 0x7ff with no fraction; zero gives exponent 0; below -1022 the fraction is shifted
/// down to a denormal without rounding; normals round to nearest even on the 8 guard bits.
fn pack_d(fp: &Fp) -> u64 {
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

/// `__fpcmp_parts_d`: -1, 0 or 1; 1 when either is a NaN.
fn fpcmp(a: &Fp, b: &Fp) -> i32 {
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

/// `int __cmpdf2(double a, double b)` (0x412500).
pub(crate) fn cmpdf2(a: u64, b: u64) -> i32 {
    fpcmp(&unpack_d(a), &unpack_d(b))
}

/// `_fpadd_parts_d`: the sum of two unpacked numbers.
fn fpadd(a: Fp, b: Fp) -> Fp {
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
        return THE_NAN;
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

    let (width, limit, overflow) = (64, (u64::MAX << 5) >> 4, u64::MAX >> 3);
    let sticky = |f: u64| (f >> 1) | (f & 1);
    let (mut af, mut bf) = (a.frac, b.frac);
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

    let mut r = Fp {
        class: CLASS_NUMBER,
        sign: a.sign,
        exp,
        frac: 0,
    };
    let mut frac;
    if a.sign == b.sign {
        frac = af.wrapping_add(bf);
    } else {
        let v = if a.sign != 0 {
            bf.wrapping_sub(af)
        } else {
            af.wrapping_sub(bf)
        };
        let negative = (v as i64) < 0;
        frac = if negative { v.wrapping_neg() } else { v };
        r.sign = negative as u32;
        // normalize left (a zero difference is left alone)
        if limit >= frac.wrapping_sub(1) {
            loop {
                frac <<= 1;
                exp = exp.wrapping_sub(1);
                if limit < frac.wrapping_sub(1) {
                    break;
                }
            }
        }
    }
    if frac > overflow {
        frac = sticky(frac);
        exp = exp.wrapping_add(1);
    }
    r.exp = exp;
    r.frac = frac;
    r
}

/// `double __adddf3(double a, double b)` (0x411f18).
pub(crate) fn adddf3(a: u64, b: u64) -> u64 {
    pack_d(&fpadd(unpack_d(a), unpack_d(b)))
}

/// `double __subdf3(double a, double b)` (0x411f70): [`adddf3`] with the sign of `b` flipped.
pub(crate) fn subdf3(a: u64, b: u64) -> u64 {
    let mut fb = unpack_d(b);
    fb.sign ^= 1;
    pack_d(&fpadd(unpack_d(a), fb))
}

/// `double __muldf3(double a, double b)` (0x411fd8): `fp-bit.c`'s `_fpmul`.
pub(crate) fn muldf3(a: u64, b: u64) -> u64 {
    const HIGH_MAX: u64 = u64::MAX >> 3;
    const NORMAL_MIN: u64 = u64::MAX >> 4;
    const TOP_BIT: u64 = 1 << 63;

    let mut fa = unpack_d(a);
    let mut fb = unpack_d(b);
    let sign = ((fa.sign ^ fb.sign) != 0) as u32;
    let (class_a, class_b) = (fa.class, fb.class);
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
            return pack_d(&THE_NAN);
        }
        fa.sign = sign;
        return pack_d(&fa);
    }
    if class_b == CLASS_INFINITY {
        if class_a != CLASS_ZERO {
            fb.sign = sign;
            return pack_d(&fb);
        }
        return pack_d(&THE_NAN);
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

/// `double __divdf3(double a, double b)` (0x412280): restoring long division of the fractions.
pub(crate) fn divdf3(a: u64, b: u64) -> u64 {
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
        return pack_d(&THE_NAN);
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

/// `double __floatsidf(int k)` (0x412550).
pub(crate) fn floatsidf(k: i32) -> u64 {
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

/// `int __fixdfsi(double x)`: 0 for zero, NaN and |x| < 1; saturates by sign; else truncates.
pub(crate) fn fixdfsi(x: u64) -> i32 {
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

/// `unsigned __fixunsdfsi(double x)` (0x4126a0): 0 for zero, NaN, negative numbers (the sign is
/// tested, so `-1.0` is 0, not `0xffffffff`) and |x| < 1; `0xffffffff` for infinity and
/// x >= 2^32; else the fraction shifted down to the integer part.
pub(crate) fn fixunsdfsi(x: u64) -> u32 {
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

/// `double floor(double x)` (0x41ed60) for `x >= 1` (all `vfprintf_FloatToStr` calls it with):
/// the fraction bits the exponent leaves are masked off (the old body's `huge + x > 0` nudge
/// across the boundary is for negative `x` only), a large exponent is integral already.
pub(crate) fn floor_ge_one(x: u64) -> u64 {
    f64::from_bits(x).floor().to_bits()
}

/// `double __ieee754_fmod(double x, double y)` (0x41ef50) for finite `x >= 0` and `y > 0`: the
/// exact remainder (fdlibm's result is exact), a zero remainder is `+0`.
pub(crate) fn fmod_pos(x: u64, y: u64) -> u64 {
    (f64::from_bits(x) % f64::from_bits(y)).to_bits()
}

// --- __ieee754_log (the second copy, 0x41f3a8) and __ieee754_log10 (0x41f9d8). ----------------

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
/// `-two54 / zero` folded by the compiler (read from `.lit` memory by the old body): -inf.
const NEG_INF: u64 = 0xfff0_0000_0000_0000;

/// `double __ieee754_log(double x)` (0x41f3a8): fdlibm's `e_log.c` on the soft-double routines,
/// every operation in the old body's operand order.
fn ieee754_log_2(x: u64) -> u64 {
    let mut x = x;
    let mut hx = (x >> 32) as i32;
    let lx = x as u32;
    let mut k: i32 = 0;

    if hx <= 0x000f_ffff {
        if (hx as u32 & 0x7fff_ffff) | lx == 0 {
            return NEG_INF;
        }
        if hx < 0 {
            let d = subdf3(x, x);
            return divdf3(d, 0);
        }
        k = -54;
        x = muldf3(x, LOG_TWO54);
        hx = (x >> 32) as i32;
    }
    if hx > 0x7fef_ffff {
        return adddf3(x, x);
    }

    let hm = (hx as u32) & 0x000f_ffff;
    let carry = hm.wrapping_add(0x95f64) & 0x0010_0000;
    k = k.wrapping_sub(0x3ff).wrapping_add(hx >> 20);
    x = (x & 0xffff_ffff) | ((((0x3ff0_0000 ^ carry) | hm) as u64) << 32);
    k = k.wrapping_add((carry as i32) >> 20);
    let f = subdf3(x, LOG_ONE);

    if (hm.wrapping_add(2) & 0x000f_ffff) < 3 {
        if cmpdf2(f, 0) == 0 {
            if k == 0 {
                return 0;
            }
            let dk = floatsidf(k);
            let hi = muldf3(dk, LOG_LN2_HI);
            let lo = muldf3(dk, LOG_LN2_LO);
            return adddf3(hi, lo);
        }
        let ff = muldf3(f, f);
        let f3 = muldf3(f, LOG_THIRD);
        let h = subdf3(LOG_HALF, f3);
        let r = muldf3(ff, h);
        if k == 0 {
            return subdf3(f, r);
        }
        let dk = floatsidf(k);
        let hi = muldf3(dk, LOG_LN2_HI);
        let lo = muldf3(dk, LOG_LN2_LO);
        let t = subdf3(r, lo);
        let t = subdf3(t, f);
        return subdf3(hi, t);
    }

    let t = adddf3(f, LOG_TWO);
    let s = divdf3(f, t);
    let dk = floatsidf(k);
    let z = muldf3(s, s);
    let i = (hm as i32).wrapping_sub(0x6147a);
    let w = muldf3(z, z);
    let j = 0x6b851i32.wrapping_sub(hm as i32);
    let mut v = muldf3(w, LOG_LG6);
    let ij = i | j;
    v = adddf3(v, LOG_LG4);
    v = muldf3(w, v);
    v = adddf3(v, LOG_LG2);
    v = muldf3(w, v);
    let t1 = v;
    v = muldf3(w, LOG_LG7);
    v = adddf3(v, LOG_LG5);
    v = muldf3(w, v);
    v = adddf3(v, LOG_LG3);
    v = muldf3(w, v);
    v = adddf3(v, LOG_LG1);
    v = muldf3(z, v);
    let r = adddf3(v, t1);

    if ij > 0 {
        let h = muldf3(f, LOG_HALF);
        let hfsq = muldf3(h, f);
        if k == 0 {
            let t = adddf3(hfsq, r);
            let t = muldf3(s, t);
            let t = subdf3(hfsq, t);
            return subdf3(f, t);
        }
        let hi = muldf3(dk, LOG_LN2_HI);
        let t = adddf3(hfsq, r);
        let st = muldf3(s, t);
        let lo = muldf3(dk, LOG_LN2_LO);
        let t = adddf3(st, lo);
        let t = subdf3(hfsq, t);
        let t = subdf3(t, f);
        return subdf3(hi, t);
    }
    if k == 0 {
        let t = subdf3(f, r);
        let t = muldf3(s, t);
        return subdf3(f, t);
    }
    let hi = muldf3(dk, LOG_LN2_HI);
    let t = subdf3(f, r);
    let st = muldf3(s, t);
    let lo = muldf3(dk, LOG_LN2_LO);
    let t = subdf3(st, lo);
    let t = subdf3(t, f);
    subdf3(hi, t)
}

/// `log10_2lo`, `ivln10` and `log10_2hi` as the compiler built them in `a1`.
const LOG10_2LO: u64 = (((((0xf567u64 << 16) | 0xfbcc) << 17) | 0x8f89) << 13) | 0xb36;
const IVLN10: u64 = (((((0xff6fu64 << 18) | 0xb7b1) << 17) | 0xa4dc) << 11) | 0x50e;
const LOG10_2HI: u64 = ((((0xff4du64 << 19) | 0x826a) << 19) | 0x9f60) << 8;

/// `double __ieee754_log10(double x)` (0x41f9d8): fdlibm's `e_log10.c`.
pub(crate) fn ieee754_log10(x: u64) -> u64 {
    let mut x = x;
    let mut hx = (x >> 32) as i32;
    let lx = x as u32;
    let mut k: i32 = 0;
    if hx <= 0xf_ffff {
        if (hx as u32 & 0x7fff_ffff) | lx == 0 {
            return NEG_INF;
        }
        if hx < 0 {
            let d = subdf3(x, x);
            return divdf3(d, 0);
        }
        k = -54;
        x = muldf3(x, LOG_TWO54);
        hx = (x >> 32) as i32;
    }
    if hx > 0x7fef_ffff {
        return adddf3(x, x);
    }
    k = k.wrapping_sub(0x3ff).wrapping_add(hx >> 20);
    let i = (k as u32) >> 31;
    let hm = (hx as u32 & 0xf_ffff) | ((0x3ff - i) << 20);
    let y = floatsidf(k.wrapping_add(i as i32));
    x = (x & 0xffff_ffff) | ((hm as u64) << 32);
    let l = ieee754_log_2(x);
    let lo = muldf3(y, LOG10_2LO);
    let t = muldf3(l, IVLN10);
    let z = adddf3(lo, t);
    let hi = muldf3(y, LOG10_2HI);
    adddf3(z, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(x: f64) -> u64 {
        x.to_bits()
    }

    #[test]
    fn arithmetic_on_exact_values() {
        assert_eq!(adddf3(d(1.5), d(2.25)), d(3.75));
        assert_eq!(subdf3(d(1.0), d(0.25)), d(0.75));
        assert_eq!(muldf3(d(0.5), d(10.0)), d(5.0));
        assert_eq!(divdf3(d(1.0), d(4.0)), d(0.25));
        assert_eq!(divdf3(d(30.0), d(10.0)), d(3.0));
        assert_eq!(floatsidf(-7), d(-7.0));
        assert_eq!(floatsidf(0), 0);
        assert_eq!(fixdfsi(d(9.99)), 9);
        assert_eq!(fixdfsi(d(-3.5)), -3);
        assert_eq!(fixdfsi(d(0.99)), 0);
    }

    #[test]
    fn compare_flushes_denormals_and_orders() {
        assert_eq!(cmpdf2(d(1.0), d(2.0)), -1);
        assert_eq!(cmpdf2(d(2.0), d(1.0)), 1);
        assert_eq!(cmpdf2(d(-0.0), d(0.0)), 0);
        // A denormal is class zero.
        assert_eq!(cmpdf2(1, 0), 0);
        assert_eq!(cmpdf2(d(f64::NAN), d(1.0)), 1);
        assert_eq!(cmpdf2(d(f64::INFINITY), d(f64::INFINITY)), 0);
    }

    #[test]
    fn denormal_product_is_flushed() {
        assert_eq!(muldf3(1, d(10.0)), 0);
    }

    #[test]
    fn log10_of_powers_of_ten_is_close() {
        for (x, want) in [(100.0, 2.0), (0.5, -0.30102999566398114), (1000.0, 3.0)] {
            let got = f64::from_bits(ieee754_log10(d(x)));
            assert!((got - want).abs() < 1e-12, "{x}: {got} vs {want}");
        }
        assert_eq!(cmpdf2(ieee754_log10(d(1.0)), 0), 0);
    }

    #[test]
    fn floor_and_fmod() {
        assert_eq!(floor_ge_one(d(12345.678)), d(12345.0));
        assert_eq!(fmod_pos(d(12345.0), d(10.0)), d(5.0));
        assert_eq!(fmod_pos(d(10.0), d(10.0)), d(0.0));
    }
}
