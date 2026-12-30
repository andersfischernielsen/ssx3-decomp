//! newlib's `mprec` bignum (`_Balloc`, `__multadd`, `__multiply`, `__pow5mult`, `__lshift`, ...),
//! and the float-to-text wrappers around it, native (`docs/plans/single-loop.md`, cluster n4,
//! unit "dtoa", list `target/gate/native/n4/list-n4-dtoa-1.txt`).
//!
//! A `_Bigint` is a guest-RAM struct (`next`, `k`, `maxwds`, `sign`, `wds`, `x[]`) that
//! register-level code (`_dtoa_r`, `quorem`, `strtod`, ...) still reads and writes, so every
//! function here reads and writes it through the named offsets below and keeps the layout. The
//! only state that became Rust values are the locals: the 16-bit digit loops of `__multiply`,
//! `__mdiff` and `__multadd` are the same arithmetic on `u32`/`i32` values.
//!
//! Kept on purpose:
//! - Calls to other functions of the unit and of the libc/libgcc (`_Balloc`, `_Bfree`, `__i2b`,
//!   `__multadd`, `__multiply`, `__mcmp`, `__hi0bits`, `__lo0bits`, `__b2d`, `memcpy`,
//!   `_calloc_r`, the soft-double `__muldf3`/`__divdf3`, `strtod`, `fcvtbuf`, ...) stay calls by
//!   address (`gcall`/`callx`), as the old bodies make them: the boundary tests compare the call
//!   logs, and the callees are typed (or not) in their own units.
//! - Soft-double values (`double` in one 64-bit GPR) are `u64` bit patterns.
//! - The output cells of `__d2b` and `__ratio` that a callee fills (`lo0bits(&y)`, `b2d(.., &e)`)
//!   live in a small guest buffer lent below `sp` (`scratch::lend`); everything else is a Rust
//!   local.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops (native code
//! charges no cycles), stack frames and register garbage, and the half-word store order inside
//! `__multiply`/`__mdiff` (only the final words are observable).
//!
//! `_dtoa_r` (the 4.5 KB digit generator) and `_gcvt` are typed too (list n4-dtoa-3), the
//! soft-double and Bignum calls kept by address in the old order. The block at 0x421eb0 is not a
//! function: it is the `'f'` case inside `_dcvt` (0x421e60), which nothing calls; entering it
//! alone halts with a message.

use crate::abi::{arg, set_ret};
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. ------------------------------------------------------

const BALLOC: u32 = 0x0042_0510;
const BFREE: u32 = 0x0042_05b8;
const MULTADD: u32 = 0x0042_05f0;
const HI0BITS: u32 = 0x0042_0830;
const I2B: u32 = 0x0042_0978;
const MULTIPLY: u32 = 0x0042_09b0;
const MCMP: u32 = 0x0042_0e28;
const B2D: u32 = 0x0042_10e8;
const MEMCPY: u32 = 0x0041_605c;
const MULDF3: u32 = 0x0041_1fd8;
const DIVDF3: u32 = 0x0041_2280;
const EXTENDSFDF2: u32 = 0x0041_3af8;
const STRTOD: u32 = 0x0041_a7e8;
const FCVTBUF: u32 = 0x0042_18d8;
const FCVT: u32 = 0x0041_8d48;
const ECVT: u32 = 0x0041_8df8;
const ECVTBUF: u32 = 0x0042_1a50;
const GCVT_DISPATCH: u32 = 0x0041_8e68;
const GCVT_R: u32 = 0x0042_1b98;
const CMPDF2: u32 = 0x0041_2500;
const SUBDF3: u32 = 0x0041_1f70;
const TRUNCDFSF2: u32 = 0x0041_27a8;
const FIXDFSI: u32 = 0x0041_2608;
const FLOATSIDF: u32 = 0x0041_2550;
const STRTOD_R: u32 = 0x0041_98d8;
const STRCPY: u32 = 0x0041_66f4;
const DTOA_R: u32 = 0x0042_2780;
const FLOOR: u32 = 0x0041_ed60;
const FMOD: u32 = 0x0041_ef50;
const ROUND_DIGITS: u32 = 0x0041_ae00;
const INT_TO_STR: u32 = 0x0041_aee8;

// --- Guest data: the `_Bigint` layout and the reent fields it uses. ---------------------------

const BIGINT_NEXT: u32 = 0x0;
const BIGINT_K: u32 = 0x4;
const BIGINT_MAXWDS: u32 = 0x8;
const BIGINT_SIGN: u32 = 0xc;
const BIGINT_WDS: u32 = 0x10;
const BIGINT_X: u32 = 0x14;
/// `Bcopy` of a Bigint copies `sign` and `wds` (8 bytes) besides the words.
const BIGINT_COPY_HEADER: u32 = 8;
/// `r->_p5s`: the cached powers of five.
const REENT_P5S: u32 = 0x48;
/// `r->_freelist`: the 16 bucket heads, allocated on first use.
const REENT_FREELIST: u32 = 0x4c;
const FREELIST_HEADS: u32 = 16;
const FREELIST_HEAD_SIZE: u32 = 4;
/// `static int p05[3] = { 5, 25, 125 }`.
const P05: u32 = 0x0049_a8e8;
/// `tens[0..24]`: 1e0 .. 1e23 as doubles.
const TENS: u32 = 0x0049_a8f8;

const DOUBLE_EXP_1: u32 = 0x3ff0_0000;
const DOUBLE_EBITS: u32 = 11;
/// Shift of the exponent and sign fields in a double's high word.
const DOUBLE_MANT_HI_BITS: u32 = 20;
const DOUBLE_P: u32 = 53;
/// Bias + P - 1 (the exponent of the units bit of a normal mantissa).
const DOUBLE_UNIT_EXP: u32 = 1023 + DOUBLE_P - 1;
/// `_impure_ptr` (`*(0x450000 + 0x4944)`): the global reent every wrapper passes on.
const IMPURE_PTR: u32 = 0x0045_4944;
/// `r->_cvtlen` and `r->_cvtbuf`: the reent's conversion buffer size and address.
const REENT_CVTLEN: u32 = 0x50;
const REENT_CVTBUF: u32 = 0x54;
/// `vfprintf_FloatToStr`'s static result buffer, and `"-Inf"`, `"Inf"`, `"NaN"` (.rodata).
const FTS_BUF: u32 = 0x0052_adf0;
const FTS_NEG_INF: u32 = 0x0049_a300;
const FTS_INF: u32 = 0x0049_a308;
const FTS_NAN: u32 = 0x0049_a310;
/// 0.5, 2^-54 (the error bound's start) and -1.0 as doubles.
const DOUBLE_HALF: u64 = 0x3fe0_0000_0000_0000;
const DOUBLE_EPS: u64 = 0x3c90_0000_0000_0000;
const DOUBLE_MINUS_ONE: u64 = 0xbff0_0000_0000_0000;
/// 10.0 and 1.0 as doubles.
const DOUBLE_TEN: u64 = 0x4024_0000_0000_0000;
const DOUBLE_ONE: u64 = 0x3ff0_0000_0000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A 32-bit argument as the register holds it.
#[inline]
fn w(v: u32) -> u64 {
    sx(v)
}

/// Call the guest function `f` with up to eight full-width register arguments (a0..a3, t0..t3;
/// the rest are zeroed); its `v0` as the register holds it (a `double` result is the whole
/// register).
fn callx(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    Ok(icall(c, f, &Args::whole_zeroed(a, 8))?.v0)
}

/// Leave with `r` as the 32-bit result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a `double` (or `long long`) result: the whole of `v0`.
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- __mcmp (0x420e28) -------------------------------------------------------------------------

/// `int __mcmp(_Bigint *a, _Bigint *b)`: compare the magnitudes from the top word down; the
/// difference of the lengths when they differ, else -1, 0 or 1.
pub fn mcmp(c: &mut Cpu, a: u32, b: u32) -> i32 {
    let wa = rd(c, a.wrapping_add(BIGINT_WDS)) as i32;
    let wb = rd(c, b.wrapping_add(BIGINT_WDS)) as i32;
    if wa != wb {
        return wa.wrapping_sub(wb);
    }
    let mut i = wa;
    while i > 0 {
        i -= 1;
        let xa = rd(c, a.wrapping_add(BIGINT_X).wrapping_add((i as u32) << 2));
        let xb = rd(c, b.wrapping_add(BIGINT_X).wrapping_add((i as u32) << 2));
        if xa != xb {
            return if xa < xb { -1 } else { 1 };
        }
    }
    0
}

fn a_mcmp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mcmp(c, arg(c, 0), arg(c, 1));
    done(c, ra, Ok(r as u32));
}

// --- __ulp (0x421020) --------------------------------------------------------------------------

/// `double __ulp(double x)`: the unit in the last place of `x` (a small positive power of two;
/// 0 for out-of-range input). `x` and the result are IEEE bit patterns.
pub fn ulp(x: u64) -> u64 {
    let hi = (x >> 32) as u32;
    // L = (word0 & Exp_mask) - (P - 1) * Exp_msk1
    let l = (hi & 0x7ff0_0000).wrapping_add(0xfcc0_0000) as i32;
    if l > 0 {
        return (l as u32 as u64) << 32;
    }
    let l = l.wrapping_neg() >> 20;
    if l < 20 {
        ((0x8_0000u32 >> l) as u64) << 32
    } else {
        let l = l - 20;
        (if l >= 31 { 1u32 } else { 1u32 << (31 - l) }) as u64
    }
}

fn a_ulp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ulp(c.g[A0][0]);
    done64(c, ra, Ok(r));
}

// --- _Balloc (0x420510) ------------------------------------------------------------------------

/// `_Bigint *_Balloc(struct _reent *r, int k)`: a Bigint of `1 << k` words, from the free list
/// `r->_freelist[k]` or else `_calloc_r`'d (the 16 bucket heads are allocated on first use).
/// Clears `sign` and `wds`; NULL when an allocation fails.
pub fn balloc(c: &mut Cpu, r: u32, k: u32) -> R<u32> {
    if rd(c, r.wrapping_add(REENT_FREELIST)) == 0 {
        let heads = crate::malloc::call_calloc_r(c, r, FREELIST_HEAD_SIZE, FREELIST_HEADS)?;
        wr(c, r.wrapping_add(REENT_FREELIST), heads);
        if heads == 0 {
            return Ok(0);
        }
    }
    let heads = rd(c, r.wrapping_add(REENT_FREELIST));
    let bucket = heads.wrapping_add(k << 2);
    let mut rv = rd(c, bucket);
    if rv != 0 {
        // Unlink the first free Bigint.
        let next = rd(c, rv.wrapping_add(BIGINT_NEXT));
        wr(c, bucket, next);
    } else {
        let x = 1u32 << (k & 31);
        rv = crate::malloc::call_calloc_r(c, r, 1, (x << 2).wrapping_add(BIGINT_X))?;
        if rv == 0 {
            return Ok(0);
        }
        wr(c, rv.wrapping_add(BIGINT_K), k);
        wr(c, rv.wrapping_add(BIGINT_MAXWDS), x);
    }
    wr(c, rv.wrapping_add(BIGINT_WDS), 0);
    wr(c, rv.wrapping_add(BIGINT_SIGN), 0);
    Ok(rv)
}

fn a_balloc(c: &mut Cpu) {
    adapt(c, e_balloc)
}

fn e_balloc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(balloc(c, a.w(0), a.w(1))?))
}

// --- __multadd (0x4205f0) ----------------------------------------------------------------------

/// `_Bigint *__multadd(struct _reent *r, _Bigint *b, int m, int a)`: `b = b * m + a` in place,
/// 16 bits at a time. A carry out of the top word becomes a new word; a full `b` first moves to
/// a Bigint of the next size. Returns `b` (or the new Bigint).
pub fn multadd(c: &mut Cpu, r: u32, mut b: u32, m: u32, a: u32) -> R<u32> {
    let wds = rd(c, b.wrapping_add(BIGINT_WDS));
    let mut carry = a;
    let mut x = b.wrapping_add(BIGINT_X);
    let mut i = 0u32;
    // (A do-while: the first word is read even for wds <= 0, as in the old body.)
    loop {
        let xi = rd(c, x);
        i = i.wrapping_add(1);
        let more = (i as i32) < (wds as i32);
        let y = (xi & 0xffff).wrapping_mul(m).wrapping_add(carry);
        let z = (xi >> 16).wrapping_mul(m).wrapping_add(y >> 16);
        carry = z >> 16;
        wr(c, x, (z << 16).wrapping_add(y & 0xffff));
        x = x.wrapping_add(4);
        if !more {
            break;
        }
    }
    if carry != 0 {
        let maxwds = rd(c, b.wrapping_add(BIGINT_MAXWDS));
        if (wds as i32) >= (maxwds as i32) {
            // Move `b` into a Bigint of the next size.
            let k = rd(c, b.wrapping_add(BIGINT_K));
            let b1 = call_balloc(c, r, k.wrapping_add(1))?;
            let n = rd(c, b.wrapping_add(BIGINT_WDS));
            ssx3_game_lib::memory::call_memcpy_a(
                c,
                b1.wrapping_add(BIGINT_SIGN),
                b.wrapping_add(BIGINT_SIGN),
                (n << 2).wrapping_add(BIGINT_COPY_HEADER),
            )?;
            crate::malloc::call_bfree(c, r, b)?;
            b = b1;
        }
        wr(c, b.wrapping_add(BIGINT_X).wrapping_add(wds << 2), carry);
        wr(c, b.wrapping_add(BIGINT_WDS), wds.wrapping_add(1));
    }
    Ok(b)
}

fn a_multadd(c: &mut Cpu) {
    adapt(c, e_multadd)
}

fn e_multadd(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(multadd(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

// --- __s2b (0x4206f8) --------------------------------------------------------------------------

/// `_Bigint *__s2b(struct _reent *r, const char *s, int nd0, int nd, unsigned long y9)`: the
/// decimal digit string `s` (`nd` digits, `nd0` of them before the decimal point, which is
/// skipped) as a Bigint, starting from `y9`, the value of the first nine digits.
pub fn s2b(c: &mut Cpu, r: u32, s: u32, nd0: i32, nd: i32, y9: u32) -> R<u32> {
    // x = (nd + 8) / 9; k = ceil(log2(x))
    let x = nd.wrapping_add(8) / 9;
    let mut k = 0u32;
    let mut y = 1i32;
    if y < x {
        loop {
            y = y.wrapping_shl(1);
            k = k.wrapping_add(1);
            if !(y < x) {
                break;
            }
        }
    }
    let mut b = call_balloc(c, r, k)?;
    wr(c, b.wrapping_add(BIGINT_X), y9);
    wr(c, b.wrapping_add(BIGINT_WDS), 1);
    let mut s = s;
    let mut i = 9i32;
    if nd0 < 10 {
        s = s.wrapping_add(10);
    } else {
        s = s.wrapping_add(9);
        loop {
            let d = (c.lb(s) as u32).wrapping_sub(b'0' as u32);
            i = i.wrapping_add(1);
            s = s.wrapping_add(1);
            b = call_multadd(c, r, b, 10, d)?;
            if !(i < nd0) {
                break;
            }
        }
        s = s.wrapping_add(1); // the decimal point
    }
    if i < nd {
        let mut left = nd.wrapping_sub(i);
        loop {
            let d = (c.lb(s) as u32).wrapping_sub(b'0' as u32);
            s = s.wrapping_add(1);
            left = left.wrapping_sub(1);
            b = call_multadd(c, r, b, 10, d)?;
            if left == 0 {
                break;
            }
        }
    }
    Ok(b)
}

fn a_s2b(c: &mut Cpu) {
    adapt(c, e_s2b)
}

fn e_s2b(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(s2b(
        c,
        a.w(0),
        a.w(1),
        a.w(2) as i32,
        a.w(3) as i32,
        a.w(4),
    )?))
}

// --- __multiply (0x4209b0) ---------------------------------------------------------------------

/// `_Bigint *__multiply(struct _reent *r, _Bigint *a, _Bigint *b)`: the product `a * b` in a new
/// Bigint (one size up when `a->wds + b->wds` exceeds the longer operand's `maxwds`), schoolbook
/// multiplication by the 16-bit digits of `b`, then trimmed of zero top words.
pub fn multiply(c: &mut Cpu, r: u32, mut a: u32, mut b: u32) -> R<u32> {
    if (rd(c, a.wrapping_add(BIGINT_WDS)) as i32) < (rd(c, b.wrapping_add(BIGINT_WDS)) as i32) {
        std::mem::swap(&mut a, &mut b);
    }
    let wa = rd(c, a.wrapping_add(BIGINT_WDS)) as i32;
    let wb = rd(c, b.wrapping_add(BIGINT_WDS)) as i32;
    let maxwds = rd(c, a.wrapping_add(BIGINT_MAXWDS)) as i32;
    let k = rd(c, a.wrapping_add(BIGINT_K));
    let mut wc = wa.wrapping_add(wb);
    let k1 = k.wrapping_add((maxwds < wc) as u32);
    let prod = call_balloc(c, r, k1)?;
    let xa = a.wrapping_add(BIGINT_X);
    let xb = b.wrapping_add(BIGINT_X);
    let n = wc.max(0) as usize;
    // The product words (two spare, so a malformed operand cannot index past the end).
    let mut p = vec![0u32; n + 2];
    for j in 0..wb.max(0) as usize {
        let yw = rd(c, xb.wrapping_add(4 * j as u32));
        // The low half-word digit.
        let y = yw & 0xffff;
        if y != 0 {
            let mut carry = 0u32;
            let mut xc = j;
            let mut i = 0u32;
            loop {
                let xi = rd(c, xa.wrapping_add(4 * i));
                let z = (xi & 0xffff)
                    .wrapping_mul(y)
                    .wrapping_add(p[xc] & 0xffff)
                    .wrapping_add(carry);
                carry = z >> 16;
                p[xc] = (p[xc] & 0xffff_0000) | (z & 0xffff);
                let z2 = (xi >> 16)
                    .wrapping_mul(y)
                    .wrapping_add(p[xc] >> 16)
                    .wrapping_add(carry);
                carry = z2 >> 16;
                p[xc] = (p[xc] & 0xffff) | (z2 << 16);
                xc += 1;
                i += 1;
                if (i as i32) >= wa {
                    break;
                }
            }
            p[xc] = carry;
        }
        // The high half-word digit: the product words shifted by 16 bits.
        let y = yw >> 16;
        if y != 0 {
            let mut xc = j;
            let mut z2 = p[xc];
            let mut carry = 0u32;
            let mut i = 0u32;
            loop {
                let xi = rd(c, xa.wrapping_add(4 * i));
                let z = (xi & 0xffff)
                    .wrapping_mul(y)
                    .wrapping_add(p[xc] >> 16)
                    .wrapping_add(carry);
                p[xc] = (p[xc] & 0xffff_0000) | (z2 & 0xffff);
                p[xc] = (p[xc] & 0xffff) | (z << 16);
                carry = z >> 16;
                xc += 1;
                z2 = (xi >> 16)
                    .wrapping_mul(y)
                    .wrapping_add(p[xc] & 0xffff)
                    .wrapping_add(carry);
                carry = z2 >> 16;
                i += 1;
                if (i as i32) >= wa {
                    break;
                }
            }
            p[xc] = z2;
        }
    }
    let xc0 = prod.wrapping_add(BIGINT_X);
    for (i, &word) in p.iter().take(n).enumerate() {
        wr(c, xc0.wrapping_add(4 * i as u32), word);
    }
    // for (xc = c->x + wc; wc > 0 && !*--xc; --wc);
    let mut at = n;
    loop {
        if wc <= 0 {
            wr(c, prod.wrapping_add(BIGINT_WDS), wc as u32);
            break;
        }
        at -= 1;
        if p[at] != 0 {
            wr(c, prod.wrapping_add(BIGINT_WDS), wc as u32);
            break;
        }
        wc -= 1;
    }
    Ok(prod)
}

fn a_multiply(c: &mut Cpu) {
    adapt(c, e_multiply)
}

fn e_multiply(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(multiply(c, a.w(0), a.w(1), a.w(2))?))
}

// --- __pow5mult (0x420bc8) ---------------------------------------------------------------------

/// `_Bigint *__pow5mult(struct _reent *r, _Bigint *b, int k)`: `b * 5^k`. The `k & 3` part is
/// one `__multadd` by `p05[]`; the rest multiplies by the powers `5^(4 * 2^i)` for the set bits
/// of `k >> 2`, cached in `r->_p5s` (built with `__i2b(625)` and squaring on first use). Each
/// replaced `b` is freed.
pub fn pow5mult(c: &mut Cpu, r: u32, mut b: u32, k: i32) -> R<u32> {
    let low = (k & 3) as u32;
    if low != 0 {
        let m = rd(c, P05.wrapping_add((low - 1) << 2));
        b = call_multadd(c, r, b, m, 0)?;
    }
    let mut k = k >> 2;
    if k == 0 {
        return Ok(b);
    }
    let mut p5 = rd(c, r.wrapping_add(REENT_P5S));
    if p5 == 0 {
        p5 = call_i2b(c, r, 625)?;
        wr(c, r.wrapping_add(REENT_P5S), p5);
        wr(c, p5.wrapping_add(BIGINT_NEXT), 0);
    }
    loop {
        if k & 1 != 0 {
            let b1 = call_multiply(c, r, b, p5)?;
            crate::malloc::call_bfree(c, r, b)?;
            b = b1;
        }
        k >>= 1;
        if k == 0 {
            return Ok(b);
        }
        let mut p51 = rd(c, p5.wrapping_add(BIGINT_NEXT));
        if p51 == 0 {
            p51 = call_multiply(c, r, p5, p5)?;
            wr(c, p5.wrapping_add(BIGINT_NEXT), p51);
            wr(c, p51.wrapping_add(BIGINT_NEXT), 0);
        }
        p5 = p51;
    }
}

fn a_pow5mult(c: &mut Cpu) {
    adapt(c, e_pow5mult)
}

fn e_pow5mult(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(pow5mult(c, a.w(0), a.w(1), a.w(2) as i32)?))
}

// --- __lshift (0x420cc8) -----------------------------------------------------------------------

