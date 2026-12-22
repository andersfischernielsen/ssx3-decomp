//! The arithmetic of [`super`] without the overflow and underflow flags, for callers that only
//! use the value: the FPU (whose flags are not modelled) and the typed game code. The bits are
//! the same; the common case is in line and the rest goes through the routines with flags.
//!
//! The four-lane routines need the host FPU in its default mode: rounding to nearest, no
//! flush-to-zero. A plugin or driver that changes the mode of the thread the game runs on must
//! restore it before it returns.

#[cfg(target_arch = "aarch64")]
use super::lanes;
use super::{ABS, SIGN};

#[cold]
#[inline(never)]
fn mul_special(a: u32, b: u32) -> u32 {
    super::mul(a, b).0
}

#[cold]
#[inline(never)]
fn add_special(a: u32, b: u32) -> u32 {
    super::add(a, b).0
}

/// a * b, truncating.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn mul(a: u32, b: u32) -> u32 {
    let sign = (a ^ b) & SIGN;
    let (ea, eb) = (super::exponent(a), super::exponent(b));
    if ea == 0 || eb == 0 {
        return sign;
    }
    let m = super::mantissa(a) as u64 * super::mantissa(b) as u64;
    let top = (m >> 47) as u32;
    // One less than the result's exponent: the mantissa's leading 1 is added in below.
    let e = (ea + eb + top).wrapping_sub(128);
    if e < 254 && ea != 255 && eb != 255 {
        sign | ((e << 23) + (m >> (23 + top)) as u32)
    } else {
        mul_special(a, b)
    }
}

/// a + b, truncating (one guard bit, no sticky bit).
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn add(a: u32, b: u32) -> u32 {
    let (aa, ba) = (a & ABS, b & ABS);
    let (hi, ha, la) = if ba > aa { (b, ba, aa) } else { (a, aa, ba) };
    let e = ha >> 23;
    let diff = (e - (la >> 23)).min(31);
    let ma = super::mantissa(ha) << 1;
    let ml = if la >> 23 == 0 {
        0
    } else {
        super::mantissa(la) << 1
    };
    // Add the aligned smaller mantissa, negated when the signs differ.
    let neg = ((a ^ b) as i32 >> 31) as u32;
    let m = ma.wrapping_add(((ml >> diff) ^ neg).wrapping_sub(neg));
    if m == 0 {
        return 0;
    }
    let lz = m.leading_zeros();
    let e2 = (e + 6).wrapping_sub(lz); // one less than the exponent, as in `mul`
    if e2 < 254 && e.wrapping_sub(1) < 254 {
        (hi & SIGN) | ((e2 << 23) + ((m << lz) >> 8))
    } else {
        add_special(a, b)
    }
}

/// a - b.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn sub(a: u32, b: u32) -> u32 {
    add(a, b ^ SIGN)
}

/// acc + a * b, the product truncated first.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn madd(acc: u32, a: u32, b: u32) -> u32 {
    add(acc, mul(a, b))
}

/// acc - a * b, the product truncated first.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn msub(acc: u32, a: u32, b: u32) -> u32 {
    sub(acc, mul(a, b))
}

// Four lanes at once: on NEON, elsewhere lane by lane through the branch-free routines with
// flags, which the compiler can vectorise.

/// a * b. Needs the default FPU mode (see the module).
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn mul4(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    #[cfg(target_arch = "aarch64")]
    {
        let a = lanes::norm(lanes::load(a));
        let b = lanes::norm(lanes::load(b));
        lanes::store(lanes::mul(a, b))
    }
    #[cfg(not(target_arch = "aarch64"))]
    std::array::from_fn(|i| super::mul(a[i], b[i]).0)
}

/// a + b. Needs the default FPU mode (see the module).
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn add4(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    #[cfg(target_arch = "aarch64")]
    {
        let a = lanes::norm(lanes::load(a));
        let b = lanes::norm(lanes::load(b));
        lanes::store(lanes::add(a, b))
    }
    #[cfg(not(target_arch = "aarch64"))]
    std::array::from_fn(|i| super::add(a[i], b[i]).0)
}

