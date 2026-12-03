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
//!   live in a small stack buffer taken just below `sp` ([`with_buffer`]), as the old frame's
//!   locals did.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops (native code
//! charges no cycles), stack frames and register garbage, and the half-word store order inside
//! `__multiply`/`__mdiff` (only the final words are observable).
//!
//! Left register-level (see the report): `_dtoa_r` (the 4.5 KB digit generator, a soft-double
//! state machine with a dozen loop heads), `_gcvt` and the block at 0x421eb0 (it is not a
//! function: it is a basic block inside `_gcvt`'s frame that jumps to `_gcvt`'s epilogue).

use crate::abi::{arg, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. ------------------------------------------------------

const BALLOC: u32 = 0x0042_0510;
const BFREE: u32 = 0x0042_05b8;
const MULTADD: u32 = 0x0042_05f0;
const HI0BITS: u32 = 0x0042_0830;
const LO0BITS: u32 = 0x0042_08b8;
const I2B: u32 = 0x0042_0978;
const MULTIPLY: u32 = 0x0042_09b0;
const MCMP: u32 = 0x0042_0e28;
const B2D: u32 = 0x0042_10e8;
const CALLOC_R: u32 = 0x0042_24a0;
const MEMCPY: u32 = 0x0041_605c;
const MULDF3: u32 = 0x0041_1fd8;
const DIVDF3: u32 = 0x0041_2280;
const EXTENDSFDF2: u32 = 0x0041_3af8;
const STRTOD: u32 = 0x0041_a7e8;
const FCVTBUF: u32 = 0x0042_18d8;
const FCVT: u32 = 0x0041_8d48;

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
const DOUBLE_P: u32 = 53;
/// Bias + P - 1 (the exponent of the units bit of a normal mantissa).
const DOUBLE_UNIT_EXP: u32 = 1023 + DOUBLE_P - 1;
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
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, &r) in REGS.iter().enumerate() {
        c.g[r][0] = a.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a `size`-byte stack buffer for a callee's output cells (`sp` is restored).
fn with_buffer<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    c.g[SP][0] = sx((saved as u32).wrapping_sub(size));
    let buf = c.g[SP][0] as u32;
    let r = f(c, buf);
    c.g[SP][0] = saved;
    r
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
        let heads = gcall(c, CALLOC_R, [r, FREELIST_HEAD_SIZE, FREELIST_HEADS])?;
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
        rv = gcall(c, CALLOC_R, [r, 1, (x << 2).wrapping_add(BIGINT_X)])?;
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
    let ra = c.g[RA][0];
    let r = balloc(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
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
            let b1 = gcall(c, BALLOC, [r, k.wrapping_add(1)])?;
            let n = rd(c, b.wrapping_add(BIGINT_WDS));
            gcall(
                c,
                MEMCPY,
                [
                    b1.wrapping_add(BIGINT_SIGN),
                    b.wrapping_add(BIGINT_SIGN),
                    (n << 2).wrapping_add(BIGINT_COPY_HEADER),
                ],
            )?;
            gcall(c, BFREE, [r, b])?;
            b = b1;
        }
        wr(c, b.wrapping_add(BIGINT_X).wrapping_add(wds << 2), carry);
        wr(c, b.wrapping_add(BIGINT_WDS), wds.wrapping_add(1));
    }
    Ok(b)
}

fn a_multadd(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multadd(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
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
    let mut b = gcall(c, BALLOC, [r, k])?;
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
            b = gcall(c, MULTADD, [r, b, 10, d])?;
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
            b = gcall(c, MULTADD, [r, b, 10, d])?;
            if left == 0 {
                break;
            }
        }
    }
    Ok(b)
}

fn a_s2b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = s2b(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2) as i32,
        arg(c, 3) as i32,
        arg(c, 4),
    );
    done(c, ra, r);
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
    let prod = gcall(c, BALLOC, [r, k1])?;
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
    let ra = c.g[RA][0];
    let r = multiply(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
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
        b = gcall(c, MULTADD, [r, b, m, 0])?;
    }
    let mut k = k >> 2;
    if k == 0 {
        return Ok(b);
    }
    let mut p5 = rd(c, r.wrapping_add(REENT_P5S));
    if p5 == 0 {
        p5 = gcall(c, I2B, [r, 625])?;
        wr(c, r.wrapping_add(REENT_P5S), p5);
        wr(c, p5.wrapping_add(BIGINT_NEXT), 0);
    }
    loop {
        if k & 1 != 0 {
            let b1 = gcall(c, MULTIPLY, [r, b, p5])?;
            gcall(c, BFREE, [r, b])?;
            b = b1;
        }
        k >>= 1;
        if k == 0 {
            return Ok(b);
        }
        let mut p51 = rd(c, p5.wrapping_add(BIGINT_NEXT));
        if p51 == 0 {
            p51 = gcall(c, MULTIPLY, [r, p5, p5])?;
            wr(c, p5.wrapping_add(BIGINT_NEXT), p51);
            wr(c, p51.wrapping_add(BIGINT_NEXT), 0);
        }
        p5 = p51;
    }
}