/// `_Bigint *__lshift(struct _reent *r, _Bigint *b, int k)`: `b << k` in a new Bigint (sized for
/// `k / 32 + b->wds + 1` words), then frees `b`. Whole words become zero words; the rest shifts
/// across word boundaries, a carry out of the top word adding one more word.
pub fn lshift(c: &mut Cpu, r: u32, b: u32, k: i32) -> R<u32> {
    let n = k >> 5;
    let wds = rd(c, b.wrapping_add(BIGINT_WDS)) as i32;
    let maxwds = rd(c, b.wrapping_add(BIGINT_MAXWDS)) as i32;
    let mut n1 = n.wrapping_add(wds).wrapping_add(1);
    let mut k1 = rd(c, b.wrapping_add(BIGINT_K));
    if maxwds < n1 {
        // for (i = maxwds; n1 > i; i <<= 1) k1++;
        let mut i = maxwds;
        loop {
            i = i.wrapping_shl(1);
            k1 = k1.wrapping_add(1);
            if !(i < n1) {
                break;
            }
        }
    }
    let b1 = call_balloc(c, r, k1)?;
    let kk = (k & 31) as u32;
    let mut x = b.wrapping_add(BIGINT_X);
    let mut x1 = b1.wrapping_add(BIGINT_X);
    for _ in 0..n.max(0) {
        wr(c, x1, 0);
        x1 = x1.wrapping_add(4);
    }
    let xe = x.wrapping_add((wds as u32) << 2);
    // (Both loops are do-whiles: the first word moves even for wds <= 0, as in the old body.)
    if kk != 0 {
        let mut z = 0u32;
        loop {
            let v = rd(c, x);
            wr(c, x1, (v << kk) | z);
            x1 = x1.wrapping_add(4);
            z = rd(c, x) >> (32 - kk);
            x = x.wrapping_add(4);
            if x >= xe {
                break;
            }
        }
        if z != 0 {
            n1 = n1.wrapping_add(1);
        }
        wr(c, x1, z);
    } else {
        loop {
            let v = rd(c, x);
            x = x.wrapping_add(4);
            wr(c, x1, v);
            x1 = x1.wrapping_add(4);
            if x >= xe {
                break;
            }
        }
    }
    wr(c, b1.wrapping_add(BIGINT_WDS), n1.wrapping_sub(1) as u32);
    crate::malloc::call_bfree(c, r, b)?;
    Ok(b1)
}

fn a_lshift(c: &mut Cpu) {
    adapt(c, e_lshift)
}

fn e_lshift(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lshift(c, a.w(0), a.w(1), a.w(2) as i32)?))
}

// --- __mdiff (0x420e90) ------------------------------------------------------------------------

/// `_Bigint *__mdiff(struct _reent *r, _Bigint *a, _Bigint *b)`: `|a - b|` in a new Bigint whose
/// `sign` says whether `a < b` (zero for equal values, as a one-word zero). Subtracts 16 bits at
/// a time with an arithmetic borrow, then trims zero top words.
pub fn mdiff(c: &mut Cpu, r: u32, mut a: u32, mut b: u32) -> R<u32> {
    let i = call_mcmp(c, a, b)? as i32;
    if i == 0 {
        let d = call_balloc(c, r, 0)?;
        wr(c, d.wrapping_add(BIGINT_X), 0);
        wr(c, d.wrapping_add(BIGINT_WDS), 1);
        return Ok(d);
    }
    let mut sign = 0u32;
    if i < 0 {
        std::mem::swap(&mut a, &mut b);
        sign = 1;
    }
    let k = rd(c, a.wrapping_add(BIGINT_K));
    let d = call_balloc(c, r, k)?;
    wr(c, d.wrapping_add(BIGINT_SIGN), sign);
    let wa = rd(c, a.wrapping_add(BIGINT_WDS));
    let wb = rd(c, b.wrapping_add(BIGINT_WDS));
    let xa = a.wrapping_add(BIGINT_X);
    let xb = b.wrapping_add(BIGINT_X);
    let xc0 = d.wrapping_add(BIGINT_X);
    let mut borrow = 0i32;
    let mut ia = 0u32;
    // The words of `b` (a do-while, as in the old body).
    loop {
        let va = rd(c, xa.wrapping_add(4 * ia));
        let vb = rd(c, xb.wrapping_add(4 * ia));
        let y = ((va & 0xffff) as i32)
            .wrapping_sub((vb & 0xffff) as i32)
            .wrapping_add(borrow);
        borrow = y >> 16;
        let z = ((va >> 16) as i32)
            .wrapping_sub((vb >> 16) as i32)
            .wrapping_add(borrow);
        borrow = z >> 16;
        wr(
            c,
            xc0.wrapping_add(4 * ia),
            (y as u32 & 0xffff) | ((z as u32) << 16),
        );
        ia += 1;
        if ia >= wb {
            break;
        }
    }
    // The borrow through the rest of `a`.
    while ia < wa {
        let va = rd(c, xa.wrapping_add(4 * ia));
        let y = ((va & 0xffff) as i32).wrapping_add(borrow);
        borrow = y >> 16;
        let z = ((va >> 16) as i32).wrapping_add(borrow);
        borrow = z >> 16;
        wr(
            c,
            xc0.wrapping_add(4 * ia),
            (y as u32 & 0xffff) | ((z as u32) << 16),
        );
        ia += 1;
    }
    // while (!*--xc) wa--;
    let mut at = ia.wrapping_sub(1);
    let mut wds = wa;
    if rd(c, xc0.wrapping_add(4 * at)) != 0 {
        wr(c, d.wrapping_add(BIGINT_WDS), wds);
    } else {
        loop {
            at = at.wrapping_sub(1);
            let v = rd(c, xc0.wrapping_add(4 * at));
            wds = wds.wrapping_sub(1);
            if v != 0 {
                wr(c, d.wrapping_add(BIGINT_WDS), wds);
                break;
            }
        }
    }
    Ok(d)
}

fn a_mdiff(c: &mut Cpu) {
    adapt(c, e_mdiff)
}

fn e_mdiff(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mdiff(c, a.w(0), a.w(1), a.w(2))?))
}

// --- __b2d (0x4210e8) --------------------------------------------------------------------------

/// `double __b2d(_Bigint *a, int *e)`: the top 53 bits of `a` as a double in [1, 2), with
/// `*e` = the bit length of the top word, so `a ~= d * 2^(32 * (wds - 1) + *e - 1)`. Words below
/// the top come from `x[]` while there are any, else 0. The result is the IEEE bit pattern.
pub fn b2d(c: &mut Cpu, a: u32, e: u32) -> R<u64> {
    let xa0 = a.wrapping_add(BIGINT_X);
    let wds = rd(c, a.wrapping_add(BIGINT_WDS));
    let mut xa = xa0.wrapping_add(wds << 2).wrapping_sub(4);
    let y = rd(c, xa);
    let mut k = crate::softfp::call_hi0bits_a(c, y)?;
    wr(c, e, 32u32.wrapping_sub(k));
    let (d0, d1);
    if k < DOUBLE_EBITS {
        // d0 = Exp_1 | y >> (Ebits - k); w = next word or 0;
        // d1 = y << (32 - Ebits + k) | w >> (Ebits - k).
        d0 = DOUBLE_EXP_1 | (y >> (DOUBLE_EBITS - k));
        let wv = if xa0 < xa {
            rd(c, xa.wrapping_sub(4))
        } else {
            0
        };
        d1 = (y << (k + 32 - DOUBLE_EBITS)) | (wv >> (DOUBLE_EBITS - k));
    } else {
        // z = next word or 0.
        let mut z = 0;
        if xa0 < xa {
            xa = xa.wrapping_sub(4);
            z = rd(c, xa);
        }
        k = k.wrapping_sub(DOUBLE_EBITS);
        if k != 0 {
            // d0 = Exp_1 | y << k | z >> (32 - k); y = next word or 0;
            // d1 = z << k | y >> (32 - k).
            d0 = DOUBLE_EXP_1 | (y << (k & 31)) | (z >> (32u32.wrapping_sub(k) & 31));
            let y2 = if xa0 < xa {
                rd(c, xa.wrapping_sub(4))
            } else {
                0
            };
            d1 = (z << (k & 31)) | (y2 >> (32u32.wrapping_sub(k) & 31));
        } else {
            d0 = DOUBLE_EXP_1 | y;
            d1 = z;
        }
    }
    Ok(((d0 as u64) << 32) | d1 as u64)
}

fn a_b2d(c: &mut Cpu) {
    adapt(c, e_b2d)
}

fn e_b2d(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(b2d(c, a.w(0), a.w(1))?))
}

// --- __d2b (0x421280) --------------------------------------------------------------------------

/// `_Bigint *__d2b(struct _reent *r, double d, int *e, int *bits)`: the mantissa of `|d|` as a
/// one- or two-word Bigint with its trailing zero bits shifted out, `*e` the binary exponent of
/// its units bit and `*bits` its significant bit count (denormals: from the top word's leading
/// zeros).
pub fn d2b(c: &mut Cpu, r: u32, d: u64, e: u32, bits: u32) -> R<u32> {
    let b = call_balloc(c, r, 1)?;
    let hi = (d >> 32) as u32;
    let d0 = hi & 0x7fff_ffff;
    let dabs = (d & 0xffff_ffff) | ((d0 as u64) << 32);
    let mut z0 = hi & 0xf_ffff;
    let x = b.wrapping_add(BIGINT_X);
    let de = (dabs >> 52) as u32;
    if de != 0 {
        z0 |= 0x10_0000;
    }
    let y0 = dabs as u32;
    // The cells `lo0bits` shifts in place: y at +0, z at +4 of a small lent buffer.
    let (k, i) = lend(c, 8, |c, buf| -> R<(u32, u32)> {
        wr(c, buf.wrapping_add(4), z0);
        wr(c, buf, y0);
        if y0 != 0 {
            let k = crate::softfp::call_lo0bits_a(c, buf)?;
            let y = rd(c, buf);
            let z = rd(c, buf.wrapping_add(4));
            if k != 0 {
                wr(c, x, y | (z << (32u32.wrapping_sub(k) & 31)));
                wr(c, buf.wrapping_add(4), z >> (k & 31));
            } else {
                wr(c, x, y);
            }
            let z = rd(c, buf.wrapping_add(4));
            let i = if z != 0 { 2 } else { 1 };
            wr(c, x.wrapping_add(4), z);
            wr(c, b.wrapping_add(BIGINT_WDS), i);
            Ok((k, i))
        } else {
            let k = crate::softfp::call_lo0bits_a(c, buf.wrapping_add(4))?;
            let z = rd(c, buf.wrapping_add(4));
            wr(c, b.wrapping_add(BIGINT_WDS), 1);
            wr(c, x, z);
            Ok((k.wrapping_add(32), 1u32))
        }
    })?;
    if de != 0 {
        wr(c, e, de.wrapping_add(k.wrapping_sub(DOUBLE_UNIT_EXP)));
        wr(c, bits, DOUBLE_P.wrapping_sub(k));
    } else {
        wr(c, e, k.wrapping_sub(DOUBLE_UNIT_EXP - 1));
        let top = rd(c, x.wrapping_add(i << 2).wrapping_sub(4));
        let h = crate::softfp::call_hi0bits_a(c, top)?;
        wr(c, bits, (i << 5).wrapping_sub(h));
    }
    Ok(b)
}

fn a_d2b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = d2b(c, arg(c, 0), c.g[A1][0], arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

// --- __ratio (0x421400) ------------------------------------------------------------------------

/// `double __ratio(_Bigint *a, _Bigint *b)`: `a / b` as a double: both through `__b2d`, the
/// exponent difference `ka - kb + 32 * (a->wds - b->wds)` folded into the larger one's high
/// word, then a soft-float divide. The result is the IEEE bit pattern.
pub fn ratio(c: &mut Cpu, a: u32, b: u32) -> R<u64> {
    let (mut da, mut db, ka, kb) = lend(c, 8, |c, buf| -> R<(u64, u64, u32, u32)> {
        let da = callx(c, B2D, &[w(a), w(buf)])?;
        let db = callx(c, B2D, &[w(b), w(buf.wrapping_add(4))])?;
        let ka = rd(c, buf);
        let kb = rd(c, buf.wrapping_add(4));
        Ok((da, db, ka, kb))
    })?;
    let wa = rd(c, a.wrapping_add(BIGINT_WDS));
    let wb = rd(c, b.wrapping_add(BIGINT_WDS));
    let k = (ka.wrapping_sub(kb) as i32).wrapping_add((wa.wrapping_sub(wb) as i32) << 5);
    let shift = (k as u32) << 20;
    if k > 0 {
        // word0(da) += k * Exp_msk1
        let hi = ((da >> 32) as u32).wrapping_add(shift);
        da = (da & 0xffff_ffff) | ((hi as u64) << 32);
    } else {
        // word0(db) -= k * Exp_msk1
        let hi = ((db >> 32) as u32).wrapping_sub(shift);
        db = (db & 0xffff_ffff) | ((hi as u64) << 32);
    }
    callx(c, DIVDF3, &[da, db])
}

fn a_ratio(c: &mut Cpu) {
    adapt(c, e_ratio)
}

fn e_ratio(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ratio(c, a.w(0), a.w(1))?))
}

// --- _mprec_log10 (0x4214c0) -------------------------------------------------------------------

/// `double _mprec_log10(int dig)`: `tens[dig]` for `dig < 24` (the table read is not bounded
/// below, as in newlib), else 1.0 multiplied by 10.0 `dig` times. The result is the IEEE bit
/// pattern.
pub fn mprec_log10(c: &mut Cpu, dig: i32) -> R<u64> {
    if dig < 24 {
        return Ok(c.ld(TENS.wrapping_add((dig as u32) << 3)));
    }
    let mut v = DOUBLE_ONE;
    let mut n = dig;
    while n > 0 {
        v = callx(c, MULDF3, &[v, DOUBLE_TEN])?;
        n -= 1;
    }
    Ok(v)
}

fn a_mprec_log10(c: &mut Cpu) {
    adapt(c, e_mprec_log10)
}

fn e_mprec_log10(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mprec_log10(c, a.w(0) as i32)?))
}

// --- vfprintf_RoundDigits (0x41ae00) -----------------------------------------------------------

/// `int vfprintf_RoundDigits(char *s, int n)`: round the digit string `s` to `n` digits for
/// `%f`-style output (the digit at `s[n - 1]` decides: `'5'` or above rounds up, a `'9'` carries
/// leftward); 1, or 0 when a carry ripples past the leading digit.
pub fn vfprintf_round_digits(c: &mut Cpu, s: u32, n: i32) -> u32 {
    let mut i = n.wrapping_sub(1);
    if n <= 0 {
        return 1;
    }
    let mut at = s.wrapping_add(i as u32);
    if (c.lb(at) as i64) < b'5' as i64 {
        return 1;
    }
    c.sb(at, b'0' as u64);
    // Propagate the carry leftward over any trailing '9's.
    loop {
        i = i.wrapping_sub(1);
        at = at.wrapping_sub(1);
        if i > 0 && c.lb(at) == b'9' as u64 {
            c.sb(at, b'0' as u64);
            continue;
        }
        break;
    }
    let p = s.wrapping_add(i as u32);
    let digit = c.lbu(p) as u32;
    if c.lb(p) != b'9' as u64 {
        c.sb(p, digit.wrapping_add(1) as u64);
        return 1;
    }
    0
}

fn a_round_digits(c: &mut Cpu) {
    adapt(c, e_round_digits)
}

fn e_round_digits(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfprintf_round_digits(c, a.w(0), a.w(1) as i32)))
}

// --- atof (0x4187a0), fcvt (0x418d48), fcvtf (0x418d68) ----------------------------------------

/// `double atof(const char *s)`: `strtod(s, NULL)`. The result is the IEEE bit pattern.
pub fn atof(c: &mut Cpu, s: u32) -> R<u64> {
    callx(c, STRTOD, &[w(s), 0])
}

fn a_atof(c: &mut Cpu) {
    adapt(c, e_atof)
}

fn e_atof(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(atof(c, a.w(0))?))
}

/// `char *fcvt(double value, int ndigit, int *decpt, int *sign)`: `fcvtbuf` with a NULL buffer
/// (`t0`), so the digits land in the reent buffer.
pub fn fcvt(c: &mut Cpu, value: u64, ndigit: u32, decpt: u32, sign: u32) -> R<u32> {
    Ok(callx(c, FCVTBUF, &[value, w(ndigit), w(decpt), w(sign), 0])? as u32)
}

fn a_fcvt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fcvt(c, c.g[A0][0], arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

/// `char *fcvtf(float value, int ndigit, int *decpt, int *sign)`: widen to double, then `fcvt`.
pub fn fcvtf(c: &mut Cpu, value: u32, ndigit: u32, decpt: u32) -> R<u32> {
    // (The old body passes its own first three arguments on, behind the widened double.)
    let d = callx(c, EXTENDSFDF2, &[w(value)])?;
    Ok(callx(c, FCVT, &[d, w(value), w(ndigit), w(decpt)])? as u32)
}

fn a_fcvtf(c: &mut Cpu) {
    adapt(c, e_fcvtf)
}

fn e_fcvtf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fcvtf(c, a.w(0), a.w(1), a.w(2))?))
}

// --- Wrappers: gcvtf, ecvt, ecvtf, gcvt, strtod, strtof, __i2b ---------------------------------

#[inline]
fn rb(c: &mut Cpu, a: u32) -> u8 {
    c.lbu(a) as u8
}

#[inline]
fn wb(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

/// `char *gcvtf(float value, int ndigit, char *buf)`: widen to double, then `gcvt`. (The old body
/// passes its own first two arguments on, behind the widened double, and drops `buf`.)
pub fn gcvtf(c: &mut Cpu, value: u32, ndigit: u32) -> R<u32> {
    let d = callx(c, EXTENDSFDF2, &[w(value)])?;
    Ok(callx(c, GCVT_DISPATCH, &[d, w(value), w(ndigit)])? as u32)
}

fn a_gcvtf(c: &mut Cpu) {
    adapt(c, e_gcvtf)
}

fn e_gcvtf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(gcvtf(c, a.w(0), a.w(1))?))
}

/// `char *ecvt(double value, int ndigit, int *decpt, int *sign)`: `ecvtbuf` with a NULL buffer
/// (`t0`), so the digits land in the reent buffer.
pub fn ecvt(c: &mut Cpu, value: u64, ndigit: u32, decpt: u32, sign: u32) -> R<u32> {
    Ok(callx(c, ECVTBUF, &[value, w(ndigit), w(decpt), w(sign), 0])? as u32)
}

fn a_ecvt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ecvt(c, c.g[A0][0], arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

/// `char *ecvtf(float value, int ndigit, int *decpt, int *sign)`: widen to double, then `ecvt`
/// (the old body passes its own first three arguments on, behind the widened double).
pub fn ecvtf(c: &mut Cpu, value: u32, ndigit: u32, decpt: u32) -> R<u32> {
    let d = callx(c, EXTENDSFDF2, &[w(value)])?;
    Ok(callx(c, ECVT, &[d, w(value), w(ndigit), w(decpt)])? as u32)
}

fn a_ecvtf(c: &mut Cpu) {
    adapt(c, e_ecvtf)
}

fn e_ecvtf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ecvtf(c, a.w(0), a.w(1), a.w(2))?))
}

/// `char *gcvt(double value, int ndigit, char *buf)`: a leading `'-'` for negatives (one digit
/// less), then `_gcvt(_impure_ptr, value, ndigit, buf, 'g', 0)`; `buf`, or NULL when `_gcvt`
/// returns NULL.
pub fn gcvt(c: &mut Cpu, value: u64, ndigit: u32, buf: u32) -> R<u32> {
    let cmp = callx(c, CMPDF2, &[value, 0])?;
    let mut out = buf;
    let mut ndigit = ndigit;
    if (cmp as i64) < 0 {
        wb(c, buf, b'-');
        out = buf.wrapping_add(1);
        ndigit = ndigit.wrapping_sub(1);
    }
    let reent = rd(c, IMPURE_PTR);
    let r = callx(
        c,
        GCVT_R,
        &[w(reent), value, w(ndigit), w(out), b'g' as u64, 0],
    )?;
    Ok(if r == 0 { 0 } else { buf })
}

fn a_gcvt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gcvt(c, c.g[A0][0], arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

/// `double strtod(const char *s, char **end)`: `_strtod_r(_impure_ptr, s, end)`. The result is
/// the IEEE bit pattern.
pub fn strtod(c: &mut Cpu, s: u32, end: u32) -> R<u64> {
    let reent = rd(c, IMPURE_PTR);
    callx(c, STRTOD_R, &[w(reent), w(s), w(end)])
}

fn a_strtod(c: &mut Cpu) {
    adapt(c, e_strtod)
}

fn e_strtod(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(strtod(c, a.w(0), a.w(1))?))
}

/// `float strtof(const char *s, char **end)`: `strtod` narrowed with `__truncdfsf2`. The result
/// is the float's bit pattern.
pub fn strtof(c: &mut Cpu, s: u32, end: u32) -> R<u32> {
    let d = callx(c, STRTOD, &[w(s), w(end)])?;
    Ok(callx(c, TRUNCDFSF2, &[d])? as u32)
}

fn a_strtof(c: &mut Cpu) {
    adapt(c, e_strtof)
}

fn e_strtof(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strtof(c, a.w(0), a.w(1))?))
}

/// `_Bigint *__i2b(struct _reent *r, int i)`: a one-word Bigint holding `i`.
pub fn i2b(c: &mut Cpu, r: u32, i: u32) -> R<u32> {
    let b = call_balloc(c, r, 1)?;
    wr(c, b.wrapping_add(BIGINT_X), i);
    wr(c, b.wrapping_add(BIGINT_WDS), 1);
    Ok(b)
}

fn a_i2b(c: &mut Cpu) {
    adapt(c, e_i2b)
}

fn e_i2b(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(i2b(c, a.w(0), a.w(1))?))
}

// --- quorem (0x422560) ---------------------------------------------------------------------------

/// Drop the zero words off the top of `b` after a subtraction (`while (--bxe > bx && !*bxe) --n;
/// b->wds = n`), when the top word `*bxe` became zero: `n` is the index of that word; the new
/// `wds` is stored and returned (nothing changes when the top word is nonzero).
fn quorem_trim(c: &mut Cpu, b: u32, mut n: i32) -> i32 {
    let bx = b.wrapping_add(BIGINT_X);
    let bxe = bx.wrapping_add((n as u32) << 2);
    if rd(c, bxe) != 0 {
        return n;
    }
    let mut e = bxe.wrapping_sub(4);
    while bx < e && rd(c, e) == 0 {
        n = n.wrapping_sub(1);
        e = e.wrapping_sub(4);
    }
    wr(c, b.wrapping_add(BIGINT_WDS), n as u32);
    n
}

