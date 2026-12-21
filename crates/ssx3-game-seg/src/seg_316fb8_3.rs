//! `seg_316fb8_3` (libc `_strtod_r`), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_316fb8-3`): `_strtod_r` (0x004198d8).
//!
//! David Gay's `strtod` in newlib, on soft-float doubles. The parser is Rust control flow over
//! typed locals (`sign`, the digit accumulators, `nd`/`nd0`/`nf`, the decimal exponent and the
//! final text pointer). The correction loop and its bigint state are a typed state machine.
//! Soft-double values in GPRs stay whole 64-bit lanes; the bigint pointer fields are the guest
//! heap's 32-bit pointers; the caller's `errno` and `endptr` outputs are written at their
//! original points. Calls to the soft-float, bigint and `memcpy` callees stay calls by address
//! with whole 64-bit lanes, in the old order.
//!
//! The only stack cells kept are the two `int` outputs of `__d2b` (`bbe` and `bbbits`), read
//! back immediately after that call, in a 0xf0-byte frame matching the old frame depth.
//!
//! Not reproduced on purpose: cycle charges, event delivery on the parse and correction back
//! edges (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due), saved callee registers and stale argument registers for callees that ignore them.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Entry, frame and named offsets. -----------------------------------------------------------

const ENTRY: u32 = 0x0041_98d8;

/// The old frame size; its first two words are the `__d2b` outputs (`bbe`, `bbbits`).
const FRAME: u32 = 0xf0;

const D2B_BBE: u32 = 0x0;
const D2B_BITS: u32 = 0x4;

// --- Guest functions called by address. --------------------------------------------------------

const FLOATSIDF: u32 = 0x0041_2550;
const FLOATDIDF: u32 = 0x0041_1438;
const ADDDF3: u32 = 0x0041_1f18;
const SUBDF3: u32 = 0x0041_1f70;
const MULDF3: u32 = 0x0041_1fd8;
const DIVDF3: u32 = 0x0041_2280;
const CMPDF2: u32 = 0x0041_2500;
const FIXDFSI: u32 = 0x0041_2608;
const FIXDFDI: u32 = 0x0042_d320;
const ULP: u32 = 0x0042_1020;
const S2B: u32 = 0x0042_06f8;
const BALLOC: u32 = 0x0042_0510;
const BFREE: u32 = 0x0042_05b8;
const MEMCPY: u32 = 0x0041_605c;
const D2B: u32 = 0x0042_1280;
const I2B: u32 = 0x0042_0978;
const POW5MULT: u32 = 0x0042_0bc8;
const MULTIPLY: u32 = 0x0042_09b0;
const LSHIFT: u32 = 0x0042_0cc8;
const MDIFF: u32 = 0x0042_0e90;
const MCMP: u32 = 0x0042_0e28;
const RATIO: u32 = 0x0042_1400;

// --- Guest tables read by the old body. --------------------------------------------------------

const TENS: u32 = 0x0049_a8f8;
const HUGE: u32 = 0x0049_a898;
const BIGTENS: u32 = 0x0049_a9c0;
const TINYTENS: u32 = 0x0049_a9e8;

// --- Double constants and masks. ---------------------------------------------------------------

const ERANGE: u64 = 0x22;
const TWO32: u64 = 0x41f0_0000_0000_0000;
const TWO: u64 = 0x4000_0000_0000_0000;
const ONE: u64 = 0x3ff0_0000_0000_0000;
const HALF: u64 = 0x3fe0_0000_0000_0000;
const MINUS_ONE: u64 = 0xbff0_0000_0000_0000;
const FRAC_MASK: u64 = u64::MAX >> 12;
const LOW_MASK: u64 = u64::MAX >> 32;
const BIG: u64 = 0x7fef_ffff_ffff_ffff;
const BIG_HIGH: u64 = 0x7fef_ffff_0000_0000;
const HALF_LO: u64 = 0x3fdf_ffff_94a0_3595;
const HALF_HI: u64 = 0x3fe0_0000_35af_e535;
const QUARTER_LO: u64 = 0x3fcf_ffff_94a0_3595;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn lb(c: &mut Cpu, a: u32) -> i64 {
    c.bus.read8(a) as i8 as i64
}