fn a_pow5mult(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = pow5mult(c, arg(c, 0), arg(c, 1), arg(c, 2) as i32);
    done(c, ra, r);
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
    let b1 = gcall(c, BALLOC, [r, k1])?;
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
    gcall(c, BFREE, [r, b])?;
    Ok(b1)
}

fn a_lshift(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lshift(c, arg(c, 0), arg(c, 1), arg(c, 2) as i32);
    done(c, ra, r);
}

// --- __mdiff (0x420e90) ------------------------------------------------------------------------

/// `_Bigint *__mdiff(struct _reent *r, _Bigint *a, _Bigint *b)`: `|a - b|` in a new Bigint whose
/// `sign` says whether `a < b` (zero for equal values, as a one-word zero). Subtracts 16 bits at
/// a time with an arithmetic borrow, then trims zero top words.
pub fn mdiff(c: &mut Cpu, r: u32, mut a: u32, mut b: u32) -> R<u32> {
    let i = gcall(c, MCMP, [a, b])? as i32;
    if i == 0 {
        let d = gcall(c, BALLOC, [r, 0])?;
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
    let d = gcall(c, BALLOC, [r, k])?;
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
    let ra = c.g[RA][0];
    let r = mdiff(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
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
    let mut k = gcall(c, HI0BITS, [y])?;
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
    let ra = c.g[RA][0];
    let r = b2d(c, arg(c, 0), arg(c, 1));
    done64(c, ra, r);
}

// --- __d2b (0x421280) --------------------------------------------------------------------------

/// `_Bigint *__d2b(struct _reent *r, double d, int *e, int *bits)`: the mantissa of `|d|` as a
/// one- or two-word Bigint with its trailing zero bits shifted out, `*e` the binary exponent of
/// its units bit and `*bits` its significant bit count (denormals: from the top word's leading
/// zeros).
pub fn d2b(c: &mut Cpu, r: u32, d: u64, e: u32, bits: u32) -> R<u32> {
    let b = gcall(c, BALLOC, [r, 1])?;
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
    // The cells `lo0bits` shifts in place: y at +0, z at +4 of a small stack buffer.
    let (k, i) = with_buffer(c, 8, |c, buf| {
        wr(c, buf.wrapping_add(4), z0);
        wr(c, buf, y0);
        if y0 != 0 {
            let k = gcall(c, LO0BITS, [buf])?;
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
            let k = gcall(c, LO0BITS, [buf.wrapping_add(4)])?;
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
        let h = gcall(c, HI0BITS, [top])?;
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
    let (mut da, mut db, ka, kb) = with_buffer(c, 8, |c, buf| {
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
    let ra = c.g[RA][0];
    let r = ratio(c, arg(c, 0), arg(c, 1));
    done64(c, ra, r);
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
    let ra = c.g[RA][0];
    let r = mprec_log10(c, arg(c, 0) as i32);
    done64(c, ra, r);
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
    let ra = c.g[RA][0];
    let r = vfprintf_round_digits(c, arg(c, 0), arg(c, 1) as i32);
    done(c, ra, Ok(r));
}

// --- atof (0x4187a0), fcvt (0x418d48), fcvtf (0x418d68) ----------------------------------------

/// `double atof(const char *s)`: `strtod(s, NULL)`. The result is the IEEE bit pattern.
pub fn atof(c: &mut Cpu, s: u32) -> R<u64> {
    callx(c, STRTOD, &[w(s), 0])
}

fn a_atof(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = atof(c, arg(c, 0));
    done64(c, ra, r);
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
    let ra = c.g[RA][0];
    let r = fcvtf(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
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
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};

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
            return fall_back(
                c,
                prev_cell(fake_calloc_r),
                ssx3_ee::s15::f_004224a0__generated,
            );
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
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004224A0),
            fake_calloc_r,
            prev_cell(fake_calloc_r),
        );
        c.bus.write32(CALLOC, CALLOC_MAGIC);
        c.bus.write32(CALLOC + 4, ARENA);
        c.bus.write32(CALLOC + 8, successes);
    }

    macro_rules! fake_callee {
        ($name:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != GATE_MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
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
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 4] = [
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041A7E8),
                fake_strtod,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004218D8),
                fake_fcvtbuf,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00418D48),
                fake_fcvt,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00413AF8),
                fake_extendsfdf2,
            ),
        ];
        for (slot, f) in slots {
            hook(slot, f, prev_cell(f));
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
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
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
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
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

    store_v0!(o_mcmp, ssx3_ee::s15::f_00420e28__generated);
    store_v0!(t_mcmp, a_mcmp);

    /// Branches: lengths differ (both directions), equal values, differ at the top word,
    /// differ only at the lowest word, each direction.
    #[test]
    fn mcmp_matches() {
        run_leaf(o_mcmp, t_mcmp, 0x0042_0e28, SEEDS, &|c, r, seed| {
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

    store_v0_64!(o_ulp, ssx3_ee::s15::f_00421020__generated);
    store_v0_64!(t_ulp, a_ulp);

    /// Branches: `L > 0` (exponent above 0x34), the shifted `0x80000` (0x20 < exp <= 0x34), the
    /// `1 << (31 - l)` low word (exp <= 0x20), and the clamp to 1 (exp <= 1).
    #[test]
    fn ulp_matches() {
        const EXPS: [u64; 14] = [
            0, 1, 2, 0x10, 0x1f, 0x20, 0x21, 0x30, 0x34, 0x35, 0x400, 0x7fe, 0x7ff, 0x433,
        ];
        run_leaf(o_ulp, t_ulp, 0x0042_1020, SEEDS, &|c, r, seed| {
            let exp = EXPS[seed as usize % EXPS.len()];
            let frac = ((r.next_u32() as u64) << 32 | r.next_u32() as u64) & 0xf_ffff_ffff_ffff;
            let sign = (r.next_u32() as u64 & 1) << 63;
            c.g[A0][0] = sign | exp << 52 | frac;
        });
    }

    // --- _Balloc ---

    store_v0!(o_balloc, ssx3_ee::s15::f_00420510__generated);
    store_v0!(t_balloc, a_balloc);

    /// Branches: bucket hit; bucket empty (new Bigint); bucket empty and its `calloc` fails; no
    /// bucket heads (their `calloc` fails; they are made and a Bigint follows; they are made and
    /// the Bigint's `calloc` fails).
    #[test]
    fn balloc_matches() {
        run(o_balloc, t_balloc, 0x0042_0510, 288, &|c, r, seed| {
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

    store_v0!(o_multadd, ssx3_ee::s15::f_004205f0__generated);
    store_v0!(t_multadd, a_multadd);

    /// Branches: no carry out; a carry into a new word with room; a carry with `wds == maxwds`
    /// (the move to the next size class, through `Balloc`, `memcpy`, `Bfree`).
    #[test]
    fn multadd_matches() {
        run(o_multadd, t_multadd, 0x0042_05f0, 256, &|c, r, seed| {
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

    store_v0!(o_s2b, ssx3_ee::s15::f_004206f8__generated);
    store_v0!(t_s2b, a_s2b);

    /// Branches: one word and several (the size loop), `nd0` below 10 (no digits before the
    /// point beyond the first nine) and above, `nd` equal to `nd0 + 1` and beyond (the fraction
    /// loop), `nd <= 9` (no loop at all).
    #[test]
    fn s2b_matches() {
        run(o_s2b, t_s2b, 0x0042_06f8, 240, &|c, r, seed| {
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

    store_v0!(o_multiply, ssx3_ee::s15::f_004209b0__generated);
    store_v0!(t_multiply, a_multiply);

    /// Branches: both operand orders, the product one class up (`wc > maxwds`) and not, zero and
    /// nonzero low and high half-word digits (the edge-heavy words), zero top words trimmed.
    #[test]
    fn multiply_matches() {
        run(o_multiply, t_multiply, 0x0042_09b0, 300, &|c, r, seed| {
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

    store_v0!(o_pow5mult, ssx3_ee::s15::f_00420bc8__generated);
    store_v0!(t_pow5mult, a_pow5mult);

    /// Branches: `k & 3` zero and not; `k >> 2` zero; the power chain not cached (built with
    /// `i2b` and squaring) and cached to one, two and three links; bits set and clear.
    #[test]
    fn pow5mult_matches() {
        run(o_pow5mult, t_pow5mult, 0x0042_0bc8, 300, &|c, r, seed| {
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

    store_v0!(o_lshift, ssx3_ee::s15::f_00420cc8__generated);
    store_v0!(t_lshift, a_lshift);

    /// Branches: whole words only (`k & 31 == 0`), a shift with and without a carry word, no
    /// zero words (`k < 32`) and some, the size class growing and not.
    #[test]
    fn lshift_matches() {
        run(o_lshift, t_lshift, 0x0042_0cc8, 300, &|c, r, seed| {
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

    store_v0!(o_mdiff, ssx3_ee::s15::f_00420e90__generated);
    store_v0!(t_mdiff, a_mdiff);

    /// Branches: equal values (the one-word zero), `a > b` and `a < b` (the sign), different
    /// lengths (the borrow through the rest of `a`), zero top words trimmed.
    #[test]
    fn mdiff_matches() {
        run(o_mdiff, t_mdiff, 0x0042_0e90, 300, &|c, r, seed| {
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

    store_v0_64!(o_b2d, ssx3_ee::s15::f_004210e8__generated);
    store_v0_64!(t_b2d, a_b2d);

    /// Branches: the top word with fewer than 11 leading zeros (`k < 11`), exactly 11 (aligned),
    /// and more; one word (nothing below the top) and several (one or two words below).
    #[test]
    fn b2d_matches() {
        run_leaf(o_b2d, t_b2d, 0x0042_10e8, 330, &|c, r, seed| {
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

    store_v0!(o_d2b, ssx3_ee::s15::f_00421280__generated);
    store_v0!(t_d2b, a_d2b);

    /// Branches: a normal number with a nonzero low word (shifted and not), with a zero low word,
    /// a denormal with each, zero; the two-word and one-word result.
    #[test]
    fn d2b_matches() {
        run(o_d2b, t_d2b, 0x0042_1280, 300, &|c, r, seed| {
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

    store_v0_64!(o_ratio, ssx3_ee::s15::f_00421400__generated);
    store_v0_64!(t_ratio, a_ratio);

    /// Branches: the exponent difference positive (scales `da`) and not (scales `db`), equal and
    /// different lengths.
    #[test]
    fn ratio_matches() {
        run_leaf(o_ratio, t_ratio, 0x0042_1400, 300, &|c, r, seed| {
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

    store_v0_64!(o_log10, ssx3_ee::s15::f_004214c0__generated);
    store_v0_64!(t_log10, a_mprec_log10);

    /// Branches: the table (including a negative index, which newlib reads unbounded) and the
    /// multiplication loop.
    #[test]
    fn mprec_log10_matches() {
        run_leaf(o_log10, t_log10, 0x0042_14c0, 40, &|c, _r, seed| {
            c.g[A0][0] = sx(seed.wrapping_sub(3));
        });
    }

    // --- vfprintf_RoundDigits ---

    store_v0!(o_round, ssx3_ee::s15::f_0041ae00__generated);
    store_v0!(t_round, a_round_digits);

    /// Branches: `n <= 0`; the kept digit below '5'; carries over a run of nines that stops at a
    /// digit and that ripples past the leading digit; a negative byte.
    #[test]
    fn round_digits_matches() {
        run_leaf(o_round, t_round, 0x0041_ae00, SEEDS, &|c, r, seed| {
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

    store_v0_64!(o_atof, ssx3_ee::s15::f_004187a0__generated);
    store_v0_64!(t_atof, a_atof);
    store_v0!(o_fcvt, ssx3_ee::s15::f_00418d48__generated);
    store_v0!(t_fcvt, a_fcvt);
    store_v0!(o_fcvtf, ssx3_ee::s15::f_00418d68__generated);
    store_v0!(t_fcvtf, a_fcvtf);

    #[test]
    fn atof_matches() {
        run_leaf(o_atof, t_atof, 0x0041_87a0, 40, &|c, r, _seed| {
            arm_fakes(c, (r.next_u32() as u64) << 32 | r.next_u32() as u64);
            c.g[A0][0] = TEXT as u64;
        });
    }

    #[test]
    fn fcvt_matches() {
        run_leaf(o_fcvt, t_fcvt, 0x0041_8d48, 40, &|c, r, _seed| {
            arm_fakes(c, r.next_u32() as u64 | 0x1000_0000);
            c.g[A0][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            c.g[A1][0] = (r.next_u32() % 20) as u64;
            c.g[A2][0] = (OUT) as u64;
            c.g[A3][0] = (OUT + 4) as u64;
        });
    }

    #[test]
    fn fcvtf_matches() {
        run_leaf(o_fcvtf, t_fcvtf, 0x0041_8d68, 40, &|c, r, _seed| {
            arm_fakes(c, r.next_u32() as u64 | 0x1000_0000);
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = (r.next_u32() % 20) as u64;
            c.g[A2][0] = (OUT) as u64;
            c.g[A3][0] = (OUT + 4) as u64;
        });
    }
}