/// `int quorem(_Bigint *b, _Bigint *S)`: `b -= q * S` for the quotient digit `q = b.top / (S.top
/// + 1)` (an estimate), then one more `S` (and `q + 1`) when `b >= S` still; the digits go
/// 16 bits at a time. Returns `q`; 0 and nothing touched when `b` has fewer words than `S`.
pub fn quorem(c: &mut Cpu, b: u32, s: u32) -> R<u32> {
    let mut n = rd(c, s.wrapping_add(BIGINT_WDS)) as i32;
    if (rd(c, b.wrapping_add(BIGINT_WDS)) as i32) < n {
        return Ok(0);
    }
    n = n.wrapping_sub(1);
    let sx0 = s.wrapping_add(BIGINT_X);
    let bx0 = b.wrapping_add(BIGINT_X);
    let sxe = sx0.wrapping_add((n as u32) << 2);
    let bxe = bx0.wrapping_add((n as u32) << 2);
    let den = rd(c, sxe).wrapping_add(1);
    // (`divu` by zero leaves all ones.)
    let est = rd(c, bxe).checked_div(den).unwrap_or(u32::MAX);
    if est != 0 {
        let (mut sp, mut bp) = (sx0, bx0);
        let (mut borrow, mut carry) = (0i32, 0u32);
        loop {
            let si = rd(c, sp);
            sp = sp.wrapping_add(4);
            let ys = (si & 0xffff).wrapping_mul(est).wrapping_add(carry);
            let zs = (si >> 16).wrapping_mul(est).wrapping_add(ys >> 16);
            carry = zs >> 16;
            let bv = rd(c, bp);
            let y = ((bv & 0xffff) as i32)
                .wrapping_sub((ys & 0xffff) as i32)
                .wrapping_add(borrow);
            borrow = y >> 16;
            let z = ((bv >> 16) as i32)
                .wrapping_sub((zs & 0xffff) as i32)
                .wrapping_add(borrow);
            borrow = z >> 16;
            wr(c, bp, ((z as u32) << 16) | (y as u32 & 0xffff));
            bp = bp.wrapping_add(4);
            if sxe < sp {
                break;
            }
        }
        n = quorem_trim(c, b, n);
    }
    if (callx(c, MCMP, &[w(b), w(s)])? as i64) < 0 {
        return Ok(est);
    }
    let (mut sp, mut bp) = (sx0, bx0);
    let (mut borrow, mut carry) = (0i32, 0u32);
    loop {
        let si = rd(c, sp);
        sp = sp.wrapping_add(4);
        let ys = (si & 0xffff).wrapping_add(carry);
        let zs = (si >> 16).wrapping_add(ys >> 16);
        carry = zs >> 16;
        let bv = rd(c, bp);
        let y = ((bv & 0xffff) as i32)
            .wrapping_sub((ys & 0xffff) as i32)
            .wrapping_add(borrow);
        borrow = y >> 16;
        let z = ((bv >> 16) as i32)
            .wrapping_sub((zs & 0xffff) as i32)
            .wrapping_add(borrow);
        borrow = z >> 16;
        wr(c, bp, ((z as u32) << 16) | (y as u32 & 0xffff));
        bp = bp.wrapping_add(4);
        if sxe < sp {
            break;
        }
    }
    quorem_trim(c, b, n);
    Ok(est.wrapping_add(1))
}

fn a_quorem(c: &mut Cpu) {
    adapt(c, e_quorem)
}

fn e_quorem(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(quorem(c, a.w(0), a.w(1))?))
}

// --- fcvtbuf (0x4218d8), ecvtbuf (0x421a50) -------------------------------------------------------

/// The buffer `fcvtbuf`/`ecvtbuf` write into when the caller gives none: the reent's
/// (`_cvtbuf`, `_cvtlen` bytes), grown through `_realloc_r` to `ndigits + 1` when `ndigits` is
/// not below its size. NULL when the growth fails.
fn cvt_buffer(c: &mut Cpu, ndigits: i32) -> R<u32> {
    let r = rd(c, IMPURE_PTR);
    let cap = rd(c, r.wrapping_add(REENT_CVTLEN)) as i32;
    if ndigits >= cap {
        let size = (ndigits as u32).wrapping_add(1);
        let old = rd(c, r.wrapping_add(REENT_CVTBUF));
        let new = crate::malloc::call_realloc_r(c, r, old, size)?;
        if new == 0 {
            return Ok(0);
        }
        let r = rd(c, IMPURE_PTR);
        wr(c, r.wrapping_add(REENT_CVTBUF), new);
        wr(c, r.wrapping_add(REENT_CVTLEN), size);
    }
    let r = rd(c, IMPURE_PTR);
    Ok(rd(c, r.wrapping_add(REENT_CVTBUF)))
}

/// `_dtoa_r(_impure_ptr, v, mode, ndigits, decpt, sign, &end)`: the digit string and its end.
fn dtoa(c: &mut Cpu, v: u64, mode: u32, ndigits: u32, decpt: u32, sign: u32) -> R<(u32, u32)> {
    let reent = rd(c, IMPURE_PTR);
    lend(c, 16, |c, cell| {
        let p = callx(
            c,
            DTOA_R,
            &[w(reent), v, w(mode), w(ndigits), w(decpt), w(sign), w(cell)],
        )? as u32;
        let end = rd(c, cell);
        Ok((p, end))
    })
}

/// `char *fcvtbuf(double v, int ndigits, int *decpt, int *sign, char *buf)`: `v` with `ndigits`
/// digits after the point (mode 3; mode 2 for `|v| < 1`, where `ndigits` count from the first
/// significant one), digits copied into `buf` (the reent's buffer when NULL) and padded with
/// `'0'` up to `ndigits`, then a NUL. Returns the buffer, NULL when it cannot be grown.
pub fn fcvtbuf(c: &mut Cpu, v: u64, ndigits: u32, decpt: u32, sign: u32, buf: u32) -> R<u32> {
    let nd = ndigits as i32;
    let mut out = buf;
    if out == 0 {
        out = cvt_buffer(c, nd)?;
        if out == 0 {
            return Ok(0);
        }
    }
    let start = out;
    let mut mode = 3;
    if (callx(c, CMPDF2, &[v, DOUBLE_ONE])? as i64) < 0
        && (callx(c, CMPDF2, &[v, DOUBLE_MINUS_ONE])? as i64) > 0
    {
        mode = 2;
    }
    let (mut p, end) = dtoa(c, v, mode, ndigits, decpt, sign)?;
    let mut count = 0i32;
    // (The old body compares the 64-bit registers: the same for addresses below 2 GB.)
    while p < end {
        let b = rb(c, p);
        count = count.wrapping_add(1);
        p = p.wrapping_add(1);
        wb(c, out, b);
        out = out.wrapping_add(1);
    }
    let mut pad = nd.wrapping_sub(count);
    if count < nd {
        loop {
            wb(c, out, b'0');
            pad = pad.wrapping_sub(1);
            out = out.wrapping_add(1);
            if pad == 0 {
                break;
            }
        }
    }
    wb(c, out, 0);
    Ok(start)
}

fn a_fcvtbuf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fcvtbuf(c, c.g[A0][0], arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done(c, ra, r);
}

/// `char *ecvtbuf(double v, int ndigits, int *decpt, int *sign, char *buf)`: `ndigits`
/// significant digits of `v` (mode 2), copied into `buf` (the reent's buffer when NULL) and
/// padded with `'0'` up to `ndigits`, then a NUL. Returns the buffer, NULL when it cannot be
/// grown.
pub fn ecvtbuf(c: &mut Cpu, v: u64, ndigits: u32, decpt: u32, sign: u32, buf: u32) -> R<u32> {
    let nd = ndigits as i32;
    let mut out = buf;
    if out == 0 {
        out = cvt_buffer(c, nd)?;
        if out == 0 {
            return Ok(0);
        }
    }
    let start = out;
    let (mut p, end) = dtoa(c, v, 2, ndigits, decpt, sign)?;
    let mut count = 0i32;
    while p < end {
        let b = rb(c, p);
        count = count.wrapping_add(1);
        p = p.wrapping_add(1);
        wb(c, out, b);
        out = out.wrapping_add(1);
    }
    let mut pad = nd.wrapping_sub(count);
    if count < nd {
        loop {
            wb(c, out, b'0');
            out = out.wrapping_add(1);
            pad = pad.wrapping_sub(1);
            if pad == 0 {
                break;
            }
        }
    }
    wb(c, out, 0);
    Ok(start)
}

fn a_ecvtbuf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ecvtbuf(c, c.g[A0][0], arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done(c, ra, r);
}

// --- print_f (0x421530), print_e (0x4216e8) -------------------------------------------------------

/// `_dtoa_r(reent, v, mode, ndigits, ...)` with the decimal point, sign and end cells in a small
/// stack buffer: the digits and the decimal point position (9999 for an infinity or NaN).
fn print_dtoa(c: &mut Cpu, reent: u32, v: u64, mode: u32, ndigits: u32) -> R<(u32, i32)> {
    lend(c, 16, |c, cell| {
        let p = callx(
            c,
            DTOA_R,
            &[
                w(reent),
                v,
                w(mode),
                w(ndigits),
                w(cell),
                w(cell.wrapping_add(4)),
                w(cell.wrapping_add(8)),
            ],
        )? as u32;
        Ok((p, rd(c, cell) as i32))
    })
}

/// `void print_f(reent *r, char *buf, double v, int ndigits, <unused>, int alt, int mode)`:
/// `%f`-style text of `v` into `buf` from `_dtoa_r`'s digits: the integer digits (zero filled up
/// to the point), then the point (a `'0'` before it when there are no integer digits; none when
/// `alt` is clear and no digits follow), zeros for a negative point position, the fraction
/// digits, and zeros up to `ndigits` places. An infinity or NaN is `strcpy`'d. (The old body
/// leaves scratch in `v0`; no caller reads it.)
pub fn print_f(
    c: &mut Cpu,
    reent: u32,
    buf: u32,
    v: u64,
    ndigits: u32,
    alt: u32,
    mode: u32,
) -> R<()> {
    let (digits, mut decpt) = print_dtoa(c, reent, v, mode, ndigits)?;
    if decpt == 9999 {
        callx(c, STRCPY, &[w(buf), w(digits)])?;
        return Ok(());
    }
    let mut prec = ndigits as i32;
    let (mut p, mut out) = (digits, buf);
    while rb(c, p) != 0 && decpt > 0 {
        let b = rb(c, p);
        p = p.wrapping_add(1);
        wb(c, out, b);
        out = out.wrapping_add(1);
        decpt = decpt.wrapping_sub(1);
    }
    while decpt > 0 {
        wb(c, out, b'0');
        out = out.wrapping_add(1);
        decpt = decpt.wrapping_sub(1);
    }
    if alt == 0 && rb(c, p) == 0 {
        wb(c, out, 0);
        return Ok(());
    }
    if p == digits {
        wb(c, out, b'0');
        out = out.wrapping_add(1);
    }
    wb(c, out, b'.');
    out = out.wrapping_add(1);
    if decpt < 0 && prec > 0 {
        loop {
            wb(c, out, b'0');
            out = out.wrapping_add(1);
            decpt = decpt.wrapping_add(1);
            prec = prec.wrapping_sub(1);
            if decpt >= 0 || prec <= 0 {
                break;
            }
        }
    }
    while rb(c, p) != 0 && prec > 0 {
        let b = rb(c, p);
        wb(c, out, b);
        p = p.wrapping_add(1);
        out = out.wrapping_add(1);
        prec = prec.wrapping_sub(1);
    }
    while prec > 0 {
        wb(c, out, b'0');
        out = out.wrapping_add(1);
        prec = prec.wrapping_sub(1);
    }
    wb(c, out, 0);
    Ok(())
}

fn a_print_f(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let buf = arg(c, 1);
    let r = print_f(
        c,
        arg(c, 0),
        buf,
        c.g[A2][0],
        arg(c, 3),
        arg(c, 5),
        arg(c, 6),
    );
    // (The result is the buffer: the old body's `v0` is scratch nobody reads.)
    done(c, ra, r.map(|()| buf));
}

/// `void print_e(reent *r, char *buf, double v, int ndigits, char ch, int alt)`: `%e`-style text
/// of `v` into `buf` from `_dtoa_r`'s `ndigits + 1` significant digits: the first digit, the point
/// (when `alt` is set or `ndigits` is not 0), the other digits, zeros up to `ndigits` places for
/// `'e'`/`'E'` (`'g'`/`'G'` become `'e'`/`'E'` without the zeros), then `ch`, the exponent's sign
/// and its two or three digits. An infinity or NaN is `strcpy`'d. (As `print_f`, `v0` is
/// scratch.)
pub fn print_e(
    c: &mut Cpu,
    reent: u32,
    buf: u32,
    v: u64,
    ndigits: u32,
    ch: u32,
    alt: u32,
) -> R<()> {
    let style = (ch as u8 as i8) as i32;
    let (digits, decpt) = print_dtoa(c, reent, v, 2, ndigits.wrapping_add(1))?;
    if decpt == 9999 {
        callx(c, STRCPY, &[w(buf), w(digits)])?;
        return Ok(());
    }
    let mut prec = ndigits as i32;
    let (mut p, mut out) = (digits, buf);
    let first = rb(c, p);
    p = p.wrapping_add(1);
    wb(c, out, first);
    out = out.wrapping_add(1);
    if alt != 0 || prec != 0 {
        wb(c, out, b'.');
        out = out.wrapping_add(1);
    }
    while rb(c, p) != 0 && prec > 0 {
        let b = rb(c, p);
        wb(c, out, b);
        p = p.wrapping_add(1);
        out = out.wrapping_add(1);
        prec = prec.wrapping_sub(1);
    }
    let mut style = style;
    if style == b'g' as i32 {
        style = b'e' as i32;
    } else if style == b'G' as i32 {
        style = b'E' as i32;
    } else {
        while prec > 0 {
            wb(c, out, b'0');
            out = out.wrapping_add(1);
            prec = prec.wrapping_sub(1);
        }
    }
    wb(c, out, style as u8);
    out = out.wrapping_add(1);
    let mut e = decpt.wrapping_sub(1);
    if e >= 0 {
        wb(c, out, b'+');
    } else {
        e = e.wrapping_neg();
        wb(c, out, b'-');
    }
    out = out.wrapping_add(1);
    if e >= 100 {
        let hundreds = e / 100;
        wb(c, out, (hundreds as u8).wrapping_add(b'0'));
        out = out.wrapping_add(1);
        e = e.wrapping_sub(hundreds.wrapping_mul(100));
    }
    let tens = e / 10;
    wb(c, out, (tens as u8).wrapping_add(b'0'));
    out = out.wrapping_add(1);
    wb(c, out.wrapping_add(1), 0);
    let units = e.wrapping_sub(tens.wrapping_mul(10));
    wb(c, out, (units as u8).wrapping_add(b'0'));
    Ok(())
}