/// a - b. Needs the default FPU mode (see the module).
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn sub4(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    #[cfg(target_arch = "aarch64")]
    {
        let a = lanes::norm(lanes::load(a));
        let b = lanes::norm(lanes::load(b));
        lanes::store(lanes::add(a, lanes::neg(b)))
    }
    #[cfg(not(target_arch = "aarch64"))]
    std::array::from_fn(|i| super::sub(a[i], b[i]).0)
}

/// acc + a * b, the product truncated first. Needs the default FPU mode (see the module).
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn madd4(acc: [u32; 4], a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    #[cfg(target_arch = "aarch64")]
    {
        let acc = lanes::norm(lanes::load(acc));
        let a = lanes::norm(lanes::load(a));
        let b = lanes::norm(lanes::load(b));
        lanes::store(lanes::add(acc, lanes::mul(a, b)))
    }
    #[cfg(not(target_arch = "aarch64"))]
    std::array::from_fn(|i| super::madd(acc[i], a[i], b[i]).0)
}

/// acc - a * b, the product truncated first. Needs the default FPU mode (see the module).
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn msub4(acc: [u32; 4], a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    #[cfg(target_arch = "aarch64")]
    {
        let acc = lanes::norm(lanes::load(acc));
        let a = lanes::norm(lanes::load(a));
        let b = lanes::norm(lanes::load(b));
        lanes::store(lanes::add(acc, lanes::neg(lanes::mul(a, b))))
    }
    #[cfg(not(target_arch = "aarch64"))]
    std::array::from_fn(|i| super::msub(acc[i], a[i], b[i]).0)
}

#[cfg(test)]
mod tests {
    use super::super as float;
    use super::*;

    /// Zero, denormals, the smallest and largest exponents, 255, and the exponents around 1.0,
    /// each with the mantissas next to a carry, a tie and the guard bit, in both signs.
    fn edges() -> Vec<u32> {
        let exponents = [
            0, 1, 2, 3, 24, 25, 26, 49, 50, 51, 102, 103, 126, 127, 128, 151, 152, 253, 254, 255,
        ];
        let mantissas = [
            0, 1, 2, 0x3f_ffff, 0x40_0000, 0x40_0001, 0x7f_fffe, 0x7f_ffff,
        ];
        let mut words = Vec::new();
        for e in exponents {
            for m in mantissas {
                words.extend([e << 23 | m, SIGN | e << 23 | m]);
            }
        }
        words
    }