#[inline]
fn lbu(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read8(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, r) in REGS.into_iter().enumerate() {
        c.g[r][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Parsing (no guest calls). -----------------------------------------------------------------

enum Parsed {
    Out {
        sign: bool,
        end: u32,
    },
    Number {
        sign: bool,
        end: u32,
        s0: u32,
        y: u32,
        z: u64,
        nd: i32,
        nd0: i32,
        nf: i32,
        e: i64,
    },
}

fn frac_append(nd: &mut i32, y: &mut u32, z: &mut u64, digit: u32) {
    let in_y = *nd < 9;
    *nd = (*nd as u32).wrapping_add(1) as i32;
    if in_y {
        *y = (*y as i32).wrapping_mul(10).wrapping_add(digit as i32) as u32;
    } else {
        let in_z = *nd < 17;
        let mut v0 = z.wrapping_shl(2);
        if in_z {
            v0 = v0.wrapping_add(*z);
            v0 <<= 1;
            *z = (digit as u64).wrapping_add(v0);
        }
    }
}

fn frac_mul(nd: &mut i32, y: &mut u32, z: &mut u64) {
    let in_y = *nd < 9;
    *nd = (*nd as u32).wrapping_add(1) as i32;
    if in_y {
        *y = (*y as i32).wrapping_mul(10) as u32;
    } else {
        let in_z = *nd < 17;
        let mut v0 = z.wrapping_shl(2);
        if in_z {
            v0 = v0.wrapping_add(*z);
            *z = v0 << 1;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn digend(
    sign: bool,
    end: u32,
    a1: u32,
    s0: u32,
    y: u32,
    z: u64,
    nd: i32,
    nd0: i32,
    nf: i32,
    e: i64,
    nz: i32,
    nz0: bool,
) -> Parsed {
    if nd != 0 {
        return Parsed::Number {
            sign,
            end,
            s0,
            y,
            z,
            nd,
            nd0,
            nf,
            e,
        };
    }
    let mut a1 = a1;
    let mut end = end;
    if nz0 {
        a1 = end;
    }
    if nz == 0 {
        end = a1;
    }
    Parsed::Out { sign, end }
}

fn parse(c: &mut Cpu, s00: u32) -> Parsed {
    let mut s = s00;
    let mut sign = false;
    let mut nz0 = false;
    let mut nz: i32 = 0;
    let mut z: u64;
    let mut y: u32;
    let mut nd: i32;
    let mut nf: i32;
    let mut e: i64;
    let mut s0_pos: u32;
    let mut a1 = s00;
    let mut esign = false;
    let nd0: i32;
    let ch: i64;

    // Blank skipping and the sign switch.
    loop {
        let v1 = lb(c, s);
        if (v1 as u64) < 0x2e {
            match v1 {
                0 => return Parsed::Out { sign, end: s00 },
                9..=13 | 32 => {
                    s = s.wrapping_add(1);
                    continue;
                }
                45 | 43 => {
                    if v1 == 45 {
                        sign = true;
                    }
                    s = s.wrapping_add(1);
                    let v0 = lb(c, s);
                    if v0 == 0 {
                        return Parsed::Out { sign, end: s00 };
                    }
                    ch = lb(c, s);
                    break;
                }
                _ => {
                    ch = lb(c, s);
                    break;
                }
            }
        } else {
            ch = v1;
            break;
        }
    }

    // First character after blanks/sign, leading zeros, and the start of the mantissa.
    let mut ch_m: i64;
    if ch == 0x30 {
        nz0 = true;
        loop {
            s = s.wrapping_add(1);
            let v1 = lb(c, s);
            let v0 = lbu(c, s) as i64;
            if v1 == 0x30 {
                continue;
            }
            let end = v1 == 0;
            if end {
                return Parsed::Out { sign, end: s };
            }
            ch_m = (v0 as u8 as i8) as i64;
            break;
        }
    } else {
        let a0 = lbu(c, s) as i64;
        ch_m = (a0 as u8 as i8) as i64;
    }
    s0_pos = s;
    z = 0;
    y = 0;
    nd = 0;
    nf = 0;

    // Integer digits: the first nine in y (wrapping 32-bit), the next seven in z.
    if (48..58).contains(&ch_m) {
        loop {
            if nd < 9 {
                let y_sx = y as i32 as i64;
                let prod = y_sx.wrapping_mul(10) as i32;
                let v0 = (prod as u32).wrapping_add(ch_m as u32);
                y = v0.wrapping_sub(0x30);
            } else if nd < 16 {
                let mut v0 = z.wrapping_shl(2);
                v0 = v0.wrapping_add(z);
                v0 <<= 1;
                v0 = v0.wrapping_add(ch_m as u64);
                z = v0.wrapping_sub(0x30);
            }
            s = s.wrapping_add(1);
            let a0c = lb(c, s);
            let below = a0c < 48;
            nd = (nd as u32).wrapping_add(1) as i32;
            if !below && a0c < 58 {
                ch_m = a0c;
                continue;
            }
            ch_m = a0c;
            break;
        }
    }

    // The point and fraction.
    nd0 = nd;
    let mut ch_p = ch_m;
    let mut to_frac = false;
    if ch_p == 0x2e {
        s = s.wrapping_add(1);
        ch_p = lb(c, s);
        if nd != 0 {
            to_frac = true;
        } else if ch_p != 0x30 {
            let v0 = sx((ch_p as u32).wrapping_sub(0x31));
            if (v0 as u64) < 9 {
                nf = nz;
                s0_pos = s;
                nz = 0;
                to_frac = true;
            }
        } else {
            loop {
                s = s.wrapping_add(1);
                let a0c = lb(c, s);
                let zero = a0c == 0x30;
                nz = (nz as u32).wrapping_add(1) as i32;
                if zero {
                    continue;
                }
                let v0 = sx((a0c as u32).wrapping_sub(0x31));
                ch_p = a0c;
                if (v0 as u64) < 9 {
                    nf = nz;
                    s0_pos = s;
                    nz = 0;
                    to_frac = true;
                }
                break;
            }
        }
    }

    if to_frac {
        'frac: loop {
            let v0 = sx((ch_p as u32).wrapping_sub(0x30));
            if (v0 as u64) >= 10 {
                break 'frac;
            }
            let digit = (ch_p as u32).wrapping_sub(0x30);
            nz = (nz as u32).wrapping_add(1) as i32;
            if digit == 0 {
                s = s.wrapping_add(1);
                ch_p = lb(c, s);
                continue 'frac;
            }
            let pending = 1i64 < nz as i64;
            nf = (nf as u32).wrapping_add(nz as u32) as i32;
            if !pending {
                frac_append(&mut nd, &mut y, &mut z, digit);
            } else {
                let mut a3 = (nz as u32).wrapping_sub(1) as i32;
                loop {
                    frac_mul(&mut nd, &mut y, &mut z);
                    a3 = (a3 as u32).wrapping_sub(1) as i32;
                    if a3 == 0 {
                        break;
                    }
                }
                frac_append(&mut nd, &mut y, &mut z, digit);
            }
            nz = 0;
            s = s.wrapping_add(1);
            ch_p = lb(c, s);
        }
    }

    // The exponent.
    e = 0;
    if ch_p != 0x65 && ch_p != 0x45 {
        return digend(sign, s, a1, s0_pos, y, z, nd, nd0, nf, e, nz, nz0);
    }
    if nd != 0 || nz != 0 || nz0 {
        a1 = s;
    } else {
        return Parsed::Out { sign, end: a1 };
    }
    s = s.wrapping_add(1);
    let mut a0c = lb(c, s);
    let v0: i64;
    if a0c == 0x2b {
        s = s.wrapping_add(1);
        a0c = lb(c, s);
        v0 = sx((a0c as u32).wrapping_sub(0x30)) as i64;
    } else if a0c == 0x2d {
        esign = true;
        s = s.wrapping_add(1);
        a0c = lb(c, s);
        v0 = sx((a0c as u32).wrapping_sub(0x30)) as i64;
    } else {
        v0 = sx((a0c as u32).wrapping_sub(0x30)) as i64;
    }
    if (v0 as u64) >= 10 {
        s = a1;
        return digend(sign, s, a1, s0_pos, y, z, nd, nd0, nf, e, nz, nz0);
    }
    let exp_v0: i64;
    if a0c != 0x30 {
        exp_v0 = sx((a0c as u32).wrapping_sub(0x31)) as i64;
    } else {
        s = s.wrapping_add(1);
        loop {
            a0c = lb(c, s);
            if a0c == 0x30 {
                s = s.wrapping_add(1);
                continue;
            }
            exp_v0 = sx((a0c as u32).wrapping_sub(0x31)) as i64;
            break;
        }
    }
    if (exp_v0 as u64) >= 9 {
        e = 0;
        return digend(sign, s, a1, s0_pos, y, z, nd, nd0, nf, e, nz, nz0);
    }
    let a3_exp = s;
    e = sx((a0c as u32).wrapping_sub(0x30)) as i64;
    s = s.wrapping_add(1);
    a0c = lb(c, s);
    if a0c >= 48 {
        loop {
            if a0c < 58 {
                s = s.wrapping_add(1);
                let v1 = e;
                let mut v0e = v1.wrapping_shl(2);
                v0e = v0e.wrapping_add(v1);
                v0e <<= 1;
                v0e = v0e.wrapping_add(a0c as i64);
                a0c = lb(c, s);
                let new_e = v0e.wrapping_sub(0x30) as i64;
                let below = a0c < 48;
                e = new_e;
                if !below {
                    continue;
                }
            }
            break;
        }
    }
    let count = sx(s.wrapping_sub(a3_exp)) as i64;
    let mut a3v = e;
    if count >= 9 {
        a3v = 0x98967f;
    }
    if esign {
        a3v = 0u64.wrapping_sub(a3v as u64) as i64;
    }
    e = a3v;
    digend(sign, s, a1, s0_pos, y, z, nd, nd0, nf, e, nz, nz0)
}

// --- State shared by convert/scale and the bigint correction loop. -----------------------------

#[derive(Default)]
struct St {
    reent: u64,
    ptr: u32,
    se: u32,
    s: u32,
    sign: bool,
    rv: u64,
    z: u64,
    nd: i32,
    nd0: i32,
    y: u32,
    e: i64,
    eint: i32,
    nf: i32,
    s0_pos: u32,
    k: i32,
    e1: i32,
    bb: u32,
    bd: u32,
    bd0: u32,
    bs: u32,
    delta: u32,
    j: i32,
    cmp_res: u64,
    dsign: bool,
    aadj: u64,
    aadj1: u64,
    adj_y: u32,
}

#[derive(Clone, Copy)]
enum Step {
    Convert,
    Scale(i32),
    Ovfl,
    BigPow,
    BigLoop,
    BigLast,
    Neg,
    TinyLoop,
    TinyLast,
    Undfl,
    UlpAdd,
    BigComp,
    Lshift1,
    Cmp,
    RoundDown,
    Odd,
    Ratio,
    NegAdj,
    Adj,
    Next,
    LoopTop,
    Free,
    Out,
}

fn convert(c: &mut Cpu, st: &mut St) -> R<Step> {
    let short = (st.nd as i64) < 17;
    let v1 = st.e.wrapping_sub(st.nf as i64);
    st.k = if short { st.nd } else { 0x10 };
    st.e1 = v1 as i32;
    st.e = v1;
    let mut a0 = call_full(c, FLOATSIDF, &[sx(st.y), 0, 0, 0, 0, 0, 0, 0])?;
    if st.nd0 == 0 {
        st.nd0 = st.nd;
    }
    if (st.y as i32) < 0 {
        a0 = call_full(c, ADDDF3, &[a0, TWO32, 0, 0, 0, 0, 0, 0])?;
    }
    st.rv = a0;
    if (st.k as i64) >= 10 {
        let v0addr = TENS.wrapping_add((st.k as u32).wrapping_sub(9).wrapping_mul(8));
        let v0val = c.ld(v0addr);
        let prod = call_full(c, MULDF3, &[v0val, a0, 0, 0, 0, 0, 0, 0])?;
        let z_neg = (st.z as i64) < 0;
        st.rv = prod;
        if !z_neg {
            let zd = call_full(c, FLOATDIDF, &[st.z, 0, 0, 0, 0, 0, 0, 0])?;
            st.rv = call_full(c, ADDDF3, &[st.rv, zd, 0, 0, 0, 0, 0, 0])?;
        } else {
            let half_or = (st.z >> 1) | (st.z & 1);
            let hd = call_full(c, FLOATDIDF, &[half_or, 0, 0, 0, 0, 0, 0, 0])?;
            let doubled = call_full(c, ADDDF3, &[hd, hd, 0, 0, 0, 0, 0, 0])?;
            st.rv = call_full(c, ADDDF3, &[st.rv, doubled, 0, 0, 0, 0, 0, 0])?;
        }
    }
    st.bd0 = 0;
    if (st.nd as i64) >= 16 {
        let diff = (st.nd.wrapping_sub(st.k)) as i32;
        return Ok(Step::Scale(diff));
    }
    let v0 = st.e;
    if v0 == 0 {
        return Ok(Step::Out);
    }
    let negative = v0 <= 0;
    let small = v0 < 23;
    if negative {
        let tiny = st.e < -22;
        let diff = st.nd.wrapping_sub(st.k);
        if tiny {
            return Ok(Step::Scale(diff));
        }
        let v1shift = (st.e as u32).wrapping_shl(3);
        let addr = TENS.wrapping_sub(v1shift);
        let denom = c.ld(addr);
        let d = call_full(c, DIVDF3, &[st.rv, denom, 0, 0, 0, 0, 0, 0])?;
        st.rv = d;
        return Ok(Step::Out);
    }
    if small {
        let v1shift = (st.e as u32).wrapping_shl(3);
        let addr = TENS.wrapping_add(v1shift);
        let factor = c.ld(addr);
        let prod = call_full(c, MULDF3, &[factor, st.rv, 0, 0, 0, 0, 0, 0])?;
        st.rv = prod;
        return Ok(Step::Out);
    }
    let a3 = 15i32.wrapping_sub(st.nd);
    let v0 = (a3 as u32).wrapping_add(0x16) as i32;
    let too_big = (v0 as i64) < st.e;
    let diff = st.nd.wrapping_sub(st.k);
    if too_big {
        return Ok(Step::Scale(diff));
    }
    let v1_new = st.e.wrapping_sub(a3 as i64);
    let v0shift = (a3 as u32).wrapping_shl(3);
    let addr_pre = TENS.wrapping_add(v0shift);
    let a1_cur = st.rv;
    let a0_pre = c.ld(addr_pre);
    st.e = v1_new;
    let prod = call_full(c, MULDF3, &[a0_pre, a1_cur, 0, 0, 0, 0, 0, 0])?;
    let v1shift = (st.e as u32).wrapping_shl(3);
    let addr2 = TENS.wrapping_add(v1shift);
    let factor2 = c.ld(addr2);
    let prod2 = call_full(c, MULDF3, &[factor2, prod, 0, 0, 0, 0, 0, 0])?;
    st.rv = prod2;
    Ok(Step::Out)
}

fn scale(c: &mut Cpu, st: &mut St, diff: i32) -> R<Step> {
    st.e1 = (st.e1 as u32).wrapping_add(diff as u32) as i32;
    let not_positive = st.e1 <= 0;
    let a3 = st.e1 & 0xf;
    if not_positive {
        return Ok(Step::Neg);
    }
    if a3 != 0 {
        let v1shift = (a3 as u32).wrapping_shl(3) as i32;
        let addr = (TENS as i32).wrapping_add(v1shift) as u32;
        let factor = c.ld(addr);
        let prod = call_full(c, MULDF3, &[factor, st.rv, 0, 0, 0, 0, 0, 0])?;
        st.rv = prod;
    }
    st.e1 &= !0xf;
    let done = st.e1 == 0;
    let in_range = (st.e1 as i64) < 309;
    if done {
        return Ok(Step::BigComp);
    }
    if in_range {
        st.e1 >>= 4;
        return Ok(Step::BigPow);
    }
    Ok(Step::Ovfl)
}

fn ovfl(c: &mut Cpu, st: &mut St) -> R<Step> {
    c.sw(st.ptr, ERANGE);
    let have = st.bd0 != 0;
    st.rv = c.ld(HUGE);
    if have {
        Ok(Step::Free)
    } else {
        Ok(Step::Out)
    }
}

fn undfl(c: &mut Cpu, st: &mut St) -> R<Step> {
    c.sw(st.ptr, ERANGE);
    st.rv = 0;
    if st.bd0 != 0 {
        Ok(Step::Free)
    } else {
        Ok(Step::Out)
    }
}

fn bigpow(c: &mut Cpu, st: &mut St) -> R<Step> {
    let _ = c;
    st.j = 0;
    if st.e1 == 0 {
        return Ok(Step::BigComp);
    }
    if st.e1 < 2 {
        return Ok(Step::BigLast);
    }
    Ok(Step::BigLoop)
}

fn bigloop(c: &mut Cpu, st: &mut St) -> R<Step> {
    if (st.e1 & 1) != 0 {
        let addr = BIGTENS.wrapping_add((st.j as u32).wrapping_mul(8));
        let factor = c.ld(addr);
        let prod = call_full(c, MULDF3, &[factor, st.rv, 0, 0, 0, 0, 0, 0])?;
        st.rv = prod;
    }
    st.e1 = (st.e1 as u32 as i32) >> 1;
    st.j = (st.j as u32).wrapping_add(1) as i32;
    if (st.e1 as i64) >= 2 {
        Ok(Step::BigLoop)
    } else {
        Ok(Step::BigLast)
    }
}

fn biglast(c: &mut Cpu, st: &mut St) -> R<Step> {
    let hi = ((st.rv as i64) >> 32) as u64;
    let hi_adj = (hi as u32).wrapping_add(0xfcb0_0000) as i32;
    let jshift = (st.j as u32).wrapping_shl(3) as i32;
    let addr = (BIGTENS as i32).wrapping_add(jshift) as u32;
    let a0 = c.ld(addr);
    let a1 = ((hi_adj as u32 as u64) << 32) | (st.rv & LOW_MASK);
    let prod = call_full(c, MULDF3, &[a0, a1, 0, 0, 0, 0, 0, 0])?;
    st.rv = prod;
    let a0h = ((st.rv as i64) >> 32) as u64;
    let s2 = a0h & 0x7ff0_0000;
    if 0x7ca0_0000u64 < s2 {
        return Ok(Step::Ovfl);
    }
    if 0x7c90_0000u64 < s2 {
        st.rv = (st.rv & LOW_MASK) | BIG_HIGH | LOW_MASK;
    } else {
        let v0_hi = (a0h as u32).wrapping_add(0x0350_0000) as i32;
        st.rv = (st.rv & LOW_MASK) | (((v0_hi as u32) as u64) << 32);
    }
    Ok(Step::BigComp)
}

fn neg(c: &mut Cpu, st: &mut St) -> R<Step> {
    if st.e1 >= 0 {
        return Ok(Step::BigComp);
    }
    st.e1 = (0u32.wrapping_sub(st.e1 as u32)) as i32;
    let a3 = st.e1 & 0xf;
    if a3 != 0 {
        let v1shift = (a3 as u32).wrapping_shl(3) as i32;
        let addr = (TENS as i32).wrapping_add(v1shift) as u32;
        let denom = c.ld(addr);
        let d = call_full(c, DIVDF3, &[st.rv, denom, 0, 0, 0, 0, 0, 0])?;
        st.rv = d;
    }
    st.e1 &= !0xf;
    let done = st.e1 == 0;
    st.e1 >>= 4;
    if done {
        return Ok(Step::BigComp);
    }
    let in_range = (st.e1 as i64) < 32;
    st.j = 0;
    if !in_range {
        return Ok(Step::Undfl);
    }
    if (st.e1 as i64) < 2 {
        return Ok(Step::TinyLast);
    }
    Ok(Step::TinyLoop)
}

fn tinyloop(c: &mut Cpu, st: &mut St) -> R<Step> {
    if (st.e1 & 1) != 0 {
        let addr = TINYTENS.wrapping_add((st.j as u32).wrapping_mul(8));
        let factor = c.ld(addr);
        let prod = call_full(c, MULDF3, &[factor, st.rv, 0, 0, 0, 0, 0, 0])?;
        st.rv = prod;
    }
    st.e1 = (st.e1 as u32 as i32) >> 1;
    st.j = (st.j as u32).wrapping_add(1) as i32;
    if (st.e1 as i64) >= 2 {
        Ok(Step::TinyLoop)
    } else {
        Ok(Step::TinyLast)
    }
}

fn tinylast(c: &mut Cpu, st: &mut St) -> R<Step> {
    let jshift = (st.j as u32).wrapping_shl(3) as i32;
    let addr = (TINYTENS as i32).wrapping_add(jshift) as u32;
    let factor = c.ld(addr);
    let rv0 = st.rv;
    let prod = call_full(c, MULDF3, &[factor, st.rv, 0, 0, 0, 0, 0, 0])?;
    st.rv = prod;
    let cmp = call_full(c, CMPDF2, &[prod, 0, 0, 0, 0, 0, 0, 0])?;
    if cmp != 0 {
        return Ok(Step::BigComp);
    }
    let doubled = call_full(c, ADDDF3, &[rv0, rv0, 0, 0, 0, 0, 0, 0])?;
    let prod2 = call_full(c, MULDF3, &[factor, doubled, 0, 0, 0, 0, 0, 0])?;
    let cmp2 = call_full(c, CMPDF2, &[prod2, 0, 0, 0, 0, 0, 0, 0])?;
    st.rv = 1;
    if cmp2 != 0 {
        Ok(Step::BigComp)
    } else {
        Ok(Step::Undfl)
    }
}

fn ulpadd(c: &mut Cpu, st: &mut St) -> R<Step> {
    let ulp = call_full(c, ULP, &[st.rv, 0, 0, 0, 0, 0, 0, 0])?;
    let sum = call_full(c, ADDDF3, &[ulp, st.rv, 0, 0, 0, 0, 0, 0])?;
    st.rv = sum;
    Ok(Step::Free)
}

fn bigcomp(c: &mut Cpu, st: &mut St) -> R<Step> {
    let bd0 = call_full(
        c,
        S2B,
        &[
            st.reent,
            sx(st.s0_pos),
            sx(st.nd0 as u32),
            sx(st.nd as u32),
            sx(st.y),
            0,
            0,
            0,
        ],
    )? as u32;
    st.bd0 = bd0;
    st.eint = st.e as i32;
    Ok(Step::LoopTop)
}

fn lshift1(c: &mut Cpu, st: &mut St) -> R<Step> {
    let d_full = call_full(c, LSHIFT, &[st.reent, sx(st.delta), 1, 0, 0, 0, 0, 0])?;
    st.delta = d_full as u32;
    let cmp = call_full(c, MCMP, &[d_full, sx(st.bs), 0, 0, 0, 0, 0, 0])?;
    if (cmp as i64) > 0 {
        Ok(Step::RoundDown)
    } else {
        Ok(Step::Free)
    }
}

fn cmp_step(c: &mut Cpu, st: &mut St) -> R<Step> {
    let _ = c;
    if st.cmp_res != 0 {
        return Ok(Step::Ratio);
    }
    if !st.dsign {
        if (st.rv & FRAC_MASK) != 0 {
            return Ok(Step::Odd);
        }
        return Ok(Step::RoundDown);
    }
    if (st.rv & FRAC_MASK) != FRAC_MASK {
        return Ok(Step::Odd);
    }
    let hi = ((st.rv as i64) >> 32) as u64;
    let mut v0 = (hi & 0x7ff0_0000).wrapping_add(0x0010_0000);
    v0 <<= 32;
    let mut rv = (st.rv & LOW_MASK) | v0;
    rv &= u64::MAX << 32;
    st.rv = rv;
    Ok(Step::Free)
}

fn rounddown(c: &mut Cpu, st: &mut St) -> R<Step> {
    let _ = c;
    let hi = ((st.rv as i64) >> 32) as u64;
    let v0 = ((hi & 0x7ff0_0000) as u32).wrapping_add(0xfff0_0000) as i32;
    let v0_hi = (v0 as u32 as u64) << 32;
    let v1 = 0x000f_ffff_0000_0000u64 | v0_hi;
    st.rv = (st.rv & LOW_MASK) | v1 | LOW_MASK;
    Ok(Step::Free)
}

fn odd(c: &mut Cpu, st: &mut St) -> R<Step> {
    if (st.rv as u32 & 1) == 0 {
        return Ok(Step::Free);
    }
    if st.dsign {
        return Ok(Step::UlpAdd);
    }
    let ulp = call_full(c, ULP, &[st.rv, 0, 0, 0, 0, 0, 0, 0])?;
    let sub = call_full(c, SUBDF3, &[st.rv, ulp, 0, 0, 0, 0, 0, 0])?;
    st.rv = sub;
    let cmp = call_full(c, CMPDF2, &[sub, 0, 0, 0, 0, 0, 0, 0])?;
    if cmp == 0 {
        Ok(Step::Undfl)
    } else {
        Ok(Step::Free)
    }
}

fn ratio(c: &mut Cpu, st: &mut St) -> R<Step> {
    let r = call_full(c, RATIO, &[sx(st.delta), sx(st.bs), 0, 0, 0, 0, 0, 0])?;
    st.aadj = r;
    let cmp = call_full(c, CMPDF2, &[st.aadj, TWO, 0, 0, 0, 0, 0, 0])? as i64;
    if cmp > 0 {
        let prod = call_full(c, MULDF3, &[st.aadj, HALF, 0, 0, 0, 0, 0, 0])?;
        st.aadj = prod;
        st.aadj1 = st.aadj;
        if st.dsign {
            return Ok(Step::Adj);
        }
        return Ok(Step::NegAdj);
    }
    if st.dsign {
        st.aadj = ONE;
        st.aadj1 = st.aadj;
        return Ok(Step::Adj);
    }
    let frac_zero = (st.rv & FRAC_MASK) == 0;
    if !frac_zero {
        if st.rv == 1 {
            return Ok(Step::Undfl);
        }
        st.aadj = ONE;
        st.aadj1 = MINUS_ONE;
        return Ok(Step::Adj);
    }
    let cmp1 = call_full(c, CMPDF2, &[st.aadj, ONE, 0, 0, 0, 0, 0, 0])? as i64;
    if cmp1 < 0 {
        st.aadj = HALF;
        return Ok(Step::NegAdj);
    }
    let prod = call_full(c, MULDF3, &[st.aadj, HALF, 0, 0, 0, 0, 0, 0])?;
    st.aadj = prod;
    Ok(Step::NegAdj)
}

fn negadj(c: &mut Cpu, st: &mut St) -> R<Step> {
    let r = call_full(c, SUBDF3, &[0, st.aadj, 0, 0, 0, 0, 0, 0])?;
    st.aadj1 = r;
    Ok(Step::Adj)
}

fn adj(c: &mut Cpu, st: &mut St) -> R<Step> {
    let hi = ((st.rv as i64) >> 32) as u64;
    let exp_bits = (hi & 0x7ff0_0000) as u32;
    st.adj_y = exp_bits;
    let a3 = st.adj_y as i64;
    let at_top = a3 == 0x7fe0_0000;
    if at_top {
        let rv0 = st.rv;
        let v0 = (hi as u32).wrapping_add(0xfcb0_0000) as i32;
        st.rv = (st.rv & LOW_MASK) | (((v0 as u32) as u64) << 32);
        let ulp = call_full(c, ULP, &[st.rv, 0, 0, 0, 0, 0, 0, 0])?;
        let prod = call_full(c, MULDF3, &[st.aadj1, ulp, 0, 0, 0, 0, 0, 0])?;
        let sum = call_full(c, ADDDF3, &[prod, st.rv, 0, 0, 0, 0, 0, 0])?;
        st.rv = sum;
        let a0h = ((st.rv as i64) >> 32) as u64;
        let v0exp = a0h & 0x7ff0_0000;
        let past = 0x7c9f_ffffu64 < v0exp;
        if !past {
            let v0new = (a0h as u32).wrapping_add(0x0350_0000) as i32;
            st.rv = (st.rv & LOW_MASK) | (((v0new as u32) as u64) << 32);
        } else {
            let was_max = rv0 == BIG;
            st.rv &= LOW_MASK;
            if was_max {
                return Ok(Step::Ovfl);
            }
            st.rv = st.rv | BIG_HIGH | LOW_MASK;
            return Ok(Step::Next);
        }
    } else {
        let high = 0x0340_0000u64 < a3 as u64;
        if !high {
            let cmp = call_full(c, CMPDF2, &[st.aadj, ONE, 0, 0, 0, 0, 0, 0])? as i64;
            if cmp >= 0 {
                let sum = call_full(c, ADDDF3, &[st.aadj, HALF, 0, 0, 0, 0, 0, 0])?;
                let fixed = call_full(c, FIXDFSI, &[sum, 0, 0, 0, 0, 0, 0, 0])?;
                let flt = call_full(c, FLOATSIDF, &[fixed, 0, 0, 0, 0, 0, 0, 0])?;
                st.aadj1 = flt;
                if !st.dsign {
                    let neg = call_full(c, SUBDF3, &[0, st.aadj1, 0, 0, 0, 0, 0, 0])?;
                    st.aadj1 = neg;
                }
            }
        }
        let ulp = call_full(c, ULP, &[st.rv, 0, 0, 0, 0, 0, 0, 0])?;
        let prod = call_full(c, MULDF3, &[st.aadj1, ulp, 0, 0, 0, 0, 0, 0])?;
        let sum = call_full(c, ADDDF3, &[prod, st.rv, 0, 0, 0, 0, 0, 0])?;
        st.rv = sum;
    }
    let v1load = st.adj_y as i64;
    let a0h = ((st.rv as i64) >> 32) as u64;
    let v0 = ((v1load as u64) << 32) >> 32;
    let s2 = a0h & 0x7ff0_0000;
    if v0 != s2 {
        return Ok(Step::Next);
    }
    let fixed64 = call_full(c, FIXDFDI, &[st.aadj, 0, 0, 0, 0, 0, 0, 0])?;
    let flt64 = call_full(c, FLOATDIDF, &[fixed64, 0, 0, 0, 0, 0, 0, 0])?;
    let sub = call_full(c, SUBDF3, &[st.aadj, flt64, 0, 0, 0, 0, 0, 0])?;
    st.aadj = sub;
    if !st.dsign && (st.rv & FRAC_MASK) == 0 {
        let cmp = call_full(c, CMPDF2, &[st.aadj, QUARTER_LO, 0, 0, 0, 0, 0, 0])? as i64;
        if cmp < 0 {
            return Ok(Step::Free);
        }
        return Ok(Step::Next);
    }
    let cmp_lo = call_full(c, CMPDF2, &[st.aadj, HALF_LO, 0, 0, 0, 0, 0, 0])? as i64;
    if cmp_lo < 0 {
        return Ok(Step::Free);
    }
    let cmp_hi = call_full(c, CMPDF2, &[st.aadj, HALF_HI, 0, 0, 0, 0, 0, 0])? as i64;
    if cmp_hi > 0 {
        return Ok(Step::Free);
    }
    Ok(Step::Next)
}

fn next(c: &mut Cpu, st: &mut St) -> R<Step> {
    call_full(c, BFREE, &[st.reent, sx(st.bb), 0, 0, 0, 0, 0, 0])?;
    call_full(c, BFREE, &[st.reent, sx(st.bd), 0, 0, 0, 0, 0, 0])?;
    call_full(c, BFREE, &[st.reent, sx(st.bs), 0, 0, 0, 0, 0, 0])?;
    call_full(c, BFREE, &[st.reent, sx(st.delta), 0, 0, 0, 0, 0, 0])?;
    Ok(Step::LoopTop)
}

fn free(c: &mut Cpu, st: &mut St) -> R<Step> {
    call_full(c, BFREE, &[st.reent, sx(st.bb), 0, 0, 0, 0, 0, 0])?;
    call_full(c, BFREE, &[st.reent, sx(st.bd), 0, 0, 0, 0, 0, 0])?;
    call_full(c, BFREE, &[st.reent, sx(st.bs), 0, 0, 0, 0, 0, 0])?;
    call_full(c, BFREE, &[st.reent, sx(st.bd0), 0, 0, 0, 0, 0, 0])?;
    call_full(c, BFREE, &[st.reent, sx(st.delta), 0, 0, 0, 0, 0, 0])?;
    Ok(Step::Out)
}

fn looptop(c: &mut Cpu, st: &mut St, frame: u32) -> R<Step> {
    let bd0 = st.bd0;
    let k = c.lw(bd0.wrapping_add(4));
    let bd_full = call_full(c, BALLOC, &[st.reent, k, 0, 0, 0, 0, 0, 0])?;
    let bd = bd_full as u32;
    st.bd = bd;
    let wds = c.lw(bd0.wrapping_add(0x10));
    let src = sx(bd0.wrapping_add(0xc));
    let dst = sx(bd.wrapping_add(0xc));
    let len = sx((wds as u32).wrapping_shl(2).wrapping_add(8));
    call_full(c, MEMCPY, &[dst, src, len, 0, 0, 0, 0, 0])?;
    let bb = call_full(
        c,
        D2B,
        &[
            st.reent,
            st.rv,
            sx(frame),
            sx(frame.wrapping_add(D2B_BITS)),
            0,
            0,
            0,
            0,
        ],
    )? as u32;
    st.bb = bb;
    let bs = call_full(c, I2B, &[st.reent, 1, 0, 0, 0, 0, 0, 0])? as u32;
    st.bs = bs;
    let e_neg = st.e < 0;
    let mut bb2: i32;
    let bb5: i32;
    let mut bd2: i32;
    let bd5: i32;
    if !e_neg {
        bb5 = 0;
        bb2 = 0;
        bd5 = st.eint;
        bd2 = st.eint;
    } else {
        bd5 = 0;
        bd2 = 0;
        bb2 = (0u32.wrapping_sub(st.eint as u32)) as i32;
        bb5 = bb2;
    }
    let bbe = c.lw(frame.wrapping_add(D2B_BBE)) as i32;
    if bbe < 0 {
        bd2 = (bd2 as u32).wrapping_sub(bbe as u32) as i32;
    } else {
        bb2 = (bb2 as u32).wrapping_add(bbe as u32) as i32;
    }
    let bbbits = c.lw(frame.wrapping_add(D2B_BITS)) as i32;
    let v0 = (bbe as u32).wrapping_add(bbbits as u32) as i32;
    let a3 = v0.wrapping_sub(1);
    let denormal = (a3 as i64) < -1022;
    let bs2 = bb2;
    let s3: i32 = if denormal {
        (bbe as u32).wrapping_add(0x433) as i32
    } else {
        0x36u32.wrapping_sub(bbbits as u32) as i32
    };
    let a3 = (bd2 as u32).wrapping_add(s3 as u32) as i32;
    let s2 = (bb2 as u32).wrapping_add(s3 as u32) as i32;
    let mut bd2v = a3;
    let mut bb2v = s2;
    let mut minv = a3;
    if (s2 as i64) < (a3 as i64) {
        minv = s2;
    }
    if (bs2 as i64) < (minv as i64) {
        minv = bs2;
    }
    let mut bs2v = bs2;
    if (minv as i64) > 0 {
        bs2v = (bs2v as u32).wrapping_sub(minv as u32) as i32;
        bb2v = (bb2v as u32).wrapping_sub(minv as u32) as i32;
        bd2v = (bd2v as u32).wrapping_sub(minv as u32) as i32;
    }
    if (bb5 as i64) > 0 {
        let new_bs_full = call_full(
            c,
            POW5MULT,
            &[st.reent, sx(st.bs), sx(bb5 as u32), 0, 0, 0, 0, 0],
        )?;
        st.bs = new_bs_full as u32;
        let old_bb = st.bb;
        let prod_full = call_full(
            c,
            MULTIPLY,
            &[st.reent, new_bs_full, sx(old_bb), 0, 0, 0, 0, 0],
        )?;
        st.bb = prod_full as u32;
        call_full(c, BFREE, &[st.reent, sx(old_bb), 0, 0, 0, 0, 0, 0])?;
    }
    if (bb2v as i64) > 0 {
        let new_bb = call_full(
            c,
            LSHIFT,
            &[st.reent, sx(st.bb), sx(bb2v as u32), 0, 0, 0, 0, 0],
        )? as u32;
        st.bb = new_bb;
    }
    if (bd5 as i64) > 0 {
        let new_bd = call_full(
            c,
            POW5MULT,
            &[st.reent, sx(st.bd), sx(bd5 as u32), 0, 0, 0, 0, 0],
        )? as u32;
        st.bd = new_bd;
    }
    if (bd2v as i64) > 0 {
        let new_bd = call_full(
            c,
            LSHIFT,
            &[st.reent, sx(st.bd), sx(bd2v as u32), 0, 0, 0, 0, 0],
        )? as u32;
        st.bd = new_bd;
    }
    if (bs2v as i64) > 0 {
        let new_bs = call_full(
            c,
            LSHIFT,
            &[st.reent, sx(st.bs), sx(bs2v as u32), 0, 0, 0, 0, 0],
        )? as u32;
        st.bs = new_bs;
    }
    let delta_full = call_full(c, MDIFF, &[st.reent, sx(st.bb), sx(st.bd), 0, 0, 0, 0, 0])?;
    let delta = delta_full as u32;
    st.delta = delta;
    let delta_sign = c.lw(delta.wrapping_add(0xc)) as i32;
    c.sw(delta.wrapping_add(0xc), 0);
    let cmp = call_full(c, MCMP, &[delta_full, sx(st.bs), 0, 0, 0, 0, 0, 0])?;
    st.dsign = delta_sign != 0;
    if (cmp as i64) >= 0 {
        st.cmp_res = cmp;
        return Ok(Step::Cmp);
    }
    if st.dsign {
        return Ok(Step::Free);
    }
    if (st.rv & FRAC_MASK) == 0 {
        return Ok(Step::Lshift1);
    }
    Ok(Step::Free)
}

fn finish_out(c: &mut Cpu, st: &St) -> R<u64> {
    if st.se != 0 {
        c.sw(st.se, st.s as u64);
    }
    let rv = if st.sign {
        call_full(c, SUBDF3, &[0, st.rv, 0, 0, 0, 0, 0, 0])?
    } else {
        st.rv
    };
    let sp = c.g[SP][0] as u32;
    c.g[SP][0] = sx(sp.wrapping_add(FRAME));
    Ok(rv)
}

/// `double _strtod_r(struct _reent* ptr, const char* s00, char** se)` (0x004198d8).
pub fn strtod_r(c: &mut Cpu, reent: u64, s00: u32, se: u32) -> R<u64> {
    let sp = c.g[SP][0] as u32;
    let frame = sp.wrapping_sub(FRAME);
    c.g[SP][0] = sx(frame);
    let parsed = parse(c, s00);
    let mut st = St {
        reent,
        ptr: reent as u32,
        se,
        ..St::default()
    };
    let mut step = match parsed {
        Parsed::Out { sign, end } => {
            st.sign = sign;
            st.s = end;
            Step::Out
        }
        Parsed::Number {
            sign,
            end,
            s0,
            y,
            z,
            nd,
            nd0,
            nf,
            e,
        } => {
            st.sign = sign;
            st.s = end;
            st.s0_pos = s0;
            st.y = y;
            st.z = z;
            st.nd = nd;
            st.nd0 = nd0;
            st.nf = nf;
            st.e = e;
            Step::Convert
        }
    };
    loop {
        step = match step {
            Step::Convert => convert(c, &mut st)?,
            Step::Scale(diff) => scale(c, &mut st, diff)?,
            Step::Ovfl => ovfl(c, &mut st)?,
            Step::BigPow => bigpow(c, &mut st)?,
            Step::BigLoop => bigloop(c, &mut st)?,
            Step::BigLast => biglast(c, &mut st)?,
            Step::Neg => neg(c, &mut st)?,
            Step::TinyLoop => tinyloop(c, &mut st)?,
            Step::TinyLast => tinylast(c, &mut st)?,
            Step::Undfl => undfl(c, &mut st)?,
            Step::UlpAdd => ulpadd(c, &mut st)?,
            Step::BigComp => bigcomp(c, &mut st)?,
            Step::Lshift1 => lshift1(c, &mut st)?,
            Step::Cmp => cmp_step(c, &mut st)?,
            Step::RoundDown => rounddown(c, &mut st)?,
            Step::Odd => odd(c, &mut st)?,
            Step::Ratio => ratio(c, &mut st)?,
            Step::NegAdj => negadj(c, &mut st)?,
            Step::Adj => adj(c, &mut st)?,
            Step::Next => next(c, &mut st)?,
            Step::LoopTop => looptop(c, &mut st, frame)?,
            Step::Free => free(c, &mut st)?,
            Step::Out => return finish_out(c, &st),
        };
    }
}

fn a_strtod_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = strtod_r(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(ENTRY, a_strtod_r, "_strtod_r")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::elf_image;
    use crate::difftest::fakes;
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_316fb8_3`).
    const GATE: u32 = DATA + 0x4670;
    const MAGIC: u32 = 0x5e31_0025;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX + 0x00;
    const RESULT_PC: u32 = FX + 0x08;
    const ENDPTR: u32 = FX + 0x40;
    const REENT: u32 = FX + 0x80;
    const FREELIST: u32 = FX + 0x100;
    const BIGINTS: u32 = FX + 0x2000;
    const TEXT: u32 = FX + 0x2_0000;

    /// The `_reent` (errno at 0, the bigint freelist pointer at 0x4c), its freelist array
    /// (16 heads) and the pool of free bigints.
    fn put_bigints(c: &mut Cpu) {
        c.bus.write32(REENT + 0x4c, FREELIST);
        let mut at = BIGINTS;
        for k in 0..=8u32 {
            let size = (0x14 + (4u32 << k) + 0xf) & !0xf;
            let mut head = 0;
            for _ in 0..40 {
                c.bus.write32(at, head);
                c.bus.write32(at + 4, k);
                c.bus.write32(at + 8, 1 << k);
                head = at;
                at += size;
            }
            c.bus.write32(FREELIST + 4 * k, head);
        }
    }

    /// Texts that reach the special paths: nothing to read, blanks and signs, zeros, fractions,
    /// exponents (clamped, without digits), the exact fast cases, the scale loops, overflow,
    /// underflow, denormals, halfway cases and the top of the range.
    const FIXED: &[&[u8]] = &[
        b"",
        b"   ",
        b"+",
        b"-",
        b" \t\n\x0b\x0c\r-12.5e3x",
        b"0",
        b"000",
        b"0.000",
        b"-0.0e5",
        b".",
        b".e5",
        b"e5",
        b"1e",
        b"1e+",
        b"1e-x",
        b"0e5",
        b"00e-7",
        b"abc",
        b"\xc39",
        b"7\xc3",
        b"123456789012345678901234567890",
        b"0.000000000000000000001234567890123456789",
        b"1e22",
        b"1e23",
        b"12345e30",
        b"1e30",
        b"1e40",
        b"1e-22",
        b"1e-23",
        b"1e-30",
        b"1e-400",
        b"1e400",
        b"4.9e-324",
        b"2.4703282292062327e-324",
        b"2.4703282292062328e-324",
        b"2.2250738585072011e-308",
        b"2.2250738585072014e-308",
        b"1.7976931348623157e308",
        b"1.7976931348623158e308",
        b"1.797693134862316e308",
        b"8.98846567431158e307",
        b"9007199254740993",
        b"9007199254740992.5",
        b"0.1",
        b"3.14159265358979323846264338327950288",
        b"1e0000000000000000005",
        b"1e123456789",
        b"1e-123456789",
        b"123456789e-300",
        b"1.0000000000000002",
        b"0.5e-323",
        b"123.456e-5",
        b"000123",
        b"-.5",
        b"0.0000001",
        b"4294967295",
        b"4294967296.5",
        b"18446744073709551615",
        b"99999999999999999999e10",
        b"5e-324",
        b"1.5e-320",
        b"7.2057594037927933e16",
        b"6.631236846766476e-316",
        b"3.237883913302901e-308",
        b"1e308",
        b"1e309",
        b"1e-307",
        b"1e-308",
        b"1e-320",
        b"0x1p3",
    ];

    fn text_for(seed: u32, r: &mut Rng) -> Vec<u8> {
        if let Some(t) = FIXED.get(seed as usize) {
            return t.to_vec();
        }
        let mut t = Vec::new();
        let digit = |r: &mut Rng| b'0' + (r.next_u32() % 10) as u8;
        for _ in 0..r.next_u32() % 3 {
            t.push(b" \t\n\x0b\x0c\r"[(r.next_u32() % 6) as usize]);
        }
        match r.next_u32() % 4 {
            0 => t.push(b'-'),
            1 => t.push(b'+'),
            _ => {}
        }
        if r.next_u32() % 3 == 0 {
            for _ in 0..1 + r.next_u32() % 3 {
                t.push(b'0');
            }
        }
        for _ in 0..r.next_u32() % 24 {
            t.push(digit(r));
        }
        if r.next_u32() % 2 == 0 {
            t.push(b'.');
            if r.next_u32() % 3 == 0 {
                for _ in 0..1 + r.next_u32() % 5 {
                    t.push(b'0');
                }
            }
            for _ in 0..r.next_u32() % 20 {
                let d = if r.next_u32() % 4 == 0 {
                    b'0'
                } else {
                    digit(r)
                };
                t.push(d);
            }
        }
        if r.next_u32() % 4 != 0 {
            t.push(if r.next_u32() % 2 == 0 { b'e' } else { b'E' });
            match r.next_u32() % 3 {
                0 => t.push(b'-'),
                1 => t.push(b'+'),
                _ => {}
            }
            if r.next_u32() % 5 == 0 {
                t.push(b'0');
            }
            let e = match r.next_u32() % 4 {
                0 => r.next_u32() % 25,
                1 => 20 + r.next_u32() % 40,
                2 => 280 + r.next_u32() % 60,
                _ => r.next_u32() % 400,
            };
            if r.next_u32() % 16 != 0 {
                t.extend_from_slice(e.to_string().as_bytes());
            }
        }
        if r.next_u32() % 3 == 0 {
            t.push(b"x.e+-9 "[(r.next_u32() % 7) as usize]);
        }
        t
    }

    /// The game image, the reent with its bigint pool, the text, the arguments.
    fn prepare(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        elf_image(c);
        put_bigints(c);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(REENT, 0);
        c.bus.write32(ENDPTR, 0xdead_beef);
        let text = text_for(seed, &mut r);
        for (i, &b) in text.iter().enumerate() {
            c.bus.write8(TEXT + i as u32, b);
        }
        c.bus.write8(TEXT + text.len() as u32, 0);
        for j in 1..8u32 {
            c.bus.write8(TEXT + text.len() as u32 + j, 0);
        }
        c.g[A0][0] = sx(REENT);
        c.g[A1][0] = sx(TEXT);
        c.g[A2][0] = if seed % 5 == 4 { 0 } else { sx(ENDPTR) };
    }

    fn wrapped(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    fn old_strtod_r(c: &mut Cpu) {
        wrapped(c, ssx3_ee::s15::f_004198d8__generated);
    }

    fn new_strtod_r(c: &mut Cpu) {
        wrapped(c, a_strtod_r);
    }

    /// Branches reached by the fixed corpus and the random number texts above:
    /// blank/sign/NUL/other and sign-alone; leading zeros and the all-zeros stop; digits
    /// into y then z (beyond 16 ignored); point with/without integer digits, fraction zeros
    /// (FRACZ/FRACNZ), fraction digits into y then z, pending-zero FRACMUL loop and trailing
    /// zeros, fraction end; missing exponent, exponent sign (+, -, none), exponent leading zeros
    /// and long/clamped/negative exponents, exponent without digits and exponent on zero;
    /// no-number ends (start pointer vs after zeros); the fast convert (y/z, negative y,
    /// k < 10, z negative/unsigned), exact small negative/positive scale, the multi-tens
    /// positive path, nd >= 16 and e out of range; both bigtens and tinytens loops and their
    /// last-factor paths (near max, reweight, overflow/underflow), denormal shift path; the
    /// bigint correction loop: mdiff/cmp above/equal/below, delta sign, power-of-two
    /// LSHIFT1 + round down, odd/halfway rounding up and down, ULPADD, ratio (all sign and
    /// smallness arms), adjustment top-of-range rebias/overflow/next, low-range integer
    /// rounding, aadj integer subtraction and quarter/half convergence checks; free paths with
    /// and without bigints. Not reached: event back-edge delivery (native code charges no
    /// cycles, so no event is due in the 60 Hz boundary fixture).
    #[test]
    fn strtod_r_boundary() {
        fakes::boundary(old_strtod_r, new_strtod_r, 256, &|c, seed| {
            prepare(c, seed);
        });
    }
}