fn a_print_e(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let buf = arg(c, 1);
    let r = print_e(
        c,
        arg(c, 0),
        buf,
        c.g[A2][0],
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done(c, ra, r.map(|()| buf));
}

// --- vfprintf_FloatToStr (0x41af88) ---------------------------------------------------------------

/// Reverse the `n` characters at `at` in place (the old body's inlined `StrReverse`).
fn reverse_digits(c: &mut Cpu, at: u32, n: i32) {
    let mut last = n.wrapping_sub(1);
    if last <= 0 {
        return;
    }
    let (mut front, mut back) = (at, at.wrapping_add(last as u32));
    let mut swaps = 0i32;
    loop {
        let (hi, lo) = (rb(c, back), rb(c, front));
        swaps = swaps.wrapping_add(1);
        last = last.wrapping_sub(1);
        wb(c, front, hi);
        wb(c, back, lo);
        front = front.wrapping_add(1);
        back = back.wrapping_sub(1);
        if !(swaps < last) {
            break;
        }
    }
}

/// `char *vfprintf_FloatToStr(double x, int prec, char style, int trim, char *sign)`: the digits
/// of a `%e`/`%f`/`%g` conversion in a static buffer, which is returned. An infinity or NaN copies
/// `"Inf"`, `"-Inf"` or `"NaN"`. Otherwise a negative `x` puts `'-'` in `*sign` (or at the start
/// of the buffer when `sign` is NULL) and the magnitude is converted with soft-float arithmetic:
/// the integer digits by `fmod(ip, 10)` (at most 163), then the fraction digits by repeated
/// `* 10` until `prec` places (after the point for `'f'`, after the first digit otherwise), the
/// remainder is below an error bound growing from 2^-54, or above one minus it; one more digit is
/// rounded from the remainder and `vfprintf_RoundDigits` carries it (a carry out of the first
/// digit makes it `'1'` and moves the point or exponent). The point goes in unless `prec` is 0,
/// `trim` drops trailing zeros and a bare point, and styles other than `'f'` append `style`, the
/// exponent's sign and at least two digits. A number below one in those styles is first scaled by
/// 10 into [1, 10) and then divided by 10, so its digits come from the fraction loop.
///
/// The doubles are bit patterns and every operation a call by address (the soft-float routines
/// are their own units); the integers are `i32`s as the old body's registers held them.
pub fn float_to_str(c: &mut Cpu, x: u64, prec: u32, style: u32, trim: u32, sign: u32) -> R<u32> {
    let style = (style as u8 as i8) as i32;
    let fixed = style == b'f' as i32;
    let prec = prec as i32;
    let high = (x >> 32) as u32;
    let fields = high >> DOUBLE_MANT_HI_BITS;
    if fields & 0x7ff == 0x7ff {
        let nan = high & 0xf_ffff != 0 || x as u32 != 0;
        if nan {
            let word = rd(c, FTS_NAN);
            wr(c, FTS_BUF, word);
        } else if fields & 0x800 != 0 {
            let (word, byte) = (rd(c, FTS_NEG_INF), rb(c, FTS_NEG_INF.wrapping_add(4)));
            wr(c, FTS_BUF, word);
            wb(c, FTS_BUF.wrapping_add(4), byte);
        } else {
            let word = rd(c, FTS_INF);
            wr(c, FTS_BUF, word);
        }
        return Ok(FTS_BUF);
    }
    let mut x = x;
    let mut s5 = prec;
    let mut s4 = 0i32;
    let s6;
    if (callx(c, CMPDF2, &[x, 0])? as i64) >= 0 {
        s6 = FTS_BUF;
    } else {
        if sign != 0 {
            wb(c, sign, b'-');
            s6 = FTS_BUF;
        } else {
            wb(c, FTS_BUF, b'-');
            s6 = FTS_BUF.wrapping_add(1);
        }
        x = callx(c, SUBDF3, &[0, x])?;
    }
    // The integer digits, least significant first, then reversed.
    let mut s3 = 0i32;
    if (callx(c, CMPDF2, &[x, DOUBLE_ONE])? as i64) >= 0 {
        let mut ip = callx(c, FLOOR, &[x])?;
        x = callx(c, SUBDF3, &[x, ip])?;
        while s4 < 163 {
            let m = callx(c, FMOD, &[ip, DOUBLE_TEN])?;
            let d = callx(c, FIXDFSI, &[m])?;
            wb(
                c,
                s6.wrapping_add(s4 as u32),
                (d as u32).wrapping_add(b'0' as u32) as u8,
            );
            let df = callx(c, FLOATSIDF, &[d])?;
            s4 = s4.wrapping_add(1);
            let t = callx(c, SUBDF3, &[ip, df])?;
            ip = callx(c, DIVDF3, &[t, DOUBLE_TEN])?;
            if (callx(c, CMPDF2, &[ip, DOUBLE_ONE])? as i64) < 0 {
                break;
            }
        }
        reverse_digits(c, s6, s4);
        s3 = s4;
    }
    // No integer digits: scale into [1, 10) (not for 'f', which writes the '0' before the point).
    if s3 == 0 {
        if fixed {
            s4 = 1;
            wb(c, s6, b'0');
        } else {
            if callx(c, CMPDF2, &[x, 0])? != 0 {
                loop {
                    x = callx(c, MULDF3, &[x, DOUBLE_TEN])?;
                    let scaled = (callx(c, CMPDF2, &[x, DOUBLE_ONE])? as i64) >= 0;
                    if scaled || s3 < -1020 {
                        break;
                    }
                    s3 = s3.wrapping_sub(1);
                }
                s3 = s3.wrapping_sub(1);
            }
            if (callx(c, CMPDF2, &[x, DOUBLE_ONE])? as i64) >= 0 {
                s5 = prec.wrapping_add(1);
                x = callx(c, DIVDF3, &[x, DOUBLE_TEN])?;
            }
        }
    }
    // The index of the rounding digit.
    let mut s1 = if s3 < 0 {
        s5
    } else if fixed {
        s5.wrapping_add(if s3 > 0 { s3 } else { 1 })
    } else {
        s5.wrapping_add(1)
    };
    // The fraction digits.
    let fp = s1.wrapping_add(1);
    let mut eps = DOUBLE_EPS;
    let mut digit;
    loop {
        x = callx(c, MULDF3, &[x, DOUBLE_TEN])?;
        let d = callx(c, FIXDFSI, &[x])?;
        digit = d as u32;
        let df = callx(c, FLOATSIDF, &[d])?;
        x = callx(c, SUBDF3, &[x, df])?;
        eps = callx(c, MULDF3, &[eps, DOUBLE_TEN])?;
        if !(s4 < s1) {
            break;
        }
        if (callx(c, CMPDF2, &[x, eps])? as i64) < 0 {
            break;
        }
        let near = callx(c, SUBDF3, &[DOUBLE_ONE, eps])?;
        if (callx(c, CMPDF2, &[x, near])? as i64) > 0 {
            break;
        }
        wb(
            c,
            s6.wrapping_add(s4 as u32),
            digit.wrapping_add(b'0' as u32) as u8,
        );
        s4 = s4.wrapping_add(1);
    }
    // The last digit, rounded up from a remainder of at least 0.5, zeros up to index s1, then
    // the carry through the digits.
    if (callx(c, CMPDF2, &[x, DOUBLE_HALF])? as i64) >= 0 {
        digit = digit.wrapping_add(1);
    }
    wb(
        c,
        s6.wrapping_add(s4 as u32),
        digit.wrapping_add(b'0' as u32) as u8,
    );
    s4 = s4.wrapping_add(1);
    if !(s1 < s4) {
        loop {
            wb(c, s6.wrapping_add(s4 as u32), b'0');
            s4 = s4.wrapping_add(1);
            if s1 < s4 {
                break;
            }
        }
    }
    if callx(c, ROUND_DIGITS, &[w(s6), w(fp as u32)])? == 0 {
        wb(c, s6, b'1');
        s1 = fp;
        s3 = s3.wrapping_add(1);
    }
    // The point.
    if prec == 0 {
        s1 = s1.wrapping_sub(1);
    } else {
        let mut at = 1i32;
        if fixed && !(s3 < 1) {
            at = s3;
        }
        let point = s6.wrapping_add(at as u32);
        let mut s4 = s1;
        if at < s1 {
            let mut to = s1.wrapping_add(s6 as i32) as u32;
            loop {
                let b = rb(c, to.wrapping_sub(1));
                s4 = s4.wrapping_sub(1);
                let more = at < s4;
                wb(c, to, b);
                to = to.wrapping_sub(1);
                if !more {
                    break;
                }
            }
        }
        wb(c, point, b'.');
    }
    // Trailing zeros and a bare point.
    if trim != 0 {
        let (last, before) = if s1 != 0 && rb(c, s6.wrapping_add(s1 as u32)) != b'0' {
            (rb(c, s6.wrapping_add(s1 as u32)), s1.wrapping_sub(1))
        } else {
            if s1 != 0 {
                // Skip the zeros down to index 0.
                s1 = s1.wrapping_sub(1);
                while s1 != 0 && rb(c, s6.wrapping_add(s1 as u32)) == b'0' {
                    s1 = s1.wrapping_sub(1);
                }
            }
            (rb(c, s6.wrapping_add(s1 as u32)), s1.wrapping_sub(1))
        };
        if last == b'.' {
            s1 = before;
        }
    }
    // The end: the NUL for 'f'; otherwise the style, the exponent's sign, its digits.
    if fixed {
        wb(c, s6.wrapping_add(s1 as u32).wrapping_add(1), 0);
        return Ok(FTS_BUF);
    }
    s1 = s1.wrapping_add(1);
    wb(c, s6.wrapping_add(s1 as u32), style as u8);
    if s3 >= 0 {
        let e = s3.wrapping_sub(1);
        s1 = s1.wrapping_add(1);
        if s3 != 0 {
            s3 = e;
        }
        wb(c, s6.wrapping_add(s1 as u32), b'+');
        if s3 < 10 {
            s1 = s1.wrapping_add(1);
            wb(c, s6.wrapping_add(s1 as u32), b'0');
        }
    } else {
        s1 = s1.wrapping_add(1);
        wb(c, s6.wrapping_add(s1 as u32), b'-');
        if !(s3 < -9) {
            s1 = s1.wrapping_add(1);
            wb(c, s6.wrapping_add(s1 as u32), b'0');
        }
        s3 = s3.wrapping_neg();
    }
    s1 = s1.wrapping_add(1);
    callx(
        c,
        INT_TO_STR,
        &[w(s3 as u32), w(s6.wrapping_add(s1 as u32)), 10],
    )?;
    Ok(FTS_BUF)
}

fn a_float_to_str(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_to_str(c, c.g[A0][0], arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done(c, ra, r);
}

// --- _dtoa_r (0x422780) and _gcvt (0x421b98) ---------------------------------------------------
//
// `_dtoa_r` is newlib 1.9's `dtoa.c` (David Gay) as gcc 2.9x built it for the EE: the doubles go
// through the soft-float library (`__adddf3`, `__subdf3`, `__muldf3`, `__divdf3`, `__cmpdf2`,
// `__fixdfsi`, `__floatsidf`, `__floatdidf`), the exact arithmetic through the Bigint helpers of
// this unit. Every one of those stays a call by address, in the old order and with the old
// operand order (`__muldf3(tens[i], d)` is not `__muldf3(d, tens[i])`): the boundary test
// compares the call log with the generated twin's.
//
// Typed locals: `d`, `k`, `ilim`, ..., the Bigints `b`, `S`, `mhi`, `mlo` as pointers in a
// [`Dtoa`] value, the digit cursor `s`. Guest memory keeps only what a caller or a callee
// reads: the reent's `_result` / `_result_k`, the result string (a Bigint's storage), the
// `*decpt`, `*sign`, `*rve` cells and the `be`/`bbits` cells `__d2b` writes (a small buffer below
// `sp`).
//
// Not reproduced on purpose: cycle charges, event delivery at the loop heads, the stack frame,
// register garbage, and `spec_case` for modes 2..5 (dtoa.c never writes it there; the old body
// read stale stack, here it is false: no caller uses modes 4 and 5 with it set, and the
// fixture clears the stale slot).
//
// The `goto`s of `dtoa.c` are the methods that end in a [`Fin`]: `no_digits`, `one_digit`,
// `bump_up`, `roundoff`, `trim`; `Fin::Ret` is the `ret:` label (free `S`, `mlo`, `mhi`, then
// `ret1`), `Fin::Ret1` the `ret1:` label (free `b`, finish).

const DTR_ADDDF3: u32 = 0x0041_1f18;
const DTR_FLOATDIDF: u32 = 0x0041_1438;
const DTR_D2B: u32 = 0x0042_1280;
const DTR_POW5MULT: u32 = 0x0042_0bc8;
const DTR_LSHIFT: u32 = 0x0042_0cc8;
const DTR_MDIFF: u32 = 0x0042_0e90;
const DTR_QUOREM: u32 = 0x0042_2560;
const DTR_MPREC_LOG10: u32 = 0x0042_14c0;
const DTR_PRINT_E: u32 = 0x0042_16e8;

const DTR_BIGTENS: u32 = 0x0049_a9c0;
const DTR_BIGTEN_LAST: u32 = 0x0049_a9e0;
const DTR_STR_INFINITY: u32 = 0x0049_aaa0;
const DTR_STR_NAN: u32 = 0x0049_aab0;
const DTR_STR_ZERO: u32 = 0x0049_aab8;

const DTR_REENT_RESULT: u32 = 0x40;
const DTR_REENT_RESULT_K: u32 = 0x44;

/// `*decpt` of an infinity or a NaN.
const DTR_DECPT_SPECIAL: u32 = 9999;

const DTR_HALF: u64 = 0x3fe0_0000_0000_0000;
const DTR_ONE: u64 = 0x3ff0_0000_0000_0000;
const DTR_ONE_AND_HALF: u64 = 0x3ff8_0000_0000_0000;
const DTR_FIVE: u64 = 0x4014_0000_0000_0000;
const DTR_SEVEN: u64 = 0x401c_0000_0000_0000;
const DTR_TEN: u64 = 0x4024_0000_0000_0000;
/// 0.289529654602168, 0.1760912590558 and 0.301029995663981: `log10(d)` near 1.5 and per binary
/// exponent.
const DTR_LOG10_SLOPE: u64 = 0x3fd2_87a7_636f_4361;
const DTR_LOG10_AT_1_5: u64 = 0x3fc6_8a28_8b60_c8b3;
const DTR_LOG10_OF_2: u64 = 0x3fd3_4413_509f_79fb;
/// 0.0001.
const DTR_1E_MINUS_4: u64 = 0x3f1a_36e2_eb1c_432d;

fn d_add(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    callx(c, DTR_ADDDF3, &[a, b])
}

fn d_sub(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    callx(c, SUBDF3, &[a, b])
}

fn d_mul(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    callx(c, MULDF3, &[a, b])
}

fn d_div(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    callx(c, DIVDF3, &[a, b])
}

/// `__cmpdf2(a, b)` as the signed register (negative: below, 0: equal, positive: above).
fn d_cmp(c: &mut Cpu, a: u64, b: u64) -> R<i64> {
    Ok(callx(c, CMPDF2, &[a, b])? as i64)
}

/// `(int) a` through `__fixdfsi`.
fn d_fix(c: &mut Cpu, a: u64) -> R<i32> {
    Ok(callx(c, FIXDFSI, &[a])? as i32)
}

/// `(double) i` through `__floatsidf`.
fn d_float(c: &mut Cpu, i: i32) -> R<u64> {
    callx(c, FLOATSIDF, &[w(i as u32)])
}

/// A Bigint helper `f(reent, a, n)` (`__pow5mult`, `__lshift`, `__multiply`, `__mdiff`).
fn big3(c: &mut Cpu, f: u32, reent: u32, a: u32, n: u32) -> R<u32> {
    Ok(callx(c, f, &[w(reent), w(a), w(n)])? as u32)
}

/// `__multadd(reent, b, m, 0)`.
fn multadd0(c: &mut Cpu, reent: u32, b: u32, m: u32) -> R<u32> {
    Ok(callx(c, MULTADD, &[w(reent), w(b), w(m), 0])? as u32)
}

/// `__mcmp(a, b)` as the signed register.
fn big_cmp(c: &mut Cpu, a: u32, b: u32) -> R<i64> {
    Ok(callx(c, MCMP, &[w(a), w(b)])? as i64)
}

/// `quorem(b, s)`: the next quotient digit.
fn big_quorem(c: &mut Cpu, b: u32, s: u32) -> R<u32> {
    Ok(callx(c, DTR_QUOREM, &[w(b), w(s)])? as u32)
}

/// `_Bfree(reent, v)`.
fn big_free(c: &mut Cpu, reent: u32, v: u32) -> R<()> {
    callx(c, BFREE, &[w(reent), w(v)])?;
    Ok(())
}

/// What the digit generator does at the end: the `ret:` label or the `ret1:` label.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fin {
    /// `ret:` free `S`, `mhi`, `mlo`, then `ret1`.
    Ret,
    /// `ret1:` free `b` and finish.
    Ret1,
}

/// The state `_dtoa_r` carries through its phases.
struct Dtoa {
    reent: u32,
    decpt: u32,
    rve: u32,
    /// `d` (sign cleared), as the phases rewrite it.
    d: u64,
    /// The decimal exponent estimate.
    k: i32,
    /// The result string (the reent's `_result` Bigint) and the cursor in it.
    s0: u32,
    s: u32,
    ilim: i32,
    ilim1: i32,
    ndigits: i32,
    /// The Bigints: `b` (the mantissa), `S`, `mhi`, `mlo`.
    b: u32,
    big_s: u32,
    mhi: u32,
    mlo: u32,
}

impl Dtoa {
    /// `no_digits: k = -1 - ndigits`.
    fn no_digits(&mut self) -> Fin {
        self.k = !self.ndigits;
        Fin::Ret
    }

    /// `one_digit: *s++ = '1'; k++` (the cursor is at the start).
    fn one_digit(&mut self, c: &mut Cpu) -> Fin {
        wb(c, self.s0, b'1');
        self.s = self.s0.wrapping_add(1);
        self.k = self.k.wrapping_add(1);
        Fin::Ret
    }

    /// `bump_up: while (*--s == '9') if (s == s0) { k++; *s = '0'; break; } ++*s++;`, then `ret1`.
    fn bump_up(&mut self, c: &mut Cpu) -> Fin {
        self.s = self.s.wrapping_sub(1);
        while rb(c, self.s) == b'9' {
            if self.s == self.s0 {
                self.k = self.k.wrapping_add(1);
                wb(c, self.s, b'0');
                break;
            }
            self.s = self.s.wrapping_sub(1);
        }
        let digit = rb(c, self.s).wrapping_add(1);
        wb(c, self.s, digit);
        self.s = self.s.wrapping_add(1);
        Fin::Ret1
    }

    /// `roundoff: while (*--s == '9') if (s == s0) { k++; *s++ = '1'; goto ret; } ++*s++;` (the
    /// cursor one past the last digit), then `ret`.
    fn roundoff(&mut self, c: &mut Cpu) -> Fin {
        loop {
            self.s = self.s.wrapping_sub(1);
            let digit = rb(c, self.s);
            if digit != b'9' {
                wb(c, self.s, digit.wrapping_add(1));
                self.s = self.s.wrapping_add(1);
                return Fin::Ret;
            }
            if self.s == self.s0 {
                self.k = self.k.wrapping_add(1);
                wb(c, self.s, b'1');
                self.s = self.s.wrapping_add(1);
                return Fin::Ret;
            }
        }
    }

    /// `while (*--s == '0'); s++;` (the cursor one past the last digit), then `ret`.
    fn trim(&mut self, c: &mut Cpu) -> Fin {
        self.s = self.s.wrapping_sub(1);
        while rb(c, self.s) == b'0' {
            self.s = self.s.wrapping_sub(1);
        }
        self.s = self.s.wrapping_add(1);
        Fin::Ret
    }

    /// `ret:` free `S`; when there is an `mhi`, free `mlo` (if it is a Bigint of its own) and
    /// `mhi`.
    fn ret(&mut self, c: &mut Cpu) -> R<()> {
        big_free(c, self.reent, self.big_s)?;
        if self.mhi != 0 {
            if self.mlo != 0 && self.mlo != self.mhi {
                big_free(c, self.reent, self.mlo)?;
            }
            big_free(c, self.reent, self.mhi)?;
        }
        Ok(())
    }

    /// `ret1:` free `b`, terminate the string, `*decpt = k + 1`, `*rve = s`; the string.
    fn ret1(&mut self, c: &mut Cpu) -> R<u32> {
        big_free(c, self.reent, self.b)?;
        wb(c, self.s, 0);
        wr(c, self.decpt, self.k.wrapping_add(1) as u32);
        if self.rve != 0 {
            wr(c, self.rve, self.s);
        }
        Ok(self.s0)
    }

    /// `tens[i]` (8-byte doubles).
    fn tens(c: &mut Cpu, i: i32) -> u64 {
        c.ld(TENS.wrapping_add((i as u32) << 3))
    }

    /// `bigtens[i]`.
    fn bigtens(c: &mut Cpu, i: u32) -> u64 {
        c.ld(DTR_BIGTENS.wrapping_add(i << 3))
    }

    /// `*s++ = '0' + digit`.
    fn put_digit(&mut self, c: &mut Cpu, digit: i32) {
        wb(c, self.s, (b'0' as i32).wrapping_add(digit) as u8);
        self.s = self.s.wrapping_add(1);
    }
}

/// The powers of 2 and 5 in `b` and `S` (and `mhi`/`mlo` as `m2`, `m5`), the shape of the
/// number, and the mode, handed to the Bigint phase.
struct Bigs {
    b2: i32,
    b5: i32,
    s2: i32,
    s5: i32,
    be: i32,
    bbits: i32,
    denorm: bool,
    mode: i32,
    leftright: bool,
    k_check: bool,
}

/// `char *_dtoa_r(struct _reent *ptr, double d, int mode, int ndigits, int *decpt, int *sign,
/// char **rve)` (0x422780, newlib): converts `d` to a string of decimal digits in the reent's
/// `_result` Bigint (freeing the previous one) and returns it, `*decpt` the decimal point
/// position (9999 for Infinity/NaN), `*sign` the sign and `*rve` (when not NULL) the end. Modes
/// 0/1 give the shortest digits that read back as `d`, 2/4 `ndigits` significant digits and 3/5
/// `ndigits` after the point (6..9 as 2..5 without the floating-point shortcut). Floating-point
/// arithmetic first (the "quick" path), then small integers, then exact Bigint arithmetic.
#[allow(clippy::too_many_arguments)]
pub fn dtoa_r(
    c: &mut Cpu,
    reent: u32,
    d: u64,
    mode: i32,
    ndigits: i32,
    decpt: u32,
    sign: u32,
    rve: u32,
) -> R<u32> {
    // `be` and `bbits`, the cells `__d2b` writes.
    lend(c, 16, |c, cell| {
        dtoa_r_body(c, cell, reent, d, mode, ndigits, decpt, sign, rve)
    })
}

#[allow(clippy::too_many_arguments)]
fn dtoa_r_body(
    c: &mut Cpu,
    cell: u32,
    reent: u32,
    mut d: u64,
    mode: i32,
    ndigits_in: i32,
    decpt: u32,
    sign: u32,
    rve: u32,
) -> R<u32> {
    // The previous result goes back to its bucket.
    let old = rd(c, reent.wrapping_add(DTR_REENT_RESULT));
    if old != 0 {
        let k = rd(c, reent.wrapping_add(DTR_REENT_RESULT_K));
        wr(c, old.wrapping_add(BIGINT_K), k);
        wr(c, old.wrapping_add(BIGINT_MAXWDS), 1u32 << (k & 31));
        big_free(c, reent, old)?;
        wr(c, reent.wrapping_add(DTR_REENT_RESULT), 0);
    }

    // The sign, for everything including zeros and NaNs; then `d` is its magnitude.
    let word0 = (d >> 32) as u32;
    if word0 & 0x8000_0000 != 0 {
        wr(c, sign, 1);
        d = d & 0xffff_ffff | u64::from(word0 & 0x7fff_ffff) << 32;
    } else {
        wr(c, sign, 0);
    }
    let word0 = (d >> 32) as u32;

    // Infinity or NaN.
    if word0 & 0x7ff0_0000 == 0x7ff0_0000 {
        wr(c, decpt, DTR_DECPT_SPECIAL);
        let text = if d & 0x000f_ffff_ffff_ffff != 0 {
            DTR_STR_NAN
        } else {
            DTR_STR_INFINITY
        };
        if rve != 0 {
            // `"Infinity"[3]` is nonzero, `"NaN"[3]` is the terminator.
            let end = if rb(c, text.wrapping_add(3)) != 0 {
                text.wrapping_add(8)
            } else {
                text.wrapping_add(3)
            };
            wr(c, rve, end);
        }
        return Ok(text);
    }
    // Zero.
    if callx(c, CMPDF2, &[d, 0])? == 0 {
        wr(c, decpt, 1);
        if rve != 0 {
            wr(c, rve, DTR_STR_ZERO.wrapping_add(1));
        }
        return Ok(DTR_STR_ZERO);
    }

    // `b` = the mantissa as a Bigint, `be` its exponent, `bbits` its width.
    let b = callx(c, DTR_D2B, &[w(reent), d, w(cell), w(cell.wrapping_add(4))])? as u32;
    let be = rd(c, cell) as i32;
    let bbits = rd(c, cell.wrapping_add(4)) as i32;

    // `d2` = `d` scaled to [1, 2) and `i` its binary exponent.
    let exp = ((word0 >> 20) & 0x7ff) as i32;
    let (d2, mut i, denorm) = if exp != 0 {
        let hi = word0 & 0x000f_ffff | 0x3ff0_0000;
        (d & 0xffff_ffff | u64::from(hi) << 32, exp - 0x3ff, false)
    } else {
        // A denormal: `x` = its top 32 significant bits.
        let i = bbits.wrapping_add(be).wrapping_add(0x432);
        let lo = d as u32;
        let x: u32 = if i < 33 {
            lo << ((i.wrapping_neg() as u32) & 31)
        } else {
            word0 << ((i.wrapping_neg() as u32) & 31) | lo >> ((i.wrapping_sub(32) as u32) & 31)
        };
        let f = callx(c, DTR_FLOATDIDF, &[u64::from(x)])?;
        let hi = ((f >> 32) as u32).wrapping_add(0xfe10_0000);
        (f & 0xffff_ffff | u64::from(hi) << 32, i - 0x433, true)
    };

    // `ds = (d2 - 1.5) * 0.289529654602168 + 0.1760912590558 + i * 0.301029995663981`, and
    // `k = floor(ds)`.
    let t = d_sub(c, d2, DTR_ONE_AND_HALF)?;
    let t = d_mul(c, t, DTR_LOG10_SLOPE)?;
    let near = d_add(c, t, DTR_LOG10_AT_1_5)?;
    let fi = d_float(c, i)?;
    let t = d_mul(c, fi, DTR_LOG10_OF_2)?;
    let ds = d_add(c, near, t)?;
    let mut k = d_fix(c, ds)?;
    if d_cmp(c, ds, 0)? < 0 {
        let fk = d_float(c, k)?;
        if callx(c, CMPDF2, &[ds, fk])? != 0 {
            k = k.wrapping_sub(1);
        }
    }
    let mut k_check = true;
    if (k as u32) < 23 {
        let tk = Dtoa::tens(c, k);
        if d_cmp(c, d, tk)? < 0 {
            k = k.wrapping_sub(1);
        }
        k_check = false;
    }

    // The powers of 2 and 5 in `b` and `S`.
    i = bbits.wrapping_sub(i).wrapping_sub(1);
    let (mut b2, mut s2) = if i >= 0 {
        (0, i)
    } else {
        (i.wrapping_neg(), 0)
    };
    let (b5, s5);
    if k >= 0 {
        b5 = 0;
        s5 = k;
        s2 = s2.wrapping_add(k);
    } else {
        b2 = b2.wrapping_sub(k);
        b5 = k.wrapping_neg();
        s5 = 0;
    }

    // The mode: out of 0..=9 is 0; above 5 loses 4 and the quick path.
    let mut mode = if (mode as u32) < 10 { mode } else { 0 };
    let mut try_quick = true;
    if mode > 5 {
        mode -= 4;
        try_quick = false;
    }
    let mut leftright = true;
    let (ilim, ilim1, ndigits, mut digits_needed);
    // (`ndigits` below is the value the phases use; `ndigits_in` the argument.)
    match mode {
        0 | 1 => {
            ilim = -1;
            ilim1 = -1;
            digits_needed = 18;
            ndigits = 0;
        }
        2 | 4 => {
            if mode == 2 {
                leftright = false;
            }
            let n = if ndigits_in > 0 { ndigits_in } else { 1 };
            ilim = n;
            ilim1 = n;
            digits_needed = n;
            ndigits = n;
        }
        _ => {
            if mode == 3 {
                leftright = false;
            }
            let last = ndigits_in.wrapping_add(k);
            digits_needed = last.wrapping_add(1);
            ilim = digits_needed;
            ilim1 = last;
            if digits_needed <= 0 {
                digits_needed = 1;
            }
            ndigits = ndigits_in;
        }
    }
    // The result's size class: `for (result_k = 0; 20 + j <= i; j <<= 1) result_k++` (j = 4).
    let mut result_k = 0u32;
    let mut j = 4i64;
    while 20 + j <= i64::from(digits_needed) {
        result_k += 1;
        j <<= 1;
    }
    wr(c, reent.wrapping_add(DTR_REENT_RESULT_K), result_k);
    let s0 = callx(c, BALLOC, &[w(reent), w(result_k)])? as u32;
    wr(c, reent.wrapping_add(DTR_REENT_RESULT), s0);

    let mut st = Dtoa {
        reent,
        decpt,
        rve,
        d,
        k,
        s0,
        s: s0,
        ilim,
        ilim1,
        ndigits,
        b,
        big_s: 0,
        mhi: 0,
        mlo: 0,
    };
    let fin = 'run: {
        // Floating-point arithmetic first, for up to `Quick_max` digits.
        if (ilim as u32) < 15
            && try_quick
            && let Some(f) = dtoa_quick(c, &mut st, k_check, leftright)?
        {
            break 'run f;
        }
        // A small integer.
        if be >= 0 && st.k < 15 {
            break 'run dtoa_small_int(c, &mut st)?;
        }
        let bigs = Bigs {
            b2,
            b5,
            s2,
            s5,
            be,
            bbits,
            denorm,
            mode,
            leftright,
            k_check,
        };
        dtoa_bignum(c, &mut st, &bigs)?
    };
    if fin == Fin::Ret {
        st.ret(c)?;
    }
    st.ret1(c)
}