    /// Any bits, a value with an edge exponent, or one whose exponent is near `near`'s.
    /// `SSX3_FLOAT_ITERS` raises the number of draws.
    fn draws(seed: u64) -> (u64, impl FnMut(u32) -> u32) {
        let iters = std::env::var("SSX3_FLOAT_ITERS");
        let iters = iters.ok().and_then(|v| v.parse().ok()).unwrap_or(400_000);
        let mut x = 0x9e37_79b9_7f4a_7c15u64 ^ seed;
        let next = move |near: u32| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let (bits, r) = ((x >> 20) as u32, (x >> 8) as u32);
            let e = match x % 8 {
                0 => return bits,
                1 => 0,
                2 => 255,
                3 => 1 + r % 3,
                4 => 252 + r % 3,
                5 => return near ^ (bits & 0x8000_000f),
                _ => ((near >> 23 & 0xff) + r % 61).saturating_sub(30).min(255),
            };
            (bits & 0x807f_ffff) | e << 23
        };
        (iters, next)
    }

    fn check(a: u32, b: u32, c: u32) {
        assert_eq!(mul(a, b), float::mul(a, b).0, "{a:#x} * {b:#x}");
        assert_eq!(add(a, b), float::add(a, b).0, "{a:#x} + {b:#x}");
        assert_eq!(sub(a, b), float::sub(a, b).0, "{a:#x} - {b:#x}");
        let (madd_ref, msub_ref) = (float::madd(c, a, b).0, float::msub(c, a, b).0);
        assert_eq!(madd(c, a, b), madd_ref, "{c:#x} + {a:#x} * {b:#x}");
        assert_eq!(msub(c, a, b), msub_ref, "{c:#x} - {a:#x} * {b:#x}");
    }

    /// Products whose nearest float is one unit above the truncated one: plain, across a power of
    /// two, with an error too small for a float, and on the edge of the denormals. The bits are
    /// written out because [`float::mul`] is also the slow path here.
    const TRUNCATED: [[u32; 3]; 4] = [
        [0x3f80_0001, 0x3fc0_0000, 0x3fc0_0001],
        [0x3f80_0003, 0x3fff_fffa, 0x3fff_ffff],
        [0x25ff_fffd, 0x25aa_aaab, 0x0c2a_aaa8],
        [0x0080_0000, 0x3f7f_ffff, 0],
    ];

    #[test]
    fn products_are_truncated() {
        for [a, b, product] in TRUNCATED {
            assert_eq!(mul(a, b), product, "{a:#x} * {b:#x}");
            assert_eq!(mul(a ^ SIGN, b), product ^ SIGN, "-{a:#x} * {b:#x}");
        }
    }

    #[test]
    fn same_bits_as_with_flags() {
        let edges = edges();
        for (i, &a) in edges.iter().enumerate() {
            for (j, &b) in edges.iter().enumerate() {
                check(a, b, edges[(7 * i + 3 * j) % edges.len()]);
            }
        }
        let (iters, mut next) = draws(1);
        for _ in 0..iters {
            let a = next(float::ONE);
            let b = next(a);
            check(a, b, next(b));
        }
    }

    fn check4(a: [u32; 4], b: [u32; 4], c: [u32; 4]) {
        let each = |f: &dyn Fn(usize) -> (u32, float::Exc)| std::array::from_fn(|i| f(i).0);
        let at = || format!("a {a:x?} b {b:x?} c {c:x?}");
        assert_eq!(mul4(a, b), each(&|i| float::mul(a[i], b[i])), "{}", at());
        assert_eq!(add4(a, b), each(&|i| float::add(a[i], b[i])), "{}", at());
        assert_eq!(sub4(a, b), each(&|i| float::sub(a[i], b[i])), "{}", at());
        assert_eq!(
            madd4(c, a, b),
            each(&|i| float::madd(c[i], a[i], b[i])),
            "{}",
            at()
        );
        assert_eq!(
            msub4(c, a, b),
            each(&|i| float::msub(c[i], a[i], b[i])),
            "{}",
            at()
        );
    }

    #[test]
    fn four_lanes_special_cases() {
        for [a, b, product] in TRUNCATED {
            assert_eq!(mul4([a; 4], [b; 4]), [product; 4], "{a:#x} * {b:#x}");
            assert_eq!(mul4([a ^ SIGN; 4], [b; 4]), [product ^ SIGN; 4]);
        }
        // A sum of +0 and -0 is +0: an accumulator of 0 is not the same as none.
        assert_eq!(madd4([0; 4], [SIGN; 4], [float::ONE; 4]), [0; 4]);
        assert_eq!(msub4([0; 4], [0; 4], [float::ONE; 4]), [0; 4]);
    }

    #[test]
    fn four_lanes_same_bits() {
        let edges = edges();
        let at = |i: usize| edges[i % edges.len()];
        for i in 0..edges.len() {
            for j in (0..edges.len()).step_by(4) {
                let b = std::array::from_fn(|l| at(j + l));
                check4(
                    [at(i); 4],
                    b,
                    std::array::from_fn(|l| at(7 * i + 3 * j + l)),
                );
            }
        }
        let (iters, mut next) = draws(2);
        for _ in 0..iters {
            let a = std::array::from_fn(|_| next(float::ONE));
            let b = std::array::from_fn(|i| next(a[i]));
            check4(a, b, std::array::from_fn(|i| next(b[i])));
        }
    }
}
