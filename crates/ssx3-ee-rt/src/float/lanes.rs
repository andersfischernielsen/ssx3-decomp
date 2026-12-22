//! Four PS2 floats at a time on the host's NEON unit, for [`super::value`].
//!
//! The PS2 truncates; the host rounds to nearest, so a result can be one unit too far from zero.
//! The rounding error of a host product or sum is itself a float the host can compute, and its
//! sign says when that happened: then the result steps one unit back, which is the truncation.
//!
//! This needs the FPU in its default mode, as [`super::value`] says. In another one results differ:
//! `x - x` is -0 when rounding down, and with flush-to-zero a sum below about 2^-102 can keep its
//! rounding.

use super::{MAX, SIGN};
use core::arch::aarch64::*;

pub(super) type Lanes = uint32x4_t;

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn load(x: [u32; 4]) -> Lanes {
    // SAFETY: `x` is 16 bytes. All AArch64 targets this is built for require NEON (here and below).
    unsafe { vld1q_u32(x.as_ptr()) }
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn store(v: Lanes) -> [u32; 4] {
    let mut x = [0; 4];
    // SAFETY: `x` is 16 bytes.
    unsafe { vst1q_u32(x.as_mut_ptr(), v) };
    x
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn splat(x: u32) -> Lanes {
    unsafe { vdupq_n_u32(x) }
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn f(x: Lanes) -> float32x4_t {
    unsafe { vreinterpretq_f32_u32(x) }
}

/// Exponent 0 to +-0.
#[cfg_attr(not(debug_assertions), inline(always))]
fn flush(x: Lanes) -> Lanes {
    unsafe {
        let normal = vtstq_u32(x, splat(0x7f80_0000));
        vandq_u32(x, vorrq_u32(normal, splat(SIGN)))
    }
}

/// An input operand, as [`super::norm_in`]: exponent 255 is +-MAX, a denormal +-0.
#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn norm(x: Lanes) -> Lanes {
    unsafe {
        // The signed minimum clamps the positive values, the unsigned one the negative.
        let x = vminq_s32(vreinterpretq_s32_u32(x), vdupq_n_s32(MAX as i32));
        flush(vminq_u32(vreinterpretq_u32_s32(x), splat(SIGN | MAX)))
    }
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn neg(x: Lanes) -> Lanes {
    unsafe { veorq_u32(x, splat(SIGN)) }
}

/// The host result `r` with its error `e` (the exact result less `r`), truncated: one unit back
/// where `e` points to zero. An overflow, infinity with an infinite error, becomes +-MAX.
#[cfg_attr(not(debug_assertions), inline(always))]
fn truncate(r: float32x4_t, e: float32x4_t) -> Lanes {
    unsafe {
        let r = vreinterpretq_u32_f32(r);
        let signs = vreinterpretq_s32_u32(veorq_u32(r, vreinterpretq_u32_f32(e)));
        let opposite = vreinterpretq_u32_s32(vshrq_n_s32::<31>(signs));
        // The mask is -1 as an integer.
        vaddq_u32(r, vbicq_u32(opposite, vceqzq_f32(e)))
    }
}

/// The lowest exponent field of a product that [`mul`] corrects on the FPU. The exact product has
/// 48 bits, so its last one is 47 places below the first, and the first can be one below the
/// rounded product's. From field 50 the last bit is worth at least 2^(50 - 128 - 47) = 2^-125, so
/// the error is a normal float too. Below, the error can be too small for a float, even where the
/// product is a normal one.
const EXACT_ERROR: u32 = 50;

#[cold]
#[inline(never)]
fn mul_tiny(a: Lanes, b: Lanes) -> Lanes {
    let (a, b) = (store(a), store(b));
    load(std::array::from_fn(|i| super::mul(a[i], b[i]).0))
}

/// The product of normalised operands.
#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn mul(a: Lanes, b: Lanes) -> Lanes {
    unsafe {
        let p = vmulq_f32(f(a), f(b));
        let e = vnegq_f32(vfmsq_f32(p, f(a), f(b)));
        // Products of zero wrap around and are not caught here.
        let twice = vshlq_n_u32::<1>(vreinterpretq_u32_f32(p));
        let tiny = vcltq_u32(vsubq_u32(twice, splat(1)), splat(EXACT_ERROR << 24));
        if vmaxvq_u32(tiny) != 0 {
            return mul_tiny(a, b);
        }
        truncate(p, e)
    }
}

/// The sum of normalised operands.
#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn add(a: Lanes, b: Lanes) -> Lanes {
    unsafe {
        let swap = vcagtq_f32(f(b), f(a));
        let hi = vbslq_u32(swap, b, a);
        let lo = vbslq_u32(swap, a, b);
        // The PS2 keeps one guard bit: clear the smaller operand's bits below it. From an
        // exponent difference of 25 that is the whole operand.
        let exponent = |x| vshrq_n_u32::<24>(vshlq_n_u32::<1>(x));
        let below = vqsubq_u32(vsubq_u32(exponent(hi), exponent(lo)), splat(1));
        let keep = vshlq_u32(splat(u32::MAX), vreinterpretq_s32_u32(below));
        let keep = vbslq_u32(vcgtq_u32(below, splat(23)), splat(SIGN), keep);
        let lo = f(vandq_u32(lo, keep));
        let s = vaddq_f32(f(hi), lo);
        // Exact because |hi| >= |lo| (Dekker's fast two-sum).
        let e = vsubq_f32(lo, vsubq_f32(s, f(hi)));
        flush(truncate(s, e))
    }
}