/// "Try to get by with floating-point arithmetic": `d` scaled by `10^-k`, the error bound `eps`,
/// then the digits by Steele and White (`leftright`) or `ilim` digits fixed up. `None`: it did
/// not decide (`fast_failed`: `s`, `d`, `k` and `ilim` are back as they were).
fn dtoa_quick(c: &mut Cpu, st: &mut Dtoa, k_check: bool, leftright: bool) -> R<Option<Fin>> {
    let d2 = st.d;
    let k0 = st.k;
    let ilim0 = st.ilim;
    let mut ieps = 2i32;
    if st.k > 0 {
        let mut ds = Dtoa::tens(c, st.k & 0xf);
        let mut j = st.k >> 4;
        if j & 0x10 != 0 {
            // Prevent overflows.
            j &= 0xf;
            let last = c.ld(DTR_BIGTEN_LAST);
            st.d = d_div(c, st.d, last)?;
            ieps += 1;
        }
        let mut i = 0;
        while j != 0 {
            if j & 1 != 0 {
                ieps += 1;
                let bt = Dtoa::bigtens(c, i);
                ds = d_mul(c, ds, bt)?;
            }
            j >>= 1;
            i += 1;
        }
        st.d = d_div(c, st.d, ds)?;
    } else if st.k != 0 {
        let j1 = st.k.wrapping_neg();
        let t = Dtoa::tens(c, j1 & 0xf);
        st.d = d_mul(c, t, st.d)?;
        let mut j = j1 >> 4;
        let mut i = 0;
        while j != 0 {
            if j & 1 != 0 {
                ieps += 1;
                let bt = Dtoa::bigtens(c, i);
                st.d = d_mul(c, bt, st.d)?;
            }
            j >>= 1;
            i += 1;
        }
    }
    let failed = |st: &mut Dtoa| {
        st.s = st.s0;
        st.d = d2;
        st.k = k0;
        st.ilim = ilim0;
    };
    if k_check && d_cmp(c, st.d, DTR_ONE)? < 0 && st.ilim > 0 {
        if st.ilim1 <= 0 {
            failed(&mut *st);
            return Ok(None);
        }
        st.ilim = st.ilim1;
        st.k = st.k.wrapping_sub(1);
        st.d = d_mul(c, DTR_TEN, st.d)?;
        ieps += 1;
    }
    // `eps = ieps * d + 7`, less `P - 1` in the exponent.
    let fe = d_float(c, ieps)?;
    let t = d_mul(c, fe, st.d)?;
    let eps = d_add(c, t, DTR_SEVEN)?;
    let hi = ((eps >> 32) as u32).wrapping_sub(0x0340_0000);
    let mut eps = eps & 0xffff_ffff | u64::from(hi) << 32;
    if st.ilim == 0 {
        st.big_s = 0;
        st.mhi = 0;
        let rest = d_sub(c, st.d, DTR_FIVE)?;
        if d_cmp(c, rest, eps)? > 0 {
            return Ok(Some(st.one_digit(c)));
        }
        let minus_eps = d_sub(c, 0, eps)?;
        if d_cmp(c, rest, minus_eps)? < 0 {
            return Ok(Some(st.no_digits()));
        }
        failed(&mut *st);
        return Ok(None);
    }
    if leftright {
        // Steele and White: only the digits needed.
        let tn = Dtoa::tens(c, st.ilim - 1);
        let half = d_div(c, DTR_HALF, tn)?;
        eps = d_sub(c, half, eps)?;
        let mut i = 0;
        let mut rest;
        loop {
            let l = d_fix(c, st.d)?;
            let fl = d_float(c, l)?;
            rest = d_sub(c, st.d, fl)?;
            st.put_digit(c, l);
            if d_cmp(c, rest, eps)? < 0 {
                return Ok(Some(Fin::Ret1));
            }
            let gap = d_sub(c, DTR_ONE, rest)?;
            if d_cmp(c, gap, eps)? < 0 {
                return Ok(Some(st.bump_up(c)));
            }
            i += 1;
            if i >= st.ilim {
                break;
            }
            eps = d_mul(c, DTR_TEN, eps)?;
            st.d = d_mul(c, DTR_TEN, rest)?;
        }
    } else {
        // `ilim` digits, then fix them up.
        let tn = Dtoa::tens(c, st.ilim - 1);
        eps = d_mul(c, tn, eps)?;
        let mut i = 1;
        loop {
            let l = d_fix(c, st.d)?;
            let fl = d_float(c, l)?;
            let rest = d_sub(c, st.d, fl)?;
            st.put_digit(c, l);
            if i == st.ilim {
                let high = d_add(c, DTR_HALF, eps)?;
                if d_cmp(c, rest, high)? > 0 {
                    return Ok(Some(st.bump_up(c)));
                }
                let low = d_sub(c, DTR_HALF, eps)?;
                if d_cmp(c, rest, low)? < 0 {
                    // Trailing zeros go.
                    st.trim(c);
                    return Ok(Some(Fin::Ret1));
                }
                break;
            }
            i += 1;
            st.d = d_mul(c, DTR_TEN, rest)?;
        }
    }
    failed(&mut *st);
    Ok(None)
}

/// "Do we have a small integer?" (`be >= 0 && k <= Int_max`): the digits by `d / tens[k]`.
fn dtoa_small_int(c: &mut Cpu, st: &mut Dtoa) -> R<Fin> {
    let ds = Dtoa::tens(c, st.k);
    if st.ndigits < 0 && st.ilim <= 0 {
        st.big_s = 0;
        st.mhi = 0;
        if st.ilim < 0 {
            return Ok(st.no_digits());
        }
        let five_ds = d_mul(c, ds, DTR_FIVE)?;
        if d_cmp(c, st.d, five_ds)? <= 0 {
            return Ok(st.no_digits());
        }
        return Ok(st.one_digit(c));
    }
    let mut i = 1;
    loop {
        let q = d_div(c, st.d, ds)?;
        let l = d_fix(c, q)?;
        let fl = d_float(c, l)?;
        let l_ds = d_mul(c, fl, ds)?;
        let rest = d_sub(c, st.d, l_ds)?;
        st.put_digit(c, l);
        if i == st.ilim {
            // Round: `d + d` against `ds`, ties to even.
            let twice = d_add(c, rest, rest)?;
            if d_cmp(c, twice, ds)? > 0 {
                return Ok(st.bump_up(c));
            }
            if callx(c, CMPDF2, &[twice, ds])? != 0 || l & 1 == 0 {
                return Ok(Fin::Ret1);
            }
            return Ok(st.bump_up(c));
        }
        st.d = d_mul(c, DTR_TEN, rest)?;
        i += 1;
        if callx(c, CMPDF2, &[st.d, 0])? == 0 {
            return Ok(Fin::Ret1);
        }
    }
}

/// The exact arithmetic: `b / S` with `mhi`/`mlo` the half-ulp margins (`leftright`), digit by
/// digit through `quorem`.
fn dtoa_bignum(c: &mut Cpu, st: &mut Dtoa, g: &Bigs) -> R<Fin> {
    let reent = st.reent;
    let Bigs {
        mut b2,
        mut b5,
        mut s2,
        mut s5,
        ..
    } = *g;
    let mut m2 = b2;
    let mut m5 = b5;
    st.mhi = 0;
    st.mlo = 0;
    let shortest = g.mode < 2;
    if g.leftright {
        let i = if shortest {
            if g.denorm {
                g.be.wrapping_add(0x433)
            } else {
                54 - g.bbits
            }
        } else {
            let j = st.ilim.wrapping_sub(1);
            if m5 >= j {
                m5 -= j;
            } else {
                let more = j - m5;
                s5 += more;
                b5 += more;
                m5 = 0;
            }
            let mut i0 = st.ilim;
            if i0 < 0 {
                m2 = m2.wrapping_sub(i0);
                i0 = 0;
            }
            i0
        };
        b2 = b2.wrapping_add(i);
        s2 = s2.wrapping_add(i);
        st.mhi = callx(c, I2B, &[w(reent), 1])? as u32;
    }
    if m2 > 0 && s2 > 0 {
        let i = m2.min(s2);
        b2 -= i;
        m2 -= i;
        s2 -= i;
    }
    if b5 > 0 {
        if g.leftright {
            if m5 > 0 {
                st.mhi = big3(c, DTR_POW5MULT, reent, st.mhi, m5 as u32)?;
                let product = big3(c, MULTIPLY, reent, st.mhi, st.b)?;
                big_free(c, reent, st.b)?;
                st.b = product;
            }
            let rest = b5 - m5;
            if rest != 0 {
                st.b = big3(c, DTR_POW5MULT, reent, st.b, rest as u32)?;
            }
        } else {
            st.b = big3(c, DTR_POW5MULT, reent, st.b, b5 as u32)?;
        }
    }
    st.big_s = callx(c, I2B, &[w(reent), 1])? as u32;
    if s5 > 0 {
        st.big_s = big3(c, DTR_POW5MULT, reent, st.big_s, s5 as u32)?;
    }
    // Check for the special case that `d` is a normalised power of 2.
    let mut spec_case = false;
    if shortest && st.d & 0x000f_ffff_ffff_ffff == 0 && (st.d >> 32) as u32 & 0x7ff0_0000 != 0 {
        b2 = b2.wrapping_add(1);
        s2 = s2.wrapping_add(1);
        spec_case = true;
    }
    // Arrange for convenient computation of quotients: shift left if necessary so the divisor
    // has 4 leading 0 bits.
    let bits = if s5 != 0 {
        let wds = rd(c, st.big_s.wrapping_add(BIGINT_WDS));
        let at = st
            .big_s
            .wrapping_add(BIGINT_X)
            .wrapping_add(wds.wrapping_sub(1) << 2);
        let top = rd(c, at);
        let hi = callx(c, HI0BITS, &[w(top)])? as i32;
        s2.wrapping_sub(hi)
    } else {
        s2.wrapping_add(1)
    };
    let mut i = bits & 0x1f;
    if i != 0 {
        i = 32 - i;
    }
    if i > 4 {
        i -= 4;
        b2 = b2.wrapping_add(i);
        m2 = m2.wrapping_add(i);
        s2 = s2.wrapping_add(i);
    } else if i < 4 {
        i += 28;
        b2 = b2.wrapping_add(i);
        m2 = m2.wrapping_add(i);
        s2 = s2.wrapping_add(i);
    }
    if b2 > 0 {
        st.b = big3(c, DTR_LSHIFT, reent, st.b, b2 as u32)?;
    }
    if s2 > 0 {
        st.big_s = big3(c, DTR_LSHIFT, reent, st.big_s, s2 as u32)?;
    }
    if g.k_check && big_cmp(c, st.b, st.big_s)? < 0 {
        // We botched the `k` estimate.
        st.k = st.k.wrapping_sub(1);
        st.b = multadd0(c, reent, st.b, 10)?;
        if g.leftright {
            st.mhi = multadd0(c, reent, st.mhi, 10)?;
        }
        st.ilim = st.ilim1;
    }
    if st.ilim <= 0 && g.mode > 2 {
        // No digits, fcvt style, unless `b` is above `5 * S` (one digit).
        if st.ilim < 0 {
            return Ok(st.no_digits());
        }
        st.big_s = multadd0(c, reent, st.big_s, 5)?;
        if big_cmp(c, st.b, st.big_s)? <= 0 {
            return Ok(st.no_digits());
        }
        return Ok(st.one_digit(c));
    }
    let mut dig;
    let mut i = 1;
    if g.leftright {
        if m2 > 0 {
            st.mhi = big3(c, DTR_LSHIFT, reent, st.mhi, m2 as u32)?;
        }
        // `mlo` is `mhi` (a copy shifted once more for a power of 2).
        st.mlo = st.mhi;
        if spec_case {
            let k = rd(c, st.mlo.wrapping_add(BIGINT_K));
            st.mhi = callx(c, BALLOC, &[w(reent), w(k)])? as u32;
            let wds = rd(c, st.mlo.wrapping_add(BIGINT_WDS));
            callx(
                c,
                MEMCPY,
                &[
                    w(st.mhi.wrapping_add(BIGINT_SIGN)),
                    w(st.mlo.wrapping_add(BIGINT_SIGN)),
                    w((wds << 2).wrapping_add(BIGINT_COPY_HEADER)),
                ],
            )?;
            st.mhi = big3(c, DTR_LSHIFT, reent, st.mhi, 1)?;
        }
        let odd = (st.d as u32) & 1 != 0;
        loop {
            dig = big_quorem(c, st.b, st.big_s)?.wrapping_add(b'0' as u32);
            // Do we yet have the shortest decimal string that will round to `d`?
            let j = big_cmp(c, st.b, st.mlo)?;
            let delta = big3(c, DTR_MDIFF, reent, st.big_s, st.mhi)?;
            let j1 = if rd(c, delta.wrapping_add(BIGINT_SIGN)) != 0 {
                1
            } else {
                big_cmp(c, st.b, delta)?
            };
            big_free(c, reent, delta)?;
            let tie_to_even = g.mode == 0 && !odd;
            if j1 == 0 && tie_to_even {
                if dig == b'9' as u32 {
                    return Ok(round_nine(c, st));
                }
                if j > 0 {
                    dig += 1;
                }
                return Ok(store_last(c, st, dig));
            }
            if j < 0 || (j == 0 && tie_to_even) {
                if j1 > 0 {
                    st.b = big3(c, DTR_LSHIFT, reent, st.b, 1)?;
                    let j1 = big_cmp(c, st.b, st.big_s)?;
                    if j1 > 0 || (j1 == 0 && dig & 1 != 0) {
                        dig += 1;
                        if dig == b'9' as u32 + 1 {
                            return Ok(round_nine(c, st));
                        }
                    }
                }
                return Ok(store_last(c, st, dig));
            }
            if j1 > 0 {
                if dig == b'9' as u32 {
                    // Possible if `i == 1`.
                    return Ok(round_nine(c, st));
                }
                return Ok(store_last(c, st, dig + 1));
            }
            wb(c, st.s, dig as u8);
            st.s = st.s.wrapping_add(1);
            if i == st.ilim {
                break;
            }
            st.b = multadd0(c, reent, st.b, 10)?;
            if st.mlo == st.mhi {
                let m = multadd0(c, reent, st.mhi, 10)?;
                st.mlo = m;
                st.mhi = m;
            } else {
                st.mlo = multadd0(c, reent, st.mlo, 10)?;
                st.mhi = multadd0(c, reent, st.mhi, 10)?;
            }
            i += 1;
        }
    } else {
        loop {
            dig = big_quorem(c, st.b, st.big_s)?.wrapping_add(b'0' as u32);
            wb(c, st.s, dig as u8);
            st.s = st.s.wrapping_add(1);
            if i >= st.ilim {
                break;
            }
            st.b = multadd0(c, reent, st.b, 10)?;
            i += 1;
        }
    }
    // Round off the last digit.
    st.b = big3(c, DTR_LSHIFT, reent, st.b, 1)?;
    let j = big_cmp(c, st.b, st.big_s)?;
    if j > 0 || (j == 0 && dig & 1 != 0) {
        Ok(st.roundoff(c))
    } else {
        Ok(st.trim(c))
    }
}

/// `round_9_up: *s++ = '9'; goto roundoff`.
fn round_nine(c: &mut Cpu, st: &mut Dtoa) -> Fin {
    wb(c, st.s, b'9');
    st.s = st.s.wrapping_add(1);
    st.roundoff(c)
}

/// Store the final digit and step past it, then `ret`.
fn store_last(c: &mut Cpu, st: &mut Dtoa, dig: u32) -> Fin {
    wb(c, st.s, dig as u8);
    st.s = st.s.wrapping_add(1);
    Fin::Ret
}

fn a_dtoa_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dtoa_r(
        c,
        arg(c, 0),
        c.g[A1][0],
        arg(c, 2) as i32,
        arg(c, 3) as i32,
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
    );
    done(c, ra, r);
}

/// `char *_gcvt(struct _reent *r, double value, int ndigit, char *buf, char type, int dot)`
/// (0x421b98, newlib): the magnitude of `value` `%g`-style into `buf` (the sign is the caller's):
/// `"0"` for zero; exponent form through `print_e` (`ndigit - 1` fraction digits) for values up
/// to 0.0001 or at least `10^ndigit`; otherwise the digits of `_dtoa_r` (mode 3 below one, else
/// mode 2): the integer digits, zeros up to the point, then (with `dot`, or when digits remain)
/// the point, the zeros after it, the other digits and, with `dot`, zeros up to `ndigit`.
/// Infinity and NaN are `strcpy`'d. Returns `buf`.
pub fn gcvt_r(
    c: &mut Cpu,
    reent: u32,
    value: u64,
    ndigit: i32,
    buf: u32,
    kind: u8,
    dot: bool,
) -> R<u32> {
    let mut v = value;
    if d_cmp(c, v, 0)? < 0 {
        v = callx(c, SUBDF3, &[0, v])?;
    }
    if callx(c, CMPDF2, &[v, 0])? == 0 {
        wb(c, buf.wrapping_add(1), 0);
        wb(c, buf, b'0');
        return Ok(buf);
    }
    // Anything with more than four zeros after the point, or more than `ndigit` digits before
    // it, is printed in exponent form.
    let mut exponent_form = d_cmp(c, v, DTR_1E_MINUS_4)? <= 0;
    if !exponent_form {
        let limit = callx(c, DTR_MPREC_LOG10, &[w(ndigit as u32)])?;
        exponent_form = d_cmp(c, v, limit)? >= 0;
    }
    if exponent_form {
        callx(
            c,
            DTR_PRINT_E,
            &[
                w(reent),
                w(buf),
                v,
                w((ndigit as u32).wrapping_sub(1)),
                w(kind as i8 as i32 as u32),
                dot as u64,
            ],
        )?;
        return Ok(buf);
    }
    let mode = if d_cmp(c, v, DTR_ONE)? >= 0 { 2 } else { 3 };
    // `decpt`, `sign` and `end` of `_dtoa_r`.
    lend(c, 16, |c, cell| {
        let mut digits = callx(
            c,
            DTOA_R,
            &[
                w(reent),
                v,
                mode,
                w(ndigit as u32),
                w(cell),
                w(cell.wrapping_add(4)),
                w(cell.wrapping_add(8)),
            ],
        )? as u32;
        let mut decpt = rd(c, cell) as i32;
        if decpt == DTR_DECPT_SPECIAL as i32 {
            callx(c, STRCPY, &[w(buf), w(digits)])?;
            return Ok(buf);
        }
        let mut out = buf;
        let mut nd = ndigit;
        while rb(c, digits) != 0 && decpt > 0 {
            let ch = rb(c, digits);
            wb(c, out, ch);
            out = out.wrapping_add(1);
            digits = digits.wrapping_add(1);
            decpt -= 1;
            nd = nd.wrapping_sub(1);
        }
        // Even if not in the digits.
        while decpt > 0 && nd > 0 {
            wb(c, out, b'0');
            out = out.wrapping_add(1);
            decpt -= 1;
            nd = nd.wrapping_sub(1);
        }
        if dot || rb(c, digits) != 0 {
            if out == buf {
                wb(c, out, b'0');
                out = out.wrapping_add(1);
            }
            wb(c, out, b'.');
            out = out.wrapping_add(1);
            while decpt < 0 && nd > 0 {
                wb(c, out, b'0');
                out = out.wrapping_add(1);
                decpt += 1;
                nd = nd.wrapping_sub(1);
            }
            // The rest of the digits.
            while rb(c, digits) != 0 && nd > 0 {
                let ch = rb(c, digits);
                wb(c, out, ch);
                out = out.wrapping_add(1);
                digits = digits.wrapping_add(1);
                nd = nd.wrapping_sub(1);
            }
            // And trailing zeros.
            if dot {
                while nd > 0 {
                    wb(c, out, b'0');
                    out = out.wrapping_add(1);
                    nd = nd.wrapping_sub(1);
                }
            }
        }
        wb(c, out, 0);
        Ok(buf)
    })
}

fn a_gcvt_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gcvt_r(
        c,
        arg(c, 0),
        c.g[A1][0],
        arg(c, 2) as i32,
        arg(c, 3),
        arg(c, 4) as u8,
        arg(c, 5) != 0,
    );
    done(c, ra, r);
}

/// 0x421eb0 is not a function: it is the `'f'` case of `_dcvt` (0x421e60), a block that sets up
/// `print_f`'s last arguments from `_dcvt`'s registers (`s0`, `t2`, `t3`) and jumps to `_dcvt`'s
/// epilogue. Nothing calls `_dcvt`, so nothing can reach the block: entering it alone halts.
fn a_print_then_tail_421eb0(c: &mut Cpu) {
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "0x421eb0 entered alone: it is the 'f' case inside _dcvt (0x421e60), which nothing calls",
    );
}

/// The replacements of this unit: (address, register adapter, name).
/// _Balloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_balloc(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420510;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_balloc)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = balloc(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __multadd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_multadd(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004205f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_multadd)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = multadd(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __i2b called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_i2b(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420978;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_i2b)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = i2b(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __multiply called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_multiply(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004209b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_multiply)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = multiply(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __mcmp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mcmp(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420e28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mcmp)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = mcmp(c, x0, x1);
        done(c, ra, Ok(r as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (MCMP, a_mcmp, "__mcmp"),
    (0x0042_1020, a_ulp, "__ulp"),
    (BALLOC, a_balloc, "_Balloc"),
    (MULTADD, a_multadd, "__multadd"),
    (0x0042_06f8, a_s2b, "__s2b"),
    (MULTIPLY, a_multiply, "__multiply"),
    (0x0042_0bc8, a_pow5mult, "__pow5mult"),
    (0x0042_0cc8, a_lshift, "__lshift"),
    (0x0042_0e90, a_mdiff, "__mdiff"),
    (B2D, a_b2d, "__b2d"),
    (0x0042_1280, a_d2b, "__d2b"),
    (0x0042_1400, a_ratio, "__ratio"),
    (0x0042_14c0, a_mprec_log10, "_mprec_log10"),
    (0x0041_ae00, a_round_digits, "vfprintf_RoundDigits"),
    (0x0041_87a0, a_atof, "atof"),
    (FCVT, a_fcvt, "fcvt"),
    (0x0041_8d68, a_fcvtf, "fcvtf"),
    (0x0041_8db8, a_gcvtf, "gcvtf"),
    (ECVT, a_ecvt, "ecvt"),
    (0x0041_8e18, a_ecvtf, "ecvtf"),
    (GCVT_DISPATCH, a_gcvt, "gcvt"),
    (STRTOD, a_strtod, "strtod"),
    (0x0041_a818, a_strtof, "strtof"),
    (I2B, a_i2b, "__i2b"),
    (0x0042_1530, a_print_f, "print_f"),
    (0x0042_16e8, a_print_e, "print_e"),
    (FCVTBUF, a_fcvtbuf, "fcvtbuf"),
    (ECVTBUF, a_ecvtbuf, "ecvtbuf"),
    (0x0042_2560, a_quorem, "quorem"),
    (0x0041_af88, a_float_to_str, "vfprintf_FloatToStr"),
    (DTOA_R, a_dtoa_r, "_dtoa_r"),
    (GCVT_R, a_gcvt_r, "_gcvt"),
    (
        0x0042_1eb0,
        a_print_then_tail_421eb0,
        "print_then_tail_421eb0",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};

    const SEEDS: u32 = 200;

    /// The reent the Bignum tests pass, its bucket heads, the pool of free Bigints (items at
    /// addresses 8 mod 16, so a `memcpy` from `sign` on is aligned), the operands, a cached
    /// `_p5s` chain, the `int` outputs, the digit text and the cell the wrappers store `v0` in.
    const REENT: u32 = DATA + 0x400;
    const HEADS: u32 = DATA + 0x508;
    const POOL: u32 = DATA + 0x1008;
    const POOL_KS: u32 = 8;
    const POOL_PER_K: u32 = 4;
    const OPA: u32 = DATA + 0x8008;
    const OPB: u32 = DATA + 0x8408;
    const P5S: u32 = DATA + 0x8808;
    const P5S_STRIDE: u32 = 0x40;
    const OUT: u32 = DATA + 0x9008;
    const TEXT: u32 = DATA + 0x9108;
    const RES: u32 = DATA + 0xa008;
    /// The fake `_calloc_r`'s arena and its control words: the gate, the next block, the
    /// allocations left before it returns NULL.
    const ARENA: u32 = DATA + 0x2_0008;
    const CALLOC: u32 = DATA + 0xf_f000;
    const CALLOC_MAGIC: u32 = 0x6d70_7263;
    /// Gate and answer of the wrapper tests' fake callees.
    const GATE: u32 = DATA + 0xb000;
    const ANSWER: u32 = DATA + 0xb008;
    const GATE_MAGIC: u32 = 0xd70a_0001;

    fn fake_calloc_r(c: &mut Cpu) {
        if c.bus.read32(CALLOC) != CALLOC_MAGIC {
            return fall_back(c);
        }
        let size = (c.g[A1][0] as u32).wrapping_mul(c.g[A2][0] as u32);
        let left = c.bus.read32(CALLOC + 8);
        let block = if left == 0 {
            0
        } else {
            c.bus.write32(CALLOC + 8, left - 1);
            let block = c.bus.read32(CALLOC + 4);
            for i in 0..size {
                c.bus.write8(block + i, 0);
            }
            c.bus
                .write32(CALLOC + 4, ((block + size + 0x1f) & !0xf) | 8);
            block
        };
        c.g[V0][0] = block as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// Arms the fake `_calloc_r` on this machine for `successes` blocks.
    fn arm_calloc(c: &mut Cpu, successes: u32) {
        hook(0x0042_24a0, fake_calloc_r);
        c.bus.write32(CALLOC, CALLOC_MAGIC);
        c.bus.write32(CALLOC + 4, ARENA);
        c.bus.write32(CALLOC + 8, successes);
    }

    macro_rules! fake_callee {
        ($name:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != GATE_MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = c.bus.read64(ANSWER);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee!(fake_strtod, f_0041a7e8__generated);
    fake_callee!(fake_fcvtbuf, f_004218d8__generated);
    fake_callee!(fake_fcvt, f_00418d48__generated);
    fake_callee!(fake_extendsfdf2, f_00413af8__generated);

    /// Gates the fakes of the wrapper tests' callees on, answering `answer`.
    fn arm_fakes(c: &mut Cpu, answer: u64) {
        let slots: [(u32, fn(&mut Cpu)); 4] = [
            (0x0041_a7e8, fake_strtod),
            (0x0042_18d8, fake_fcvtbuf),
            (0x0041_8d48, fake_fcvt),
            (0x0041_3af8, fake_extendsfdf2),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, GATE_MAGIC);
        c.bus.write64(ANSWER, answer);
    }

    /// The wrappers store the low word of `v0` (a 32-bit result) or all of it (a double).
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! store_v0_64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// The bucket heads, each filled from the pool unless its bit is set in `empty`. Pool
    /// Bigints carry junk in `sign`, `wds` and `x[]`.
    fn pool(c: &mut Cpu, r: &mut Rng, empty: u32) {
        for k in 0..FREELIST_HEADS {
            c.bus.write32(HEADS + 4 * k, 0);
        }
        let mut at = POOL;
        for k in 0..POOL_KS {
            let maxwds = 1u32 << k;
            let stride = (BIGINT_X + 4 * maxwds + 0xf) & !0xf;
            let mut head = 0;
            for _ in 0..POOL_PER_K {
                c.bus.write32(at + BIGINT_NEXT, head);
                c.bus.write32(at + BIGINT_K, k);
                c.bus.write32(at + BIGINT_MAXWDS, maxwds);
                c.bus.write32(at + BIGINT_SIGN, r.next_u32() | 1);
                c.bus.write32(at + BIGINT_WDS, r.next_u32() | 1);
                for i in 0..maxwds {
                    c.bus
                        .write32(at + BIGINT_X + 4 * i, r.next_u32() | 0x0101_0101);
                }
                head = at;
                at += stride;
            }
            if empty & (1 << k) == 0 {
                c.bus.write32(HEADS + 4 * k, head);
            }
        }
    }

    /// The Bignum test machine: scrambled registers, the fake `_calloc_r` with endless blocks,
    /// `r->_p5s = 0`, every bucket filled; `a0 = r`, `pc = entry` (the generated twin needs it).
    fn machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0xd70a_0000 ^ entry as u64, 0);
        arm_calloc(c, u32::MAX);
        c.bus.write32(REENT + REENT_P5S, 0);
        c.bus.write32(REENT + REENT_FREELIST, HEADS);
        pool(c, &mut r, 0);
        c.g[A0][0] = REENT as u64;
        c.pc = entry;
        r
    }

    /// A Bigint of size class `k` holding `x`, with junk behind the words.
    fn bigint(c: &mut Cpu, r: &mut Rng, at: u32, k: u32, sign: u32, x: &[u32]) {
        c.bus.write32(at + BIGINT_NEXT, r.next_u32());
        c.bus.write32(at + BIGINT_K, k);
        c.bus.write32(at + BIGINT_MAXWDS, 1 << k);
        c.bus.write32(at + BIGINT_SIGN, sign);
        c.bus.write32(at + BIGINT_WDS, x.len() as u32);
        for (i, v) in x.iter().enumerate() {
            c.bus.write32(at + BIGINT_X + 4 * i as u32, *v);
        }
        for i in x.len()..x.len() + 2 {
            c.bus
                .write32(at + BIGINT_X + 4 * i as u32, r.next_u32() | 1);
        }
    }

    /// Edge-heavy words: zeros, half-word borders, all ones.
    fn word(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => 0xffff,
            3 => 0x1_0000,
            4 => u32::MAX,
            5 => 0x8000_0000,
            6 => 0x7fff_ffff,
            _ => r.next_u32(),
        }
    }

    /// `n` words with a nonzero top word.
    fn words(r: &mut Rng, n: usize) -> Vec<u32> {
        let mut x: Vec<u32> = (0..n).map(|_| word(r)).collect();
        if x[n - 1] == 0 {
            x[n - 1] = r.next_u32() | 1;
        }
        x
    }

    /// The smallest size class that holds `n` words.
    fn class(n: usize) -> u32 {
        (n.max(1) as u32).next_power_of_two().trailing_zeros()
    }

    /// Boundary run of `old` (a generated twin) and `typed` (an adapter) from the Bignum machine
    /// at `entry`, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = machine(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// As [`run`] for the functions that call nothing (no reent, no pool needed).
    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xd70a_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- __mcmp ---

    store_v0!(t_mcmp, a_mcmp);

    /// Branches: lengths differ (both directions), equal values, differ at the top word,
    /// differ only at the lowest word, each direction.
    #[test]
    fn mcmp_matches() {
        run_leaf(t_mcmp, 0x0042_0e28, SEEDS, &|c, r, seed| {
            let n = 1 + (r.next_u32() % 4) as usize;
            let a = words(r, n);
            let mut b = a.clone();
            match seed % 5 {
                0 => {
                    let n = 1 + (r.next_u32() % 4) as usize;
                    b = words(r, n)
                }
                1 => {}
                2 => b[n - 1] = a[n - 1].wrapping_add(1 + r.next_u32() % 3) | 1,
                3 => b[0] = a[0] ^ (1 << (r.next_u32() % 32)),
                _ => b[0] = a[0].wrapping_add(1),
            }
            bigint(c, r, OPA, 2, 0, &a);
            bigint(c, r, OPB, 2, 0, &b);
            c.g[A0][0] = OPA as u64;
            c.g[A1][0] = OPB as u64;
        });
    }

    // --- __ulp ---

    store_v0_64!(t_ulp, a_ulp);

    /// Branches: `L > 0` (exponent above 0x34), the shifted `0x80000` (0x20 < exp <= 0x34), the
    /// `1 << (31 - l)` low word (exp <= 0x20), and the clamp to 1 (exp <= 1).
    #[test]
    fn ulp_matches() {
        const EXPS: [u64; 14] = [
            0, 1, 2, 0x10, 0x1f, 0x20, 0x21, 0x30, 0x34, 0x35, 0x400, 0x7fe, 0x7ff, 0x433,
        ];
        run_leaf(t_ulp, 0x0042_1020, SEEDS, &|c, r, seed| {
            let exp = EXPS[seed as usize % EXPS.len()];
            let frac = ((r.next_u32() as u64) << 32 | r.next_u32() as u64) & 0xf_ffff_ffff_ffff;
            let sign = (r.next_u32() as u64 & 1) << 63;
            c.g[A0][0] = sign | exp << 52 | frac;
        });
    }

    // --- _Balloc ---

    store_v0!(t_balloc, a_balloc);

    /// Branches: bucket hit; bucket empty (new Bigint); bucket empty and its `calloc` fails; no
    /// bucket heads (their `calloc` fails; they are made and a Bigint follows; they are made and
    /// the Bigint's `calloc` fails).
    #[test]
    fn balloc_matches() {
        run(t_balloc, 0x0042_0510, 288, &|c, r, seed| {
            let list = seed % 3;
            let k = seed / 12 % POOL_KS;
            let successes = [u32::MAX, 0, 1, u32::MAX][(seed / 3 % 4) as usize];
            arm_calloc(c, successes);
            if list == 1 {
                pool(c, r, 1 << k);
            }
            if list == 2 {
                c.bus.write32(REENT + REENT_FREELIST, 0);
            }
            c.g[A1][0] = k as u64;
        });
    }

    // --- __multadd ---

    store_v0!(t_multadd, a_multadd);

    /// Branches: no carry out; a carry into a new word with room; a carry with `wds == maxwds`
    /// (the move to the next size class, through `Balloc`, `memcpy`, `Bfree`).
    #[test]
    fn multadd_matches() {
        run(t_multadd, 0x0042_05f0, 256, &|c, r, seed| {
            let case = seed % 4;
            let w = (seed / 4 % 4) as usize;
            let (k, wds) = match case {
                0 | 1 => (3, 1 + w),
                2 => ([0, 1, 2, 2][w], [1, 2, 4, 4][w]),
                _ => (w as u32 % 2, (1usize << (w % 2)) + 1),
            };
            let mut x: Vec<u32> = (0..wds).map(|_| word(r)).collect();
            x[wds - 1] = if case == 0 {
                r.next_u32() % 0x100
            } else {
                u32::MAX
            };
            let (m, a) = if case == 0 {
                (
                    [10, 5, 125, 1][(seed / 16 % 4) as usize],
                    [0, 9, 0xff][(seed / 64 % 3) as usize],
                )
            } else {
                (
                    [10, 0xffff, 2, 25][(seed / 16 % 4) as usize],
                    [0, 9, 0x7fff_ffff][(seed / 64 % 3) as usize],
                )
            };
            let sign = r.next_u32() & 1;
            bigint(c, r, OPA, k, sign, &x);
            c.g[A1][0] = OPA as u64;
            c.g[A2][0] = sx(m);
            c.g[A3][0] = sx(a);
        });
    }

    // --- __s2b ---

    store_v0!(t_s2b, a_s2b);

    /// Branches: one word and several (the size loop), `nd0` below 10 (no digits before the
    /// point beyond the first nine) and above, `nd` equal to `nd0 + 1` and beyond (the fraction
    /// loop), `nd <= 9` (no loop at all).
    #[test]
    fn s2b_matches() {
        run(t_s2b, 0x0042_06f8, 240, &|c, r, seed| {
            let nd0 = [1, 5, 9, 10, 12, 20][seed as usize % 6];
            let nd = [
                nd0 + (nd0 < 9) as i32 * (9 - nd0),
                nd0 + 1,
                nd0 + 9,
                nd0 + 20,
                30,
            ][(seed / 6 % 5) as usize]
                .max(nd0);
            let mut text = Vec::new();
            for i in 0..nd {
                if i == nd0 {
                    text.push(b'.');
                }
                text.push(b'0' + (r.next_u32() % 10) as u8);
            }
            if nd0 == nd {
                text.push(b'.');
            }
            text.push(0);
            for (i, ch) in text.iter().enumerate() {
                c.bus.write8(TEXT + i as u32, *ch);
            }
            c.g[A1][0] = TEXT as u64;
            c.g[A2][0] = nd0 as u64;
            c.g[A3][0] = nd as u64;
            c.g[T0][0] = (100_000_000 + r.next_u32() % 900_000_000) as u64;
        });
    }

    // --- __multiply ---

    store_v0!(t_multiply, a_multiply);

    /// Branches: both operand orders, the product one class up (`wc > maxwds`) and not, zero and
    /// nonzero low and high half-word digits (the edge-heavy words), zero top words trimmed.
    #[test]
    fn multiply_matches() {
        run(t_multiply, 0x0042_09b0, 300, &|c, r, seed| {
            let na = 1 + (seed % 4) as usize;
            let nb = 1 + (seed / 4 % 4) as usize;
            let a = words(r, na);
            let b = words(r, nb);
            let (ka, kb) = if seed / 16 % 2 == 0 {
                (class(na), class(nb))
            } else {
                (class(na + nb), class(na + nb))
            };
            bigint(c, r, OPA, ka, 0, &a);
            bigint(c, r, OPB, kb, 0, &b);
            c.g[A1][0] = OPA as u64;
            c.g[A2][0] = OPB as u64;
        });
    }

    // --- __pow5mult ---

    store_v0!(t_pow5mult, a_pow5mult);

    /// Branches: `k & 3` zero and not; `k >> 2` zero; the power chain not cached (built with
    /// `i2b` and squaring) and cached to one, two and three links; bits set and clear.
    #[test]
    fn pow5mult_matches() {
        run(t_pow5mult, 0x0042_0bc8, 300, &|c, r, seed| {
            let k = [0, 1, 2, 3, 4, 7, 8, 12, 17, 31, 40, 63, 64, 100][seed as usize % 14];
            let cached = seed / 14 % 4;
            if cached > 0 {
                let chain: [&[u32]; 3] = [&[625], &[390_625], &[0x86f2_6fc1, 0x23]];
                for i in 0..cached as usize {
                    let at = P5S + P5S_STRIDE * i as u32;
                    bigint(c, r, at, 2, 0, chain[i]);
                    let next = if i + 1 < cached as usize {
                        at + P5S_STRIDE
                    } else {
                        0
                    };
                    c.bus.write32(at + BIGINT_NEXT, next);
                }
                c.bus.write32(REENT + REENT_P5S, P5S);
            }
            let n = 1 + (r.next_u32() % 3) as usize;
            let b = words(r, n);
            bigint(c, r, OPA, class(n), 0, &b);
            c.g[A1][0] = OPA as u64;
            c.g[A2][0] = k as u64;
        });
    }

    // --- __lshift ---

    store_v0!(t_lshift, a_lshift);

    /// Branches: whole words only (`k & 31 == 0`), a shift with and without a carry word, no
    /// zero words (`k < 32`) and some, the size class growing and not.
    #[test]
    fn lshift_matches() {
        run(t_lshift, 0x0042_0cc8, 300, &|c, r, seed| {
            let n = 1 + (seed % 4) as usize;
            let k = [0, 1, 5, 31, 32, 33, 64, 70, 96, 127, 130][(seed / 4 % 11) as usize];
            let mut b = words(r, n);
            if seed / 44 % 2 == 1 {
                b[n - 1] = 1; // no carry out of the top word
            }
            bigint(c, r, OPA, class(n), 0, &b);
            c.g[A1][0] = OPA as u64;
            c.g[A2][0] = k as u64;
        });
    }

    // --- __mdiff ---

    store_v0!(t_mdiff, a_mdiff);

    /// Branches: equal values (the one-word zero), `a > b` and `a < b` (the sign), different
    /// lengths (the borrow through the rest of `a`), zero top words trimmed.
    #[test]
    fn mdiff_matches() {
        run(t_mdiff, 0x0042_0e90, 300, &|c, r, seed| {
            let na = 1 + (seed % 4) as usize;
            let a = words(r, na);
            let b = match seed / 4 % 5 {
                0 => a.clone(),
                1 => {
                    let n = 1 + (r.next_u32() % 4) as usize;
                    words(r, n)
                }
                2 => {
                    // Same length, differs only below the top word: top words cancel.
                    let mut b = a.clone();
                    b[0] = word(r);
                    b
                }
                3 => {
                    let mut b = a.clone();
                    b[na - 1] = b[na - 1].wrapping_add(1) | 1;
                    b
                }
                _ => {
                    // Borrow through every word: a = b + 1 at the bottom.
                    let mut b = a.clone();
                    for v in b.iter_mut() {
                        *v = 0xffff_ffff;
                    }
                    b[na - 1] = a[na - 1].wrapping_sub(1) | 1;
                    b
                }
            };
            let (a, b) = if seed / 20 % 2 == 1 { (b, a) } else { (a, b) };
            bigint(c, r, OPA, class(a.len()), 0, &a);
            bigint(c, r, OPB, class(b.len()), 0, &b);
            c.g[A1][0] = OPA as u64;
            c.g[A2][0] = OPB as u64;
        });
    }

    // --- __b2d ---

    store_v0_64!(t_b2d, a_b2d);

    /// Branches: the top word with fewer than 11 leading zeros (`k < 11`), exactly 11 (aligned),
    /// and more; one word (nothing below the top) and several (one or two words below).
    #[test]
    fn b2d_matches() {
        run_leaf(t_b2d, 0x0042_10e8, 330, &|c, r, seed| {
            let n = 1 + (seed % 3) as usize;
            let shift = [0, 5, 10, 11, 12, 20, 31][(seed / 3 % 7) as usize];
            let mut x: Vec<u32> = (0..n).map(|_| word(r)).collect();
            x[n - 1] = ((r.next_u32() | 0x8000_0000) >> shift).max(1);
            bigint(c, r, OPA, 2, 0, &x);
            c.g[A0][0] = OPA as u64;
            c.g[A1][0] = OUT as u64;
        });
    }

    // --- __d2b ---

    store_v0!(t_d2b, a_d2b);

    /// Branches: a normal number with a nonzero low word (shifted and not), with a zero low word,
    /// a denormal with each, zero; the two-word and one-word result.
    #[test]
    fn d2b_matches() {
        run(t_d2b, 0x0042_1280, 300, &|c, r, seed| {
            let frac_hi = (r.next_u32() & 0xf_ffff) as u64;
            let lo = match seed / 6 % 4 {
                0 => 0u64,
                1 => (r.next_u32() | 1) as u64,
                2 => (r.next_u32() | 0x100) as u64 & !0xff,
                _ => 0x8000_0000,
            };
            let exp = match seed % 6 {
                0 | 1 => 0u64,
                2 => 0x3ff,
                3 => 1,
                4 => 0x7fe,
                _ => (r.next_u32() % 0x7ff) as u64,
            };
            let sign = (r.next_u32() as u64 & 1) << 63;
            c.g[A1][0] = sign | exp << 52 | frac_hi << 32 | lo;
            c.g[A2][0] = OUT as u64;
            c.g[A3][0] = (OUT + 4) as u64;
        });
    }

    // --- __ratio ---

    store_v0_64!(t_ratio, a_ratio);

    /// Branches: the exponent difference positive (scales `da`) and not (scales `db`), equal and
    /// different lengths.
    #[test]
    fn ratio_matches() {
        run_leaf(t_ratio, 0x0042_1400, 300, &|c, r, seed| {
            let na = 1 + (seed % 4) as usize;
            let nb = 1 + (seed / 4 % 4) as usize;
            let mut a = words(r, na);
            let mut b = words(r, nb);
            let sa = [0, 3, 12, 20][(seed / 16 % 4) as usize];
            let sb = [0, 7, 15, 25][(seed / 64 % 4) as usize];
            a[na - 1] = (a[na - 1] | 0x8000_0000) >> sa;
            b[nb - 1] = (b[nb - 1] | 0x8000_0000) >> sb;
            bigint(c, r, OPA, 2, 0, &a);
            bigint(c, r, OPB, 2, 0, &b);
            c.g[A0][0] = OPA as u64;
            c.g[A1][0] = OPB as u64;
        });
    }

    // --- _mprec_log10 ---

    store_v0_64!(t_log10, a_mprec_log10);

    /// Branches: the table (including a negative index, which newlib reads unbounded) and the
    /// multiplication loop.
    #[test]
    fn mprec_log10_matches() {
        run_leaf(t_log10, 0x0042_14c0, 40, &|c, _r, seed| {
            c.g[A0][0] = sx(seed.wrapping_sub(3));
        });
    }

    // --- vfprintf_RoundDigits ---

    store_v0!(t_round, a_round_digits);

    /// Branches: `n <= 0`; the kept digit below '5'; carries over a run of nines that stops at a
    /// digit and that ripples past the leading digit; a negative byte.
    #[test]
    fn round_digits_matches() {
        run_leaf(t_round, 0x0041_ae00, SEEDS, &|c, r, seed| {
            let n = [0, -1, 1, 2, 3, 5, 8][seed as usize % 7];
            let mut text = [0u8; 12];
            for t in text.iter_mut() {
                *t = b'0' + (r.next_u32() % 10) as u8;
            }
            match seed / 7 % 6 {
                0 => text[(n.max(1) - 1) as usize] = b'4',
                1 => text[(n.max(1) - 1) as usize] = b'5',
                2 => {
                    for t in text.iter_mut() {
                        *t = b'9';
                    }
                }
                3 => {
                    for t in text.iter_mut().skip(1) {
                        *t = b'9';
                    }
                    text[0] = b'1' + (r.next_u32() % 8) as u8;
                }
                4 => text[(n.max(1) - 1) as usize] = 0x80 | (r.next_u32() as u8),
                _ => {}
            }
            for (i, t) in text.iter().enumerate() {
                c.bus.write8(TEXT + i as u32, *t);
            }
            c.g[A0][0] = TEXT as u64;
            c.g[A1][0] = sx(n as u32);
        });
    }

    // --- atof, fcvt, fcvtf (the callees answer from RAM) ---

    store_v0_64!(t_atof, a_atof);
    store_v0!(t_fcvt, a_fcvt);
    store_v0!(t_fcvtf, a_fcvtf);

    #[test]
    fn atof_matches() {
        run_leaf(t_atof, 0x0041_87a0, 40, &|c, r, _seed| {
            arm_fakes(c, (r.next_u32() as u64) << 32 | r.next_u32() as u64);
            c.g[A0][0] = TEXT as u64;
        });
    }

    #[test]
    fn fcvt_matches() {
        run_leaf(t_fcvt, 0x0041_8d48, 40, &|c, r, _seed| {
            arm_fakes(c, sx(r.next_u32() | 0x1000_0000));
            c.g[A0][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            c.g[A1][0] = (r.next_u32() % 20) as u64;
            c.g[A2][0] = (OUT) as u64;
            c.g[A3][0] = (OUT + 4) as u64;
        });
    }

    #[test]
    fn fcvtf_matches() {
        run_leaf(t_fcvtf, 0x0041_8d68, 40, &|c, r, _seed| {
            arm_fakes(c, r.next_u32() as u64 | 0x1000_0000);
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = (r.next_u32() % 20) as u64;
            c.g[A2][0] = (OUT) as u64;
            c.g[A3][0] = (OUT + 4) as u64;
        });
    }

    // =====================================================================================
    // List n4-dtoa-2: wrappers, quorem, fcvtbuf/ecvtbuf, print_f/print_e, FloatToStr.
    // =====================================================================================

    /// The second gate of the wrapper tests' fake callees, their answer (`v0`, 64 bits) and the
    /// `__cmpdf2` answer.
    const GATE2: u32 = DATA + 0xb100;
    const GATE2_MAGIC: u32 = 0xd70a_0003;
    const ANSWER2: u32 = DATA + 0xb108;
    const ANS_CMP: u32 = DATA + 0xb110;

    macro_rules! fake_callee2 {
        ($name:ident, $gen:ident, $cell:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE2) != GATE2_MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = c.bus.read64($cell);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee2!(fake_gcvt_dispatch, f_00418e68__generated, ANSWER2);
    fake_callee2!(fake_ecvtbuf, f_00421a50__generated, ANSWER2);
    fake_callee2!(fake_ecvt, f_00418df8__generated, ANSWER2);
    fake_callee2!(fake_gcvt_r, f_00421b98__generated, ANSWER2);
    fake_callee2!(fake_cmpdf2, f_00412500__generated, ANS_CMP);
    fake_callee2!(fake_truncdfsf2, f_004127a8__generated, ANSWER2);
    fake_callee2!(fake_strtod_r, f_004198d8__generated, ANSWER2);

    /// Gates the second set of fakes on: the callees answer `answer`, `__cmpdf2` answers `cmp`.
    fn arm_fakes2(c: &mut Cpu, answer: u64, cmp: u64) {
        let slots: [(u32, fn(&mut Cpu)); 7] = [
            (0x0041_8e68, fake_gcvt_dispatch),
            (0x0042_1a50, fake_ecvtbuf),
            (0x0041_8df8, fake_ecvt),
            (0x0042_1b98, fake_gcvt_r),
            (0x0041_2500, fake_cmpdf2),
            (0x0041_27a8, fake_truncdfsf2),
            (0x0041_98d8, fake_strtod_r),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE2, GATE2_MAGIC);
        c.bus.write64(ANSWER2, answer);
        c.bus.write64(ANS_CMP, cmp);
    }

    fn rand64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    // --- gcvtf, ecvt, ecvtf, gcvt, strtod, strtof, __i2b ---

    store_v0!(t_gcvtf, a_gcvtf);
    store_v0!(t_ecvt, a_ecvt);
    store_v0!(t_ecvtf, a_ecvtf);
    store_v0!(t_gcvt, a_gcvt);
    store_v0_64!(t_strtod, a_strtod);
    store_v0!(t_strtof, a_strtof);
    store_v0!(t_i2b, a_i2b);

    /// Branches: none (a call of `extendsfdf2` and one of `gcvt`; the arguments the old body
    /// passes on are checked through the call log).
    #[test]
    fn gcvtf_matches() {
        run_leaf(t_gcvtf, 0x0041_8db8, 40, &|c, r, _seed| {
            arm_fakes(c, rand64(r));
            arm_fakes2(c, r.next_u32() as u64 | 0x1000_0000, 0);
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = (r.next_u32() % 20) as u64;
            c.g[A2][0] = TEXT as u64;
        });
    }

    /// Branches: none (one call of `ecvtbuf` with a NULL buffer).
    #[test]
    fn ecvt_matches() {
        run_leaf(t_ecvt, 0x0041_8df8, 40, &|c, r, _seed| {
            arm_fakes2(c, r.next_u32() as u64 | 0x1000_0000, 0);
            c.g[A0][0] = rand64(r);
            c.g[A1][0] = (r.next_u32() % 20) as u64;
            c.g[A2][0] = OUT as u64;
            c.g[A3][0] = (OUT + 4) as u64;
        });
    }

    /// Branches: none (`extendsfdf2`, then `ecvt` with the first three arguments passed on).
    #[test]
    fn ecvtf_matches() {
        run_leaf(t_ecvtf, 0x0041_8e18, 40, &|c, r, _seed| {
            arm_fakes(c, rand64(r));
            arm_fakes2(c, r.next_u32() as u64 | 0x1000_0000, 0);
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = (r.next_u32() % 20) as u64;
            c.g[A2][0] = OUT as u64;
            c.g[A3][0] = (OUT + 4) as u64;
        });
    }

    /// Branches: `__cmpdf2` negative (the `'-'`, the buffer and precision shifted) and not; `_gcvt`
    /// returning NULL and not.
    #[test]
    fn gcvt_matches() {
        run_leaf(t_gcvt, 0x0041_8e68, 80, &|c, r, seed| {
            let cmp = [0u64, sx(0xffff_fff0), 5][seed as usize % 3];
            let ans = if seed / 3 % 2 == 0 { 0 } else { rand64(r) | 1 };
            arm_fakes2(c, ans, cmp);
            for i in 0..8 {
                c.bus.write8(DEST + i, 0x5a);
            }
            c.g[A0][0] = rand64(r);
            c.g[A1][0] = 1 + (r.next_u32() % 20) as u64;
            c.g[A2][0] = DEST as u64;
        });
    }

    /// Branches: none (`_strtod_r(_impure_ptr, s, end)`).
    #[test]
    fn strtod_matches() {
        run_leaf(t_strtod, 0x0041_a7e8, 40, &|c, r, _seed| {
            arm_fakes2(c, rand64(r), 0);
            c.g[A0][0] = TEXT as u64;
            c.g[A1][0] = OUT as u64;
        });
    }

    /// Branches: none (`strtod`, then `__truncdfsf2` of its result).
    #[test]
    fn strtof_matches() {
        run_leaf(t_strtof, 0x0041_a818, 40, &|c, r, _seed| {
            arm_fakes(c, rand64(r));
            arm_fakes2(c, r.next_u32() as u64 | 0x1000_0000, 0);
            c.g[A0][0] = TEXT as u64;
            c.g[A1][0] = OUT as u64;
        });
    }

    /// Branches: the `_Balloc` bucket 1 hit and empty (a new Bigint from `_calloc_r`).
    #[test]
    fn i2b_matches() {
        run(t_i2b, 0x0042_0978, 60, &|c, r, seed| {
            if seed % 2 == 1 {
                pool(c, r, 1 << 1);
            }
            c.g[A1][0] = word(r) as u64;
        });
    }

    // --- quorem ---

    store_v0!(t_quorem, a_quorem);

    /// `x * q` as words.
    fn mul_small(x: &[u32], q: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut carry = 0u64;
        for &w in x {
            let p = w as u64 * q as u64 + carry;
            out.push(p as u32);
            carry = p >> 32;
        }
        if carry != 0 {
            out.push(carry as u32);
        }
        out
    }

    /// `a += b` (`b` no longer than `a`, or `a` grows).
    fn add_words(a: &mut Vec<u32>, b: &[u32]) {
        let mut carry = 0u64;
        let n = a.len().max(b.len());
        a.resize(n, 0);
        for i in 0..n {
            let s = a[i] as u64 + b.get(i).copied().unwrap_or(0) as u64 + carry;
            a[i] = s as u32;
            carry = s >> 32;
        }
        if carry != 0 {
            a.push(carry as u32);
        }
    }

    /// Branches: `b` narrower than `S`; the estimate 0 and not; the estimate exact (the top words
    /// of `b` become zero and are trimmed, one and several words, nothing to trim); the estimate
    /// one low (`b >= S` after the subtraction: the add-back, its trims) and `b < S` (return the
    /// estimate); `S`'s top word all ones (division by zero) and small, `S` with zero low words.
    #[test]
    fn quorem_matches() {
        run_leaf(t_quorem, 0x0042_2560, 720, &|c, r, seed| {
            let n = 1 + (seed % 4) as usize;
            let mut s = words(r, n);
            match seed / 4 % 6 {
                1 => s.iter_mut().take(n - 1).for_each(|x| *x = 0),
                2 => s[n - 1] = u32::MAX,
                3 => s[n - 1] = 1 + r.next_u32() % 3,
                4 => s[n - 1] = 0x8000_0000,
                5 => s[n - 1] = 0xffff,
                _ => {}
            }
            let q = seed / 24 % 10;
            let mut b = mul_small(&s, q);
            match seed / 240 % 3 {
                1 => add_words(&mut b, &[r.next_u32() % 1000]),
                2 => {
                    let mut rem = words(r, n);
                    rem[n - 1] = s[n - 1].wrapping_sub(1);
                    add_words(&mut b, &rem);
                }
                _ => {}
            }
            if b.len() < n {
                b.resize(n, 0);
            }
            if seed % 13 == 0 && n >= 2 {
                b = words(r, n - 1);
            }
            bigint(c, r, OPA, class(b.len()), 0, &b);
            bigint(c, r, OPB, class(n), 0, &s);
            c.g[A0][0] = OPA as u64;
            c.g[A1][0] = OPB as u64;
        });
    }

    // --- fcvtbuf, ecvtbuf, print_f, print_e (the fake `_dtoa_r` and `_realloc_r`) ---

    /// The fake `_dtoa_r`'s control words (gate, point position, sign, the digit text) and the
    /// fake `_realloc_r`'s (gate, answer); the fixtures' reent, conversion buffers, output.
    const DT_GATE: u32 = DATA + 0xc000;
    const DT_MAGIC: u32 = 0xd70a_0004;
    const DT_DECPT: u32 = DATA + 0xc008;
    const DT_SIGN: u32 = DATA + 0xc00c;
    const DT_TEXT: u32 = DATA + 0xc100;
    const RE_GATE: u32 = DATA + 0xc040;
    const RE_MAGIC: u32 = 0xd70a_0005;
    const RE_ANS: u32 = DATA + 0xc048;
    const REENT2: u32 = DATA + 0xc800;
    const CVT_BUF: u32 = DATA + 0xd800;
    const CVT_BUF2: u32 = DATA + 0xdc00;
    const DEST: u32 = DATA + 0xd000;
    const PTRS: u32 = DATA + 0xe40;

    fn fake_dtoa_r(c: &mut Cpu) {
        if c.bus.read32(DT_GATE) != DT_MAGIC {
            return fall_back(c);
        }
        let text = DT_TEXT;
        let mut end = text;
        while c.bus.read8(end) != 0 {
            end += 1;
        }
        let (t0, t1, t2) = (c.g[T0][0] as u32, c.g[T1][0] as u32, c.g[T2][0] as u32);
        let (decpt, sign) = (c.bus.read32(DT_DECPT), c.bus.read32(DT_SIGN));
        c.bus.write32(t0, decpt);
        c.bus.write32(t1, sign);
        c.bus.write32(t2, end);
        c.g[V0][0] = text as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_realloc_r(c: &mut Cpu) {
        if c.bus.read32(RE_GATE) != RE_MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read32(RE_ANS) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// Arms the fake `_dtoa_r` (point position `decpt`, sign word, the digits `text` and a NUL)
    /// and `_realloc_r` (answering `realloc`), junk in the output buffer and the pointer cells.
    fn dtoa_world(c: &mut Cpu, decpt: i32, text: &[u8], realloc: u32) {
        let slots: [(u32, fn(&mut Cpu)); 2] =
            [(0x0042_2780, fake_dtoa_r), (0x0042_1f20, fake_realloc_r)];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(DT_GATE, DT_MAGIC);
        c.bus.write32(DT_DECPT, decpt as u32);
        c.bus.write32(DT_SIGN, 1);
        for i in 0..0x40 {
            c.bus.write8(DT_TEXT + i, 0);
        }
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(DT_TEXT + i as u32, *b);
        }
        c.bus.write32(RE_GATE, RE_MAGIC);
        c.bus.write32(RE_ANS, realloc);
        for i in 0..0x80 {
            c.bus.write8(DEST + i, 0xaa);
            c.bus.write8(CVT_BUF + i, 0xbb);
            c.bus.write8(CVT_BUF2 + i, 0xcc);
        }
        for i in 0..4 {
            c.bus.write32(PTRS + 4 * i, 0xdead_0000 + i);
        }
    }

    /// Digit text of `len` digits.
    fn digits(r: &mut Rng, len: usize) -> Vec<u8> {
        (0..len).map(|_| b'0' + (r.next_u32() % 10) as u8).collect()
    }

    /// Values of every sign and magnitude around one.
    fn some_double(seed: u32, r: &mut Rng) -> u64 {
        let v: [f64; 9] = [1.5, 123.456, -2.5, 0.25, -0.75, 0.0, 1e10, -1e-3, 1.0];
        v[seed as usize % 9].to_bits() ^ ((r.next_u32() as u64 & 1) << 63)
    }

    store_v0!(t_fcvtbuf, a_fcvtbuf);
    store_v0!(t_ecvtbuf, a_ecvtbuf);

    /// The reent's conversion buffer for the cases of `fcvtbuf`/`ecvtbuf`: the caller's buffer;
    /// the reent's (fits); grown by `_realloc_r`; the growth failing.
    fn cvt_world(c: &mut Cpu, r: &mut Rng, seed: u32, nd: u32) {
        let case = seed / 9 % 4;
        let text_len = (r.next_u32() % 12) as usize;
        let text = digits(r, text_len);
        let realloc = if case == 3 { 0 } else { CVT_BUF2 };
        dtoa_world(
            c,
            [0, 1, 3, -2, 9][(r.next_u32() % 5) as usize],
            &text,
            realloc,
        );
        c.bus.write32(IMPURE_PTR, REENT2);
        let cap = if case == 1 {
            nd + 1 + r.next_u32() % 3
        } else {
            0
        };
        c.bus.write32(REENT2 + REENT_CVTLEN, cap);
        c.bus.write32(REENT2 + REENT_CVTBUF, CVT_BUF);
        c.g[A1][0] = nd as u64;
        c.g[A2][0] = PTRS as u64;
        c.g[A3][0] = (PTRS + 4) as u64;
        c.g[T0][0] = if case == 0 { DEST as u64 } else { 0 };
    }

    /// Branches: the caller's buffer; the reent buffer that fits, grown (the new block and the
    /// failure); mode 3 (`v >= 1`, `v <= -1`) and 2 (`|v| < 1`); fewer digits than `ndigits`
    /// (zero padding) and more or as many (none); no digits.
    #[test]
    fn fcvtbuf_matches() {
        run_leaf(t_fcvtbuf, 0x0042_18d8, 360, &|c, r, seed| {
            let nd = [0, 1, 3, 8, 20][(seed / 36 % 5) as usize];
            cvt_world(c, r, seed, nd);
            c.g[A0][0] = some_double(seed, r);
        });
    }

    /// Branches: as `fcvtbuf`, less the mode choice (always 2).
    #[test]
    fn ecvtbuf_matches() {
        run_leaf(t_ecvtbuf, 0x0042_1a50, 360, &|c, r, seed| {
            let nd = [0, 1, 3, 8, 20][(seed / 36 % 5) as usize];
            cvt_world(c, r, seed, nd);
            c.g[A0][0] = some_double(seed, r);
        });
    }

    // print_f and print_e: the old `v0` is scratch, so only the calls and RAM are compared.

    /// The point positions of a `print_f`/`print_e` fixture (9999: an infinity).
    const DECPTS: [i32; 12] = [9999, 0, 1, 3, 7, -1, -3, -8, 12, 120, -120, 1];

    fn print_world(c: &mut Cpu, r: &mut Rng, seed: u32) -> (i32, usize) {
        let decpt = DECPTS[seed as usize % DECPTS.len()];
        let len = (r.next_u32() % 11) as usize;
        let text = if decpt == 9999 {
            b"Infinity".to_vec()
        } else {
            digits(r, len)
        };
        dtoa_world(c, decpt, &text, 0);
        c.g[A0][0] = REENT2 as u64;
        c.g[A1][0] = DEST as u64;
        c.g[A2][0] = rand64(r);
        c.g[A3][0] = sx([(-1i32) as u32, 0, 1, 2, 5, 10][(seed / 12 % 6) as usize]);
        (decpt, len)
    }

    /// Branches: infinity; digits before the point (fewer, as many, more than the point
    /// position; zero fill); no integer digits (the `'0'` before the point); a negative position
    /// (zeros after the point, cut by the precision); fraction digits cut by and short of the
    /// precision (zero fill); no fraction digits without `alt` (no point) and with it; no digits.
    #[test]
    fn print_f_matches() {
        run_leaf(a_print_f, 0x0042_1530, 576, &|c, r, seed| {
            print_world(c, r, seed);
            c.g[T1][0] = (seed / 72 % 2) as u64;
            c.g[T2][0] = 3;
        });
    }

    /// Branches: infinity; `alt` and a zero precision (point or not); digits cut by and short of
    /// the precision; `'e'`/`'E'` with zero fill; `'g'`/`'G'` turned into `'e'`/`'E'`; a
    /// positive and a negative exponent; one, two and three exponent digits.
    #[test]
    fn print_e_matches() {
        run_leaf(a_print_e, 0x0042_16e8, 864, &|c, r, seed| {
            print_world(c, r, seed);
            c.g[T0][0] = [b'e', b'E', b'g', b'G', b'x'][(seed / 72 % 5) as usize] as u64;
            c.g[T1][0] = (seed / 360 % 2) as u64;
        });
    }

    // --- vfprintf_FloatToStr (the callees run) ---

    store_v0!(t_float_to_str, a_float_to_str);

    /// Branches: an infinity of either sign, a NaN (high fraction bits or low word only); a
    /// negative value with and without `*sign`; zero, below one and at least one (up to the 163
    /// integer digit limit); `'f'` and other styles (`'e'`, `'E'`, a nonprinting byte), the
    /// scaling below one (also the denormal limit), a precision of 0 and larger than the digits
    /// available; the round carry out of the first digit (9.99..); `trim` with zeros and a bare
    /// point; exponents of one, two and three digits of either sign.
    #[test]
    fn float_to_str_matches() {
        let values: [f64; 33] = [
            0.0,
            1.0,
            0.5,
            0.1,
            9.5,
            99.99,
            123456.789,
            1e10,
            1e22,
            1e-5,
            0.000123456,
            0.9999999,
            1e300,
            5e-324,
            2.5e-310,
            f64::MAX,
            3.14159,
            1234567890123456789.0,
            0.3,
            7.0,
            10.0,
            100.0,
            0.999999999,
            1e15,
            4.5e-8,
            65535.99999,
            9.999999,
            99999.5,
            2.0,
            1e100,
            1e-100,
            f64::INFINITY,
            f64::NAN,
        ];
        run_leaf(t_float_to_str, 0x0041_af88, 528, &|c, r, seed| {
            let v = values[seed as usize % values.len()];
            let mut bits = v.to_bits();
            if seed / 33 % 3 == 1 {
                bits ^= 1 << 63;
            }
            if seed == 5 {
                // A NaN with only low fraction bits.
                bits = 0x7ff0_0000_0000_0001;
            }
            for i in 0..0x400 {
                c.bus.write8(0x0052_adf0 + i, 0x5a);
            }
            c.bus.write32(PTRS, 0xdead_beef);
            let precs = [0u32, 1, 2, 3, 6, 17, 40, u32::MAX];
            let styles = [0x66u32, 0x65, 0x45, 0x7a66, 0x12e5, 0x66];
            c.g[A0][0] = bits;
            c.g[A1][0] = precs[(r.next_u32() % 8) as usize] as u64;
            c.g[A2][0] = styles[(r.next_u32() % 6) as usize] as u64;
            c.g[A3][0] = [0u64, 1, 0x8000_0000][(r.next_u32() % 3) as usize];
            c.g[T0][0] = if seed / 11 % 2 == 0 { PTRS as u64 } else { 0 };
        });
    }

    // =====================================================================================
    // List n4-dtoa-3: _dtoa_r, _gcvt and the block at 0x421eb0.
    // =====================================================================================

    store_v0!(t_dtoa_r, a_dtoa_r);
    store_v0!(t_gcvt_r, a_gcvt_r);

    /// Gate of the `__cmpdf2` that orders denormals as IEEE doubles do. This build's soft-float
    /// reads a zero exponent field as zero, so `_dtoa_r` takes every denormal for `!d` and its
    /// denormal arm (`__floatdidf`, `denorm = 1`, `i = be + 1075`) never runs in the game; with
    /// the fake it runs on the real `__d2b` and Bignum helpers.
    const DEN_GATE: u32 = DATA + 0xb200;
    const DEN_MAGIC: u32 = 0xd70a_c3f2;

    fn fake_cmpdf2_denormal(c: &mut Cpu) {
        if c.bus.read32(DEN_GATE) != DEN_MAGIC {
            return fall_back(c);
        }
        let (a, b) = (f64::from_bits(c.g[A0][0]), f64::from_bits(c.g[A1][0]));
        let order: i32 = if a < b {
            -1
        } else if a == b {
            0
        } else {
            1
        };
        c.g[V0][0] = sx(order as u32);
        c.pc = c.g[RA][0] as u32;
    }

    /// A denormal double (zero exponent field, non-zero fraction).
    fn is_denormal(bits: u64) -> bool {
        bits & 0x7ff0_0000_0000_0000 == 0 && bits & 0x000f_ffff_ffff_ffff != 0
    }

    /// The game image (the `tens`/`bigtens` tables, the strings, the `__p05` table the real
    /// callees read) and, for denormal inputs, the denormal-aware `__cmpdf2`.
    fn real_dtoa_world(c: &mut Cpu, value: u64) {
        crate::difftest::elf_image(c);
        hook(0x0041_2500, fake_cmpdf2_denormal);
        if is_denormal(value) {
            c.bus.write32(DEN_GATE, DEN_MAGIC);
        }
    }

    /// Values (bit patterns, sign clear) that take every phase of `_dtoa_r`: zero, denormals,
    /// the extremes, infinities and NaNs, powers of ten and of two, half-way ties, small
    /// integers, and doubles whose shortest form is long.
    fn dtoa_values() -> Vec<u64> {
        let mut v: Vec<f64> = vec![
            0.0,
            1.0,
            10.0,
            100.0,
            1e5,
            1e10,
            1e15,
            1e16,
            1e22,
            1e23,
            1e35,
            1e53,
            1e100,
            1e300,
            1e-1,
            1e-5,
            1e-10,
            1e-35,
            1e-100,
            1e-300,
            0.5,
            0.25,
            0.125,
            2.0,
            4.0,
            1024.0,
            4503599627370496.0,
            9007199254740992.0,
            18014398509481984.0,
            1.152921504606847e18,
            2.2250738585072014e-308,
            2.2250738585072009e-308,
            4.35e-310,
            5e-324,
            1e-323,
            1.7976931348623157e308,
            0.1,
            0.3,
            0.6,
            0.4,
            0.001,
            0.007,
            0.0123,
            0.003,
            33.3,
            123.456,
            3.141592653589793,
            2.718281828459045,
            0.3333333333333333,
            0.6666666666666666,
            1.996,
            9.9996,
            9.9999996,
            1.9999999999999998,
            0.9999999999999999,
            0.999999,
            0.09999999999999999,
            0.1996,
            1.2345,
            1.234e-5,
            1.234e-10,
            98765.4321,
            7.0e-10,
            6.02214076e23,
            1.602176634e-19,
            1.5e300,
            1.2345678901234567e-300,
            123456789012345680.0,
            1.4999999999999978,
            1.5000000000000022,
            0.5000000000000001,
            // Ties and near ties: halves, quarters, even and odd last digits.
            1.5,
            2.5,
            3.5,
            9.5,
            125.0,
            135.0,
            123.0,
            623.0,
            999.0,
            18014398509481992.0,
            9007199254740994.0,
            1125899906842624.25,
            1125899906842624.75,
            16.000000059604645,
        ];
        v.dedup();
        let mut bits: Vec<u64> = v.iter().map(|x| x.to_bits()).collect();
        // Infinity, NaNs (quiet, low fraction bits only, high and low bits) and the denormal
        // extremes by bits.
        bits.extend([
            f64::INFINITY.to_bits(),
            f64::NAN.to_bits(),
            0x7ff0_0000_0000_0001,
            0x7ff8_0000_0000_0000 | 0x0004_0000_0000,
            0x000f_ffff_ffff_ffff,
            0x0000_0000_8000_0000,
            0x0010_0000_0000_0001,
        ]);
        bits
    }

    /// A random finite double of any exponent.
    fn random_double(r: &mut Rng) -> u64 {
        let exp = r.next_u32() as u64 % 2046 + 1;
        let frac = rand64(r) & 0x000f_ffff_ffff_ffff;
        exp << 52 | frac
    }

    /// Modes of every kind (in range, folded, out of range) and digit counts around the boundaries
    /// (the result_k loop at 24 and 20 + j, the quick path at 15).
    const DTOA_MODES: [i32; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, -1, 10, 0x7fff_ffff, 3];
    const DTOA_DIGITS: [i32; 16] = [0, 1, 2, 3, 5, 7, 10, 14, 15, 16, 17, 20, -1, -2, -3, 24];

    /// One `_dtoa_r(REENT, value, mode, ndigits, &decpt, &sign, rve)` call: an old result for the
    /// reent to free (`old`), the end pointer (`rve`), the junk outputs `_dtoa_r` must overwrite.
    #[allow(clippy::too_many_arguments)]
    fn dtoa_call(
        c: &mut Cpu,
        r: &mut Rng,
        value: u64,
        negative: bool,
        mode: i32,
        ndigits: i32,
        old: bool,
        rve: bool,
    ) {
        // Modes 5 and 9 below one with `ilim <= 0` make `bPow5 - mPow5` negative: `__pow5mult`
        // then shifts a negative count forever, in the old body and in dtoa.c alike (the real
        // callers never ask). Those fixtures take mode 4/8 (same `leftright`, `ilim >= 1`).
        let mode = if (mode == 5 || mode == 9) && f64::from_bits(value) < 1.0 {
            mode - 1
        } else {
            mode
        };
        real_dtoa_world(c, value);
        if old {
            bigint(c, r, OPA, 3, 0, &[0x1111]);
            c.bus.write32(REENT + 0x40, OPA);
        } else {
            c.bus.write32(REENT + 0x40, 0);
        }
        c.bus.write32(REENT + 0x44, 3);
        for cell in [OUT, OUT + 4, OUT + 8] {
            c.bus.write32(cell, 0x5a5a_5a5a);
        }
        // The old body's stale `spec_case` slot (frame `sp - 0x100`, offset 0x40: dtoa.c leaves
        // it unwritten for modes 2..5; the typed body takes it as false).
        let sp = c.g[SP][0] as u32;
        c.bus.write32(sp - 0x100 + 0x40, 0);
        c.g[A1][0] = value | (negative as u64) << 63;
        c.g[A2][0] = sx(mode as u32);
        c.g[A3][0] = sx(ndigits as u32);
        c.g[T0][0] = OUT as u64;
        c.g[T1][0] = (OUT + 4) as u64;
        c.g[T2][0] = if rve { (OUT + 8) as u64 } else { 0 };
    }

    /// `_dtoa_r` against its generated twin, the soft-double and Bignum callees real. Branches:
    /// the old result freed or none; the sign set (negative, -0, negative NaN) or clear;
    /// infinity and NaN (with and without `*rve`); zero; normal and denormal `d` (the `d2`
    /// scaling, `x` below and above one word, `d` as an unsigned over 2^31 never happens); the
    /// `k` estimate corrected down by `d < tens[k]` and by the floor; `k_check` set and clear;
    /// modes 0..9 and out-of-range ones; the result_k loop at its edges; the quick path
    /// (`k > 0` with the bigtens divisor and the `Bletch` division, `k < 0` and `k == 0`, `d < 1`
    /// with `ilim1 <= 0` (fast failure) and with `ilim` lowered, `ilim == 0` one digit / none /
    /// fast failure, Steele and White ending by `r < eps`, by `1 - r < eps` and by running out
    /// of digits, `ilim` digits ending in a round up, a trim and a failure); small integers
    /// (`ndigits < 0` with `ilim` below, at, above zero and the `5 * ds` test, the last digit
    /// round up, tie to even and down, a remainder of 0 ending early); Bignum digits (powers of
    /// two, `b5`/`s5` with and without `leftright`, `m5` below and above `ilim - 1`, `ilim < 0`,
    /// the normalising shift with `i` above, at and below 4, `k` botched, `ilim <= 0` with
    /// mode above 2: none / one digit; the shortest loop with `j1 == 0` ties, `j < 0`, `j1 > 0`
    /// and the 9 round ups; the plain loop; the last-digit round and trim; `roundoff` with a
    /// carry through all nines). The `__floatdidf` of the denormal arm is reached through the
    /// denormal-aware `__cmpdf2`.
    #[test]
    fn dtoa_r_matches() {
        let values = dtoa_values();
        let n = values.len() as u32;
        run(t_dtoa_r, 0x0042_2780, 6 * n, &|c, r, seed| {
            let value = if seed < 5 * n {
                values[(seed % n) as usize]
            } else {
                random_double(r)
            };
            let mode = DTOA_MODES[r.next_u32() as usize % DTOA_MODES.len()];
            let nd = DTOA_DIGITS[r.next_u32() as usize % DTOA_DIGITS.len()];
            dtoa_call(
                c,
                r,
                value,
                seed / 2 % 2 == 1,
                mode,
                nd,
                seed / 4 % 2 == 1,
                seed / 3 % 4 != 0,
            );
        });
    }

    /// Every mode with every digit count, for values that exercise the exact path hardest
    /// (shortest-digit ties, the powers of two, a long mantissa, a carry through nines).
    #[test]
    fn dtoa_r_modes_by_digits() {
        let values: [u64; 12] = [
            0.1f64.to_bits(),
            123.456f64.to_bits(),
            9.9996f64.to_bits(),
            0.999999f64.to_bits(),
            1e23f64.to_bits(),
            5e-5f64.to_bits(),
            0.5f64.to_bits(),
            125.0f64.to_bits(),
            18014398509481992.0f64.to_bits(),
            1125899906842624.25f64.to_bits(),
            2.2250738585072014e-308f64.to_bits(),
            1.7976931348623157e308f64.to_bits(),
        ];
        let modes = 10 * DTOA_DIGITS.len() as u32;
        run(
            t_dtoa_r,
            0x0042_2780,
            values.len() as u32 * modes,
            &|c, r, seed| {
                let value = values[(seed / modes) as usize];
                let m = seed % modes;
                let mode = (m / DTOA_DIGITS.len() as u32) as i32;
                let nd = DTOA_DIGITS[(m % DTOA_DIGITS.len() as u32) as usize];
                dtoa_call(c, r, value, false, mode, nd, false, true);
            },
        );
    }

    /// The denormal arm: denormals the denormal-aware `__cmpdf2` lets past the zero test (`x` in
    /// one word and over one word), in every mode.
    #[test]
    fn dtoa_r_denormals() {
        let values: [u64; 8] = [
            1,
            2,
            0x0000_0000_8000_0000,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0001,
            4.35e-310f64.to_bits(),
            0x000f_ffff_ffff_ffff,
            0x0008_0000_0000_0000,
        ];
        run(t_dtoa_r, 0x0042_2780, 8 * 10 * 3, &|c, r, seed| {
            let value = values[(seed % 8) as usize];
            let mode = (seed / 8 % 10) as i32;
            let nd = [0, 3, 17][(seed / 80 % 3) as usize];
            dtoa_call(c, r, value, seed % 2 == 1, mode, nd, false, true);
        });
    }

    /// Digit boundaries of the result size class and the quick path, pinned by value.
    #[test]
    fn dtoa_r_boundary_rows() {
        let rows: [(f64, i32, i32); 24] = [
            (0.1, 2, 24),
            (0.1, 2, 15),
            (0.1, 2, 28),
            (0.1, 2, 14),
            (0.09999999999999999, 3, 0),
            (1.4999999999999978, 4, 1),
            (1.5000000000000022, 4, 1),
            (1.5000000000000022, 2, 1),
            (125.0, 6, 2),
            (123.456, 9, -3),
            (123.0, 7, -3),
            (623.0, 7, -3),
            (123.0, 7, -4),
            (123.0, 7, -1),
            (0.0123, 8, 3),
            (0.003, 0, 0),
            (1e53, 6, 3),
            (16.000000059604645, 6, 3),
            (18014398509481992.0, 0, 0),
            (18014398509481992.0, 1, 0),
            (9007199254740994.0, 0, 0),
            (1125899906842624.25, 0, 0),
            (1125899906842624.75, 0, 0),
            (9.5, 0, 0),
        ];
        run(
            t_dtoa_r,
            0x0042_2780,
            4 * rows.len() as u32,
            &|c, r, seed| {
                let (value, mode, nd) = rows[(seed / 4) as usize];
                dtoa_call(
                    c,
                    r,
                    value.to_bits(),
                    seed % 2 == 1,
                    mode,
                    nd,
                    seed / 2 % 2 == 1,
                    true,
                );
            },
        );
    }

    /// (value, mode, ndigits) for `dtoa_r_cases`, by the arms they reach.
    const DTOA_CASES: [(f64, u64, u64); 93] = [
        // Infinity, NaN, zero.
        (f64::INFINITY, 0, 0),
        (f64::NAN, 3, 2),
        (0.0, 0, 0),
        (0.0, 3, 5),
        // Shortest digits (modes 0, 1): the Bignum loop with mlo/mhi.
        (0.1, 0, 0),
        (0.12, 0, 0),
        (123.456, 0, 0),
        (0.3333333333333333, 0, 0),
        (0.6666666666666666, 1, 0),
        (3.141592653589793, 0, 0),
        (2.718281828459045, 1, 0),
        (1e22, 0, 0),
        (1e23, 0, 0),
        (0.3, 0, 0),
        (0.5, 2, 100),
        (1.7976931348623157e308, 2, 30),
        (7.0e-10, 0, 0),
        (6.02214076e23, 0, 0),
        (1.602176634e-19, 1, 0),
        (33.3, 0, 0),
        (0.007, 0, 0),
        (1e-5, 0, 0),
        (5e-5, 1, 0),
        (98765.4321, 1, 0),
        (1.5e300, 0, 0),
        (1.2345678901234567e-300, 0, 0),
        (123456789012345680.0, 0, 0),
        // Denormals (x in one word, x over a word; the denormal-aware
        // `__cmpdf2` fake lets them past the zero test) and the extremes.
        (5e-324, 0, 0),
        (1e-323, 0, 0),
        (2.2250738585072009e-308, 0, 0),
        (4.35e-310, 1, 0),
        (1.7976931348623157e308, 0, 0),
        // Powers of two (spec_case); integers above Int_max.
        (0.5, 0, 0),
        (2.2250738585072014e-308, 1, 0),
        (1.152921504606847e18, 0, 0),
        (9007199254740992.0, 0, 0),
        (9.5, 0, 0),
        // Modes outside 0..9, and a mode with junk in the high word.
        (123.456, u64::MAX, 0),
        (123.456, 10, 3),
        (0.1, 0x7fff_ffff, 0),
        (123.456, 0xffff_ffff_0000_0003, 2),
        // The quick path: ilim digits, Steele & White, scaling, failures.
        (123.456, 2, 5),
        (123.456, 3, 2),
        (123.456, 4, 5),
        (123.456, 5, 3),
        (1.996, 2, 3),
        (9.9996, 2, 4),
        (1.5, 2, 4),
        (1.2345, 4, 5),
        (0.999999, 4, 3),
        (2.5, 2, 1),
        (3.5, 2, 1),
        (0.25, 4, 1),
        (1e300, 2, 5),
        (1e35, 2, 3),
        (1e-35, 2, 3),
        (1.234e-5, 2, 4),
        (0.09999999999999999, 3, 1),
        (0.09999999999999999, 2, 3),
        (0.6, 3, 0),
        (0.4, 3, 0),
        (0.5, 3, 0),
        (0.5000000000000001, 3, 0),
        (0.001, 3, 0),
        // Small integers.
        (1.0, 0, 0),
        (123.0, 7, (-3i64) as u64),
        (623.0, 7, (-3i64) as u64),
        (123.0, 7, (-4i64) as u64),
        (123.0, 7, (-1i64) as u64),
        (135.0, 6, 2),
        (999.0, 6, 2),
        // Bignum digits for modes 2..5.
        (0.1996, 6, 3),
        (0.5, 6, 4),
        (1.234e-10, 8, 5),
        (123.456, 9, (-5i64) as u64),
        // Boundaries no earlier row hits: the result_k loop at i == 24
        // and i == 20 + j, the quick path at ilim == 15.
        (0.1, 2, 24),
        (0.1, 2, 15),
        (0.1, 2, 28),
        // The quick path with k estimated as -1, d < 1 and ilim == 0.
        (0.09999999999999999, 3, 0),
        // The shortest/fast-fail ties: r == eps, 1 - r == eps, r == 0.5 + eps.
        (1.4999999999999978, 4, 1),
        (1.5000000000000022, 4, 1),
        (1.5000000000000022, 2, 1),
        // The small-int tie with an even last digit.
        (125.0, 6, 2),
        // The fives step with m5 == 0 (b5 == ilim - 1, no runaway).
        (0.0123, 8, 3),
        (123.456, 9, (-3i64) as u64),
        // The normalise shift with i == 4, b2 == 0, s2 == 0, m2 == 0.
        (0.003, 0, 0),
        (1e53, 6, 3),
        (16.000000059604645, 6, 3),
        // The shortest loop with j == 0, and the low arm with j1 == 0.
        (18014398509481992.0, 0, 0),
        (18014398509481992.0, 1, 0),
        (9007199254740994.0, 0, 0),
        // The `lshift` tie-break (even, then odd).
        (1125899906842624.25, 0, 0),
        (1125899906842624.75, 0, 0),
    ];

    /// [`DTOA_CASES`], each with both signs, with and without an old result (then without an end
    /// pointer).
    #[test]
    fn dtoa_r_cases() {
        run(
            t_dtoa_r,
            0x0042_2780,
            4 * DTOA_CASES.len() as u32,
            &|c, r, seed| {
                let (value, mode, nd) = DTOA_CASES[(seed / 4) as usize];
                let old = seed / 2 % 2 == 1;
                dtoa_call(
                    c,
                    r,
                    value.to_bits(),
                    seed % 2 == 1,
                    mode as i32,
                    nd as i32,
                    old,
                    !old,
                );
                // The whole registers: two rows have a mode with junk in the high word.
                c.g[A2][0] = mode;
                c.g[A3][0] = nd;
            },
        );
    }

    /// `_dtoa_r`'s outputs are what the callers read: checked against the plain Rust formatting
    /// of the same value (shortest digits, mode 0), so the typed body is right and not merely
    /// equal to the twin.
    #[test]
    fn dtoa_r_shortest_digits_are_the_shortest() {
        let values = [
            0.1f64,
            123.456,
            3.141592653589793,
            1e22,
            5e-5,
            0.3333333333333333,
            2.5,
            1e-7,
            4.0e10,
        ];
        for (i, &v) in values.iter().enumerate() {
            let mut c = crate::difftest::fresh();
            let mut r = machine(&mut c, i as u32, 0x0042_2780);
            dtoa_call(&mut c, &mut r, v.to_bits(), false, 0, 0, false, true);
            let (reent, a1) = (c.g[A0][0] as u32, c.g[A1][0]);
            let (decpt_at, sign_at, rve_at) = (OUT, OUT + 4, OUT + 8);
            let text = dtoa_r(&mut c, reent, a1, 0, 0, decpt_at, sign_at, rve_at).unwrap();
            let end = c.bus.read32(rve_at);
            let got: String = (text..end).map(|a| c.bus.read8(a) as char).collect();
            let decpt = c.bus.read32(decpt_at) as i32;
            // `{:e}` is the shortest round-trip form: d.ddddde<exp>.
            let e = format!("{v:e}");
            let (mant, exp) = e.split_once('e').unwrap();
            let want: String = mant.chars().filter(|ch| *ch != '.').collect();
            assert_eq!(got, want, "digits of {v}");
            assert_eq!(decpt, exp.parse::<i32>().unwrap() + 1, "decpt of {v}");
            assert_eq!(c.bus.read32(sign_at), 0);
        }
    }

    /// Doubles the `_gcvt` fixtures format: zero, magnitudes below and above one, the 0.0001 and
    /// `10^ndigit` limits and both sides of them, infinities and NaNs, large and small
    /// exponents, values whose digits end in zeros.
    fn gcvt_values() -> Vec<f64> {
        vec![
            0.0,
            -0.0,
            1.0,
            10.0,
            100.0,
            0.5,
            0.25,
            0.1,
            0.123,
            0.0123,
            0.00123456,
            0.0001,
            0.00010000001,
            0.000099,
            1e-5,
            1e-10,
            1e-300,
            123.456,
            99999.9,
            99999.99,
            100000.0,
            123456.0,
            1234567.0,
            12345.678,
            1e5,
            1e6,
            1e10,
            1e15,
            1e22,
            1e100,
            1e300,
            1.7976931348623157e308,
            5e-324,
            4.35e-310,
            2.0,
            3.0,
            9.5,
            99.5,
            0.999999,
            9.9999995,
            1.5,
            2.5,
            1200.0,
            0.000123,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ]
    }

    /// `_gcvt` against its generated twin with the callees (`__cmpdf2`, `__subdf3`,
    /// `_mprec_log10`, `print_e`, `_dtoa_r`, `strcpy`) real. Branches: a negative value (the
    /// `0 - v`) and not; zero (`"0"`); at most 0.0001 (`print_e`, with `ndigit - 1` and the type
    /// character passed on); at least `10^ndigit` (`print_e`); mode 2 (at least one) and 3
    /// (below one); Infinity/NaN (`strcpy`); integer digits fewer than, as many as and more than
    /// the point position (zero fill up to the point, cut by `ndigit`); no integer digits (the
    /// `'0'` before the point); a negative point position (zeros after the point, cut by
    /// `ndigit`); the digits cut by `ndigit`; `dot` clear (no point when no digits remain) and
    /// set (trailing zeros up to `ndigit`); `ndigit` from -2 to 20.
    #[test]
    fn gcvt_r_matches() {
        let values = gcvt_values();
        let n = values.len() as u32;
        run(t_gcvt_r, 0x0042_1b98, 8 * n, &|c, r, seed| {
            let mut v = values[(seed % n) as usize];
            if seed / n % 2 == 1 {
                v = -v;
            }
            let nd = [1, 2, 3, 5, 6, 8, 10, 15, 17, 20, 0, -1, -2][r.next_u32() as usize % 13];
            let kind = [b'g', b'G', b'e', b'x'][r.next_u32() as usize % 4];
            real_dtoa_world(c, v.to_bits());
            for i in 0..0x80 {
                c.bus.write8(DEST + i, 0x5a);
            }
            c.g[A1][0] = v.to_bits();
            c.g[A2][0] = sx(nd as u32);
            c.g[A3][0] = DEST as u64;
            c.g[T0][0] = kind as u64 | (r.next_u32() as u64) << 8;
            c.g[T1][0] = (seed / (2 * n) % 2) as u64;
        });
    }

    thread_local! {
        static HALTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn count_halt(_: &mut Cpu, pc: u32, msg: &str) {
        assert_eq!(pc, 0x0042_1eb0);
        assert!(msg.contains("0x421eb0"));
        HALTS.with(|h| h.set(h.get() + 1));
    }

    /// 0x421eb0 is a block inside `_dcvt`, which nothing calls: entering it alone halts with a
    /// message (the old body made the `print_f` call and jumped into `_dcvt`'s epilogue).
    #[test]
    fn print_then_tail_421eb0_halts() {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = count_halt;
        c.pc = 0x0042_1eb0;
        a_print_then_tail_421eb0(&mut c);
        assert_eq!(HALTS.with(|h| h.get()), 1);
    }
}
