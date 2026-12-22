//! `src/seg/seg_2fe810.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0040_ec58, kernel_rem_pio2f, "__kernel_rem_pio2f"),
    (0x0040_3470, libmpeg_errorf, "libmpeg_Errorf"),
    (0x0040_6318, libmpeg_decode_slice, "libmpeg_DecodeSlice"),
    (0x0040_8df0, oc1123_ipu_csc_dma, "libmpeg_IpuCscDma"),
    (0x0040_7520, libmpeg_get_header, "libmpeg_GetHeader"),
];

// ---------------------------------------------------------------------------
// __ieee754_rem_pio2f (0x40e878)

#[cfg(test)]
pub(crate) const REM_PIO2F_TWO_OVER_PI: u32 = 0x0049_9228;

/// `f = bits` through AT (`lui/ori at; mtc1 at, f`).
#[inline]
pub(crate) fn rem_pio2f_const(c: &mut Cpu, f: usize, bits: u32) {
    c.g[AT][0] = sx(bits);
    c.f[f] = bits;
}

pub(crate) mod callee {
    use super::*;

    /// `float scalbnf(float x, int n)`.
    pub(crate) const SCALBNF: Callee = Callee {
        addr: 0x0040_f9f8,
        f: ee::s15::scalbnf,
    };

    /// `float floorf(float x)`.
    pub(crate) const FLOORF: Callee = Callee {
        addr: 0x0040_f8e8,
        f: ee::s15::floorf,
    };
}

pub(crate) mod kernel_rem_pio2f_reg {
    use ssx3_ee_rt::cpu::reg::*;

    /// `jz`: the number of 8-bit chunks in use.
    pub(crate) const JZ: usize = S0;

    /// `jx = nx - 1`; from the chop on, the result `n & 7`.
    pub(crate) const JX: usize = S1;

    /// `q0`: the binary exponent of the lowest chunk.
    pub(crate) const Q0: usize = S2;

    /// `n`: the integer part of x * 2/pi.
    pub(crate) const N: usize = S3;

    /// `jk = init_jk[prec]` (also used as `jp`).
    pub(crate) const JK: usize = S4;

    /// `&q[0]`.
    pub(crate) const QS: usize = S5;

    /// `jv`: the first `ipio2` chunk needed.
    pub(crate) const JV: usize = S6;

    /// `y`.
    pub(crate) const Y: usize = S7;

    /// `4 * jz` as of the last distill.
    pub(crate) const JZ4: usize = FP;

    /// FPU f20: `z`.
    pub(crate) const Z: usize = 20;

    /// FPU f2: `fw`, the running sum.
    pub(crate) const FW: usize = 2;
}

pub(crate) mod kernel_rem_pio2f_slot {

    pub(crate) const SIZE: u32 = 0x210;

    /// `int iq[20]`: the fraction of x * 2/pi in 8-bit chunks, lowest first.
    pub(crate) const IQ: u32 = 0x00;

    /// `float f[20]`: the `ipio2` chunks the products use, as floats.
    pub(crate) const F: u32 = 0x50;

    /// `float fq[20]`: the `PIo2[] * q[]` sums.
    pub(crate) const FQ: u32 = 0xa0;

    /// `float q[20]`: the `x[] * f[]` sums, later the scaled chunks.
    pub(crate) const Q: u32 = 0xf0;

    /// The arguments x, prec and ipio2.
    pub(crate) const X: u32 = 0x140;

    pub(crate) const PREC: u32 = 0x144;

    pub(crate) const IPIO2: u32 = 0x148;

    /// `ih`: 0, 1 (q > 0.5 by the chunk bits) or 2 (by z >= 0.5).
    pub(crate) const IH: u32 = 0x14c;

    /// `prec < 3`, for the final switch.
    pub(crate) const PREC_BELOW_3: u32 = 0x150;

    /// `jk < 0` (no q terms and empty PIo2 sums).
    pub(crate) const JK_NEGATIVE: u32 = 0x154;

    pub(crate) const RA: u32 = 0x1f0;

    pub(crate) const F20: u32 = 0x200;
}

pub(crate) mod kernel_rem_pio2f_head {

    /// The `f[]` fill.
    pub(crate) const FILL_F: u32 = 0x0040_ed08;

    /// The first `q[i]` terms, i = 0..=jk, and their x * f products.
    pub(crate) const Q_TERM: u32 = 0x0040_ed78;

    pub(crate) const Q_DOT: u32 = 0x0040_ed98;

    /// `recompute:`.
    pub(crate) const RECOMPUTE: u32 = 0x0040_edf4;

    /// q[] into iq[] (most significant last).
    pub(crate) const DISTILL: u32 = 0x0040_ee28;

    /// 1 - q, chunk by chunk with the borrow.
    pub(crate) const CARRY: u32 = 0x0040_ef58;

    /// `j |= iq[i]` for i = jz-1 down to jk.
    pub(crate) const ZERO_SCAN: u32 = 0x0040_f028;

    /// `for (k = 1; iq[jk - k] == 0; k++)`.
    pub(crate) const K_SCAN: u32 = 0x0040_f068;

    /// The k extra terms and their products.
    pub(crate) const NEW_TERM: u32 = 0x0040_f0b0;

    pub(crate) const NEW_DOT: u32 = 0x0040_f0f0;

    /// Dropping zero chunks at the top.
    pub(crate) const CHOP: u32 = 0x0040_f180;

    /// `q[i] = fw * iq[i]`.
    pub(crate) const SCALE: u32 = 0x0040_f260;

    /// The `fq[jz - i]` sums and their PIo2 * q products.
    pub(crate) const FQ_TERM: u32 = 0x0040_f298;

    pub(crate) const FQ_DOT: u32 = 0x0040_f2c0;

    /// prec 0: the sum of fq[].
    pub(crate) const SUM0: u32 = 0x0040_f378;

    /// prec 1 and 2: the sum of fq[], then fq[1..=jz] onto fq[0] - sum.
    pub(crate) const SUM12: u32 = 0x0040_f3c8;

    pub(crate) const SUM12_TAIL: u32 = 0x0040_f418;

    /// prec 3: the two renormalising passes and the sum of fq[2..].
    pub(crate) const FOLD3_PASS1: u32 = 0x0040_f468;

    pub(crate) const FOLD3_PASS2: u32 = 0x0040_f4b8;

    pub(crate) const SUM3: u32 = 0x0040_f510;
}

// ---------------------------------------------------------------------------
// __kernel_rem_pio2f (0x40ec58)

/// `init_jk[] = {4, 7, 9}` (0x4995e8), the number of terms per precision;
/// `init_jk[3]` reads the zero word after it.
pub(crate) const KERNEL_REM_PIO2F_INIT_JK: u32 = 0x0049_95e8;

/// `PIo2[]` (0x4995f8): pi/2 in 8-bit pieces. The loop addresses it as
/// `lui t3, 0x4a` minus 0x6a08 and keeps the upper half in t3.
pub(crate) const KERNEL_REM_PIO2F_PIO2: u32 = 0x0049_95f8;

pub(crate) const KERNEL_REM_PIO2F_PIO2_HI: u32 = 0x004a_0000;

/// The float literals, built with `lui at` (`two8`, `twon8`, 0.125, 8,
/// 0.5, 1).
pub(crate) const KERNEL_REM_PIO2F_TWO8: u32 = 0x4380_0000;

pub(crate) const KERNEL_REM_PIO2F_TWON8: u32 = 0x3b80_0000;

pub(crate) const KERNEL_REM_PIO2F_EIGHTH: u32 = 0x3e00_0000;

pub(crate) const KERNEL_REM_PIO2F_EIGHT: u32 = 0x4100_0000;

pub(crate) const KERNEL_REM_PIO2F_HALF: u32 = 0x3f00_0000;

pub(crate) const KERNEL_REM_PIO2F_ONE: u32 = 0x3f80_0000;

/// The callee-saved GPRs and their `sd` slots.
pub(crate) const KERNEL_REM_PIO2F_SAVED: [(usize, u32); 9] = [
    (S0, 0x160),
    (S1, 0x170),
    (S2, 0x180),
    (S3, 0x190),
    (S4, 0x1a0),
    (S5, 0x1b0),
    (S6, 0x1c0),
    (S7, 0x1d0),
    (FP, 0x1e0),
];

/// `sp + off` in the frame.
#[inline]
pub(crate) fn kernel_rem_pio2f_at(c: &Cpu, off: u32) -> u32 {
    sp(c).wrapping_add(off)
}

/// `(char *) iq + byte_off`.
#[inline]
pub(crate) fn kernel_rem_pio2f_iq(c: &Cpu, byte_off: u32) -> u32 {
    kernel_rem_pio2f_at(c, kernel_rem_pio2f_slot::IQ).wrapping_add(byte_off)
}

/// A back-edge event check at `head`.
#[inline]
pub(crate) fn kernel_rem_pio2f_back_edge(c: &mut Cpu, head: u32) {
    if event_due(c) {
        deliver_event_here(c, head);
    }
}

/// `int __kernel_rem_pio2f(float *x, float *y, int e0, int nx, int prec,
/// const __int32_t *ipio2)` (0x40ec58): fdlibm's reduction of a huge float
/// by pi/2. x[0..nx] are the argument's 8-bit pieces (x[0] * 2^e0 the
/// leading one); the product with the 2/pi chunks in `ipio2` is distilled
/// into 8-bit chunks
/// (adding terms while the fraction comes out all zero), the fraction is
/// multiplied by pi/2 and folded into y[] (one float for prec 0, two for 1
/// and 2, three for 3; nothing for others). Returns n & 7, the quadrant.
pub fn kernel_rem_pio2f(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    guest(c, |c| {
        kernel_rem_pio2f_setup(c);
        kernel_rem_pio2f_fill_f(c);
        kernel_rem_pio2f_first_terms(c);
        c.cycles += 1;
        c.g[JZ][0] = c.g[JK][0];
        loop {
            kernel_rem_pio2f_distill(c);
            kernel_rem_pio2f_take_n(c)?;
            kernel_rem_pio2f_round_up(c)?;
            if !kernel_rem_pio2f_add_terms(c) {
                break;
            }
            kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::RECOMPUTE);
        }
        kernel_rem_pio2f_chop(c)?;
        kernel_rem_pio2f_scale(c)?;
        kernel_rem_pio2f_pio2_sums(c);
        kernel_rem_pio2f_fold(c);
        kernel_rem_pio2f_epilogue(c);
        Ok(())
    })
}

/// The prologue, the argument spills and `jv`, `q0`, `jx`, `jk`. Leaves
/// a1 = j = jv - jx, a2 = i = 0, a3 = m = jx + jk.
pub(crate) fn kernel_rem_pio2f_setup(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    use kernel_rem_pio2f_slot as slot;
    c.cycles += 37;
    c.g[SP][0] = sx(sp(c).wrapping_sub(slot::SIZE));
    for (reg, off) in KERNEL_REM_PIO2F_SAVED {
        let at = kernel_rem_pio2f_at(c, off);
        c.sd(at, c.g[reg][0]);
    }
    c.sd(kernel_rem_pio2f_at(c, slot::RA), c.g[RA][0]);
    c.swc1(Z, kernel_rem_pio2f_at(c, slot::F20));
    c.sw(kernel_rem_pio2f_at(c, slot::PREC), c.g[T0][0]);
    // jv = (e0 - 3) / 8 rounded toward zero ((e0 + 4) >> 3 below zero),
    // at least 0.
    c.g[T4][0] = sx(r32(c, A2).wrapping_sub(3));
    c.g[T3][0] = u64::MAX;
    c.g[V0][0] = sx(r32(c, A2).wrapping_add(4));
    c.g[T2][0] = ((c.g[T3][0] as i64) < (c.g[T4][0] as i64)) as u64;
    if c.g[T2][0] != 0 {
        c.g[V0][0] = c.g[T4][0];
    }
    c.g[JV][0] = sx((r32(c, V0) as i32 >> 3) as u32);
    c.g[T3][0] = ((c.g[T3][0] as i64) < (c.g[JV][0] as i64)) as u64;
    if c.g[T3][0] == 0 {
        c.g[JV][0] = 0;
    }
    // &init_jk[prec]
    c.g[V1][0] = sx(KERNEL_REM_PIO2F_INIT_JK);
    c.g[V0][0] = sx(r32(c, T0) << 2);
    c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
    // q0 = e0 - 8 * (jv + 1)
    c.g[V1][0] = sx(r32(c, JV).wrapping_add(1));
    c.g[V1][0] = sx(r32(c, V1) << 3);
    c.g[JX][0] = sx(r32(c, A3).wrapping_sub(1));
    c.g[Q0][0] = sx(r32(c, A2).wrapping_sub(r32(c, V1)));
    c.g[Y][0] = c.g[A1][0];
    c.g[A1][0] = sx(r32(c, JV).wrapping_sub(r32(c, JX)));
    c.g[A2][0] = 0;
    c.g[JK][0] = c.lw(r32(c, V0));
    c.sw(kernel_rem_pio2f_at(c, slot::X), c.g[A0][0]);
    c.g[A3][0] = sx(r32(c, JX).wrapping_add(r32(c, JK)));
    c.sw(kernel_rem_pio2f_at(c, slot::IPIO2), c.g[T1][0]);
}

/// `f[i] = j < 0 ? 0 : (float) ipio2[j]` for i = 0..=m (j = jv - jx + i),
/// and the `jk < 0` / `prec < 3` flags. Leaves t0 = (jk < 0).
pub(crate) fn kernel_rem_pio2f_fill_f(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    use kernel_rem_pio2f_slot as slot;
    if (c.g[A3][0] as i64) < 0 {
        // m < 0: nothing to fill.
        c.cycles += 7;
        c.g[A2][0] = c.lw(kernel_rem_pio2f_at(c, slot::PREC));
        c.g[A1][0] = ((c.g[JK][0] as i64) < 0) as u64;
        c.sw(kernel_rem_pio2f_at(c, slot::JK_NEGATIVE), c.g[A1][0]);
        c.g[QS][0] = sx(kernel_rem_pio2f_at(c, slot::Q));
        c.g[A2][0] = ((c.g[A2][0] as i64) < 3) as u64;
        c.sw(kernel_rem_pio2f_at(c, slot::PREC_BELOW_3), c.g[A2][0]);
        c.g[T0][0] = c.lw(kernel_rem_pio2f_at(c, slot::JK_NEGATIVE));
        return;
    }
    c.cycles += 7;
    c.g[V0][0] = ((c.g[JK][0] as i64) < 0) as u64;
    c.g[V1][0] = ((c.g[T0][0] as i64) < 3) as u64;
    c.sw(kernel_rem_pio2f_at(c, slot::JK_NEGATIVE), c.g[V0][0]);
    c.g[T1][0] = sx(kernel_rem_pio2f_at(c, slot::F));
    c.sw(kernel_rem_pio2f_at(c, slot::PREC_BELOW_3), c.g[V1][0]);
    c.g[QS][0] = sx(kernel_rem_pio2f_at(c, slot::Q));
    loop {
        c.cycles += 3;
        c.g[V0][0] = sx(r32(c, A2) << 2);
        c.g[V1][0] = sx(r32(c, T1).wrapping_add(r32(c, V0))); // &f[i]
        if (c.g[A1][0] as i64) < 0 {
            c.cycles += 1;
            c.sw(r32(c, V1), 0);
        } else {
            c.cycles += 7;
            c.g[A0][0] = c.lw(kernel_rem_pio2f_at(c, slot::IPIO2));
            c.g[V0][0] = sx(r32(c, A1) << 2);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
            c.lwc1(0, r32(c, V0));
            c.cvt_s_w(0, 0);
            c.swc1(0, r32(c, V1));
        }
        c.cycles += 4;
        c.g[A2][0] = sx(r32(c, A2).wrapping_add(1));
        c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[A2][0] as i64)) as u64;
        c.g[A1][0] = sx(r32(c, A1).wrapping_add(1));
        if c.g[V0][0] != 0 {
            break;
        }
        kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::FILL_F);
    }
    c.cycles += 2;
    c.g[T0][0] = c.lw(kernel_rem_pio2f_at(c, slot::JK_NEGATIVE));
}

/// `fw = sum of x[j] * f[base - j]` for j = 0..=jx onto f2, with a1 = j,
/// `base` in register `index`, t1 = f, a3 = 4 * i; leaves v1 = &q[i].
pub(crate) fn kernel_rem_pio2f_dot(c: &mut Cpu, index: usize, head: u32) {
    use kernel_rem_pio2f_reg::*;
    loop {
        c.cycles += 13;
        c.g[V0][0] = sx(r32(c, index).wrapping_sub(r32(c, A1)));
        c.g[A2][0] = c.lw(kernel_rem_pio2f_at(c, kernel_rem_pio2f_slot::X));
        c.g[V1][0] = sx(r32(c, A1) << 2);
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[V0][0] = sx(r32(c, T1).wrapping_add(r32(c, V0)));
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, A2)));
        c.lwc1(1, r32(c, V0)); // f[base - j]
        c.g[A1][0] = sx(r32(c, A1).wrapping_add(1));
        c.lwc1(0, r32(c, V1)); // x[j]
        c.g[V0][0] = ((c.g[JX][0] as i64) < (c.g[A1][0] as i64)) as u64;
        c.mul_s(0, 0, 1);
        c.add_s(FW, FW, 0);
        if c.g[V0][0] != 0 {
            break;
        }
        kernel_rem_pio2f_back_edge(c, head);
    }
    c.cycles += 2;
    c.g[V1][0] = sx(r32(c, QS).wrapping_add(r32(c, A3)));
}

/// jx < 0: no products; t0 = i + 1, v1 = &q[i].
pub(crate) fn kernel_rem_pio2f_no_products(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    c.cycles += 3;
    c.g[T0][0] = sx(r32(c, A2).wrapping_add(1));
    c.g[A3][0] = sx(r32(c, A2) << 2);
    c.g[V1][0] = sx(r32(c, QS).wrapping_add(r32(c, A3)));
}

/// `q[i] = fw` and i = t0; true once i passes the register `last`.
pub(crate) fn kernel_rem_pio2f_store_term(c: &mut Cpu, last: usize) -> bool {
    use kernel_rem_pio2f_reg::*;
    c.cycles += 4;
    c.g[A2][0] = c.g[T0][0];
    c.g[V0][0] = ((c.g[last][0] as i64) < (c.g[A2][0] as i64)) as u64;
    c.swc1(FW, r32(c, V1));
    c.g[V0][0] != 0
}

/// `q[i] = sum of x[j] * f[jx + i - j]` for i = 0..=jk (none when jk < 0,
/// t0 set).
pub(crate) fn kernel_rem_pio2f_first_terms(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    c.cycles += 2;
    c.g[A2][0] = 0;
    if c.g[T0][0] != 0 {
        return;
    }
    c.cycles += 2;
    c.g[T3][0] = ((c.g[JX][0] as i64) < 0) as u64;
    loop {
        c.cycles += 3;
        c.mtc1(ZERO, FW);
        c.g[A1][0] = 0;
        if c.g[T3][0] != 0 {
            kernel_rem_pio2f_no_products(c);
        } else {
            c.cycles += 5;
            c.g[A0][0] = sx(r32(c, JX).wrapping_add(r32(c, A2)));
            c.g[A3][0] = sx(r32(c, A2) << 2);
            c.g[T1][0] = sx(kernel_rem_pio2f_at(c, kernel_rem_pio2f_slot::F));
            c.g[T0][0] = sx(r32(c, A2).wrapping_add(1));
            kernel_rem_pio2f_dot(c, A0, kernel_rem_pio2f_head::Q_DOT);
        }
        if kernel_rem_pio2f_store_term(c, JK) {
            break;
        }
        kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::Q_TERM);
    }
}

/// Distil q[0..=jz] into iq[]: from the top term down, `fw = (int)(z /
/// 256)`, `iq[i] = (int)(z - 256 * fw)`, `z = q[j - 1] + fw`. z ends as
/// the integer part (q[0] plus the carry).
pub(crate) fn kernel_rem_pio2f_distill(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    c.cycles += 5;
    c.g[JZ4][0] = sx(r32(c, JZ) << 2);
    c.g[A1][0] = c.g[JZ][0];
    c.g[V0][0] = sx(r32(c, QS).wrapping_add(r32(c, JZ4)));
    c.lwc1(Z, r32(c, V0)); // z = q[jz]
    if (c.g[JZ][0] as i64) <= 0 {
        return;
    }
    c.cycles += 8;
    c.g[V0][0] = sx(r32(c, JZ4).wrapping_sub(4));
    rem_pio2f_const(c, 4, KERNEL_REM_PIO2F_TWON8);
    rem_pio2f_const(c, 3, KERNEL_REM_PIO2F_TWO8);
    c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, QS))); // &q[jz - 1]
    c.g[V1][0] = c.g[SP][0]; // &iq[0]
    loop {
        c.cycles += 15;
        c.mul_s(0, Z, 4);
        c.lwc1(1, r32(c, A0));
        c.g[A0][0] = sx(r32(c, A0).wrapping_sub(4));
        c.g[A1][0] = sx(r32(c, A1).wrapping_sub(1));
        c.cvt_w_s(2, 0);
        c.mfc1(V0, 2);
        c.mtc1(V0, 2);
        c.cvt_s_w(FW, 2);
        c.mul_s(0, FW, 3);
        c.sub_s(0, Z, 0);
        c.add_s(Z, 1, FW);
        c.cvt_w_s(1, 0);
        c.swc1(1, r32(c, V1));
        let more = (c.g[A1][0] as i64) > 0;
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(4));
        if !more {
            break;
        }
        kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::DISTILL);
    }
}

/// `z = scalbnf(z, q0)`, `z -= 8 * floorf(z / 8)`, `n = (int) z`, `z -= n`,
/// then `ih`: from the chunk below the point when q0 >= 0 (moving its bits
/// above the point into n when q0 > 0), else 2 when z >= 0.5.
pub(crate) fn kernel_rem_pio2f_take_n(c: &mut Cpu) -> crate::call::Flow {
    use kernel_rem_pio2f_reg::*;
    let ih_at = kernel_rem_pio2f_at(c, kernel_rem_pio2f_slot::IH);
    c.cycles += 19;
    c.mov_s(12, Z);
    c.g[A0][0] = c.g[Q0][0];
    callee::SCALBNF.call(c, 0x0040_ee70)?;
    rem_pio2f_const(c, 12, KERNEL_REM_PIO2F_EIGHTH);
    c.mov_s(Z, 0);
    c.sw(ih_at, 0);
    c.mul_s(12, Z, 12);
    callee::FLOORF.call(c, 0x0040_ee88)?;
    rem_pio2f_const(c, 1, KERNEL_REM_PIO2F_EIGHT);
    c.mul_s(0, 0, 1);
    c.sub_s(Z, Z, 0);
    c.cvt_w_s(0, Z);
    c.mfc1(N, 0);
    c.mtc1(N, 0);
    c.cvt_s_w(0, 0);
    let q0 = c.g[Q0][0] as i64;
    c.sub_s(Z, Z, 0);
    if q0 > 0 {
        // i = iq[jz-1] >> (8 - q0); n += i; iq[jz-1] -= i << (8 - q0);
        // ih = iq[jz-1] >> (7 - q0).
        c.cycles += 16;
        c.g[V0][0] = sx(r32(c, JZ).wrapping_sub(1));
        c.g[V1][0] = 8;
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[V1][0] = sx(r32(c, V1).wrapping_sub(r32(c, Q0)));
        c.g[A1][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0))); // &iq[jz - 1]
        c.g[A0][0] = 7;
        c.g[V0][0] = c.lw(r32(c, A1));
        c.g[A0][0] = sx(r32(c, A0).wrapping_sub(r32(c, Q0)));
        c.g[A2][0] = sx((r32(c, V0) as i32 >> (r32(c, V1) & 31)) as u32);
        c.g[V1][0] = sx(r32(c, A2) << (r32(c, V1) & 31));
        c.g[N][0] = sx(r32(c, N).wrapping_add(r32(c, A2)));
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(r32(c, V1)));
        c.g[A0][0] = sx((r32(c, V0) as i32 >> (r32(c, A0) & 31)) as u32);
        c.sw(ih_at, c.g[A0][0]);
        c.sw(r32(c, A1), c.g[V0][0]);
        return Ok(());
    }
    c.cycles += 2;
    c.g[V0][0] = sx(r32(c, JZ).wrapping_sub(1));
    if c.g[Q0][0] == 0 {
        // ih = iq[jz-1] >> 8.
        c.cycles += 6;
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[V1][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0)));
        c.g[A0][0] = c.lw(r32(c, V1));
        c.g[A0][0] = sx((r32(c, A0) as i32 >> 8) as u32);
        c.sw(ih_at, c.g[A0][0]);
    } else {
        c.cycles += 6;
        rem_pio2f_const(c, 0, KERNEL_REM_PIO2F_HALF);
        c.c_le_s(0, Z);
        c.g[V0][0] = 2;
        if c.fcc() {
            c.cycles += 1;
            c.sw(ih_at, c.g[V0][0]);
        }
    }
    Ok(())
}

/// ih > 0 (q > 0.5): n += 1 and the chunks become 1 - q (the lowest
/// non-zero one `0x100 - j`, every one above it `0xff - j`; a3 = carry),
/// the bits above the point cleared again for q0 = 1, 2; for ih = 2 also
/// `z = 1 - z`, less `scalbnf(1, q0)` when a chunk was non-zero.
pub(crate) fn kernel_rem_pio2f_round_up(c: &mut Cpu) -> crate::call::Flow {
    use kernel_rem_pio2f_reg::*;
    let ih_at = kernel_rem_pio2f_at(c, kernel_rem_pio2f_slot::IH);
    c.cycles += 3;
    c.g[V1][0] = c.lw(ih_at);
    if (c.g[V1][0] as i64) <= 0 {
        return Ok(());
    }
    c.cycles += 3;
    c.g[N][0] = sx(r32(c, N).wrapping_add(1));
    c.g[A3][0] = 0;
    if (c.g[JZ][0] as i64) > 0 {
        c.cycles += 5;
        c.g[T0][0] = 0x100;
        c.g[A0][0] = 0xff;
        c.g[V1][0] = c.g[SP][0]; // &iq[0]
        c.g[A2][0] = c.g[JZ][0];
        loop {
            c.cycles += 2;
            c.g[A1][0] = c.lw(r32(c, V1)); // j = iq[i]
            let store = if c.g[A3][0] != 0 {
                c.cycles += 1;
                c.g[V0][0] = sx(r32(c, A0).wrapping_sub(r32(c, A1)));
                true
            } else {
                c.cycles += 2;
                c.g[V0][0] = sx(r32(c, T0).wrapping_sub(r32(c, A1)));
                if c.g[A1][0] != 0 {
                    c.cycles += 2;
                    c.g[A3][0] = 1;
                    true
                } else {
                    false
                }
            };
            if store {
                c.cycles += 1;
                c.sw(r32(c, V1), c.g[V0][0]);
            }
            c.cycles += 3;
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
            let more = c.g[A2][0] != 0;
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(4));
            if !more {
                break;
            }
            kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::CARRY);
        }
    }
    // switch (q0): case 1: iq[jz-1] &= 0x7f; case 2: iq[jz-1] &= 0x3f.
    c.cycles += 2;
    c.g[V0][0] = 1;
    let mut ih_loaded = false;
    if (c.g[Q0][0] as i64) > 0 {
        c.cycles += 2;
        let q0_is_1 = c.g[Q0][0] == c.g[V0][0];
        c.g[V0][0] = 2;
        let mask = if q0_is_1 {
            c.cycles += 6;
            Some(0x7fu64)
        } else {
            c.cycles += 2;
            let q0_is_2 = c.g[Q0][0] == c.g[V0][0];
            c.g[A0][0] = c.lw(ih_at);
            if q0_is_2 {
                c.cycles += 5;
                Some(0x3fu64)
            } else {
                c.cycles += 2;
                ih_loaded = true;
                None
            }
        };
        if let Some(mask) = mask {
            c.g[V0][0] = sx(r32(c, JZ).wrapping_sub(1));
            c.g[V0][0] = sx(r32(c, V0) << 2);
            c.g[A0][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0))); // &iq[jz - 1]
            c.g[V1][0] = c.lw(r32(c, A0)) & mask;
            c.cycles += 1;
            c.sw(r32(c, A0), c.g[V1][0]);
        }
    }
    if !ih_loaded {
        c.cycles += 2;
        c.g[A0][0] = c.lw(ih_at);
        c.g[V0][0] = 2;
    }
    c.cycles += 2;
    if c.g[A0][0] != c.g[V0][0] {
        return Ok(());
    }
    // ih == 2
    c.cycles += 4;
    rem_pio2f_const(c, 12, KERNEL_REM_PIO2F_ONE);
    c.sub_s(Z, 12, Z);
    if c.g[A3][0] == 0 {
        return Ok(());
    }
    c.cycles += 3;
    c.g[A0][0] = c.g[Q0][0];
    callee::SCALBNF.call(c, 0x0040_effc)?;
    c.sub_s(Z, Z, 0);
    Ok(())
}

/// z == 0 and the chunks `iq[jk..jz-1]` all zero: the fraction needs more
/// terms. Adds k of them (k - 1 = the zero chunks below `iq[jk]`), filling
/// `f[jx + i]` and `q[i]` for i = jz+1..=jz+k, and returns true to distil
/// again. Otherwise leaves fcc = (z == 0) and returns false.
pub(crate) fn kernel_rem_pio2f_add_terms(c: &mut Cpu) -> bool {
    use kernel_rem_pio2f_head as head;
    use kernel_rem_pio2f_reg::*;
    use kernel_rem_pio2f_slot as slot;
    c.cycles += 5;
    c.mtc1(ZERO, 0);
    c.c_eq_s(Z, 0);
    c.g[A2][0] = sx(r32(c, JZ).wrapping_sub(1));
    if !c.fcc() {
        return false;
    }
    // j = iq[jz-1] | ... | iq[jk] (a1)
    c.cycles += 3;
    c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[JK][0] as i64)) as u64;
    c.g[A1][0] = 0;
    if c.g[V0][0] == 0 {
        c.cycles += 2;
        c.g[V0][0] = sx(r32(c, A2) << 2);
        c.g[A0][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0))); // &iq[jz - 1]
        loop {
            c.cycles += 7;
            c.g[V1][0] = c.lw(r32(c, A0));
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
            c.g[A0][0] = sx(r32(c, A0).wrapping_sub(4));
            c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[JK][0] as i64)) as u64;
            c.g[A1][0] |= c.g[V1][0];
            if c.g[V0][0] != 0 {
                break;
            }
            kernel_rem_pio2f_back_edge(c, head::ZERO_SCAN);
        }
    }
    c.cycles += 2;
    c.g[V0][0] = sx(r32(c, JK).wrapping_sub(1));
    if c.g[A1][0] != 0 {
        c.cycles += 3;
        c.mtc1(ZERO, 0);
        c.c_eq_s(Z, 0);
        return false;
    }
    // k (t0): 1 + the zero chunks iq[jk-1], iq[jk-2], ...
    c.cycles += 5;
    c.g[V0][0] = sx(r32(c, V0) << 2);
    c.g[V1][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0)));
    c.g[A0][0] = c.lw(r32(c, V1));
    c.g[T0][0] = 1;
    c.cycles += 2;
    c.g[A1][0] = sx(r32(c, JZ).wrapping_add(1));
    if c.g[A0][0] == 0 {
        loop {
            c.cycles += 7;
            c.g[T0][0] = sx(r32(c, T0).wrapping_add(1));
            c.g[V0][0] = sx(r32(c, JK).wrapping_sub(r32(c, T0)));
            c.g[V0][0] = sx(r32(c, V0) << 2);
            c.g[V1][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0)));
            c.g[A0][0] = c.lw(r32(c, V1));
            if c.g[A0][0] != 0 {
                break;
            }
            kernel_rem_pio2f_back_edge(c, head::K_SCAN);
        }
        c.cycles += 2;
    }
    c.g[A0][0] = sx(r32(c, JZ).wrapping_add(r32(c, T0))); // the new jz
    c.cycles += 4;
    c.g[A2][0] = c.g[A1][0]; // i = jz + 1
    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[A2][0] as i64)) as u64;
    c.g[JZ][0] = c.g[A0][0];
    if c.g[V0][0] != 0 {
        // No new term (cannot happen: k >= 1).
        return true;
    }
    c.cycles += 3;
    c.g[T1][0] = sx(kernel_rem_pio2f_at(c, slot::F));
    c.g[T3][0] = ((c.g[JX][0] as i64) < 0) as u64;
    loop {
        // f[jx + i] = (float) ipio2[jv + i]
        c.cycles += 13;
        c.g[A1][0] = c.lw(kernel_rem_pio2f_at(c, slot::IPIO2));
        c.g[V0][0] = sx(r32(c, JV).wrapping_add(r32(c, A2)));
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[T2][0] = sx(r32(c, JX).wrapping_add(r32(c, A2)));
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A1)));
        c.g[V1][0] = sx(r32(c, T2) << 2);
        c.lwc1(0, r32(c, V0));
        c.cvt_s_w(0, 0);
        c.g[V1][0] = sx(r32(c, T1).wrapping_add(r32(c, V1)));
        c.g[A1][0] = 0;
        c.mtc1(ZERO, FW);
        c.swc1(0, r32(c, V1));
        if c.g[T3][0] != 0 {
            kernel_rem_pio2f_no_products(c);
        } else {
            c.cycles += 3;
            c.g[T0][0] = sx(r32(c, A2).wrapping_add(1));
            c.g[A3][0] = sx(r32(c, A2) << 2);
            kernel_rem_pio2f_dot(c, T2, head::NEW_DOT);
        }
        if kernel_rem_pio2f_store_term(c, A0) {
            break;
        }
        kernel_rem_pio2f_back_edge(c, head::NEW_TERM);
    }
    c.cycles += 2;
    c.g[JZ][0] = c.g[A0][0];
    true
}

/// Chop: z == 0 drops the zero chunks at the top (jz -= 1, q0 -= 8 each);
/// otherwise `z = scalbnf(z, -q0)` becomes the top chunk, split in two
/// when it is 256 or more. Sets s1 = n & 7.
pub(crate) fn kernel_rem_pio2f_chop(c: &mut Cpu) -> crate::call::Flow {
    use kernel_rem_pio2f_reg::*;
    c.cycles += 2;
    let zero = c.fcc();
    c.mov_s(12, Z);
    if zero {
        c.cycles += 6;
        c.g[JZ][0] = sx(r32(c, JZ).wrapping_sub(1));
        c.g[V0][0] = sx(r32(c, JZ) << 2);
        c.g[V1][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0)));
        c.g[A0][0] = c.lw(r32(c, V1)); // iq[jz]
        c.g[Q0][0] = sx(r32(c, Q0).wrapping_sub(8));
        c.cycles += 1;
        c.g[JX][0] = c.g[N][0] & 7;
        if c.g[A0][0] == 0 {
            loop {
                c.cycles += 7;
                c.g[JZ][0] = sx(r32(c, JZ).wrapping_sub(1));
                c.g[Q0][0] = sx(r32(c, Q0).wrapping_sub(8));
                c.g[V0][0] = sx(r32(c, JZ) << 2);
                c.g[V1][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0)));
                c.g[A0][0] = c.lw(r32(c, V1));
                if c.g[A0][0] != 0 {
                    break;
                }
                kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::CHOP);
            }
            c.cycles += 2;
        }
        return Ok(());
    }
    c.cycles += 9;
    c.g[A0][0] = sx(0u32.wrapping_sub(r32(c, Q0)));
    callee::SCALBNF.call(c, 0x0040_f1ac)?;
    rem_pio2f_const(c, 1, KERNEL_REM_PIO2F_TWO8);
    c.mov_s(Z, 0);
    c.c_le_s(1, Z);
    c.g[A0][0] = sx(kernel_rem_pio2f_iq(c, r32(c, JZ4))); // &iq[jz]
    if c.fcc() {
        // z >= two8: iq[jz] = low 8 bits, iq[jz + 1] = the rest.
        c.cycles += 19;
        rem_pio2f_const(c, 0, KERNEL_REM_PIO2F_TWON8);
        c.g[JZ][0] = sx(r32(c, JZ).wrapping_add(1));
        c.g[V0][0] = sx(r32(c, JZ) << 2);
        c.mul_s(0, Z, 0);
        c.g[V1][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0)));
        c.g[JX][0] = c.g[N][0] & 7;
        c.cvt_w_s(2, 0);
        c.mfc1(V0, 2);
        c.mtc1(V0, 2);
        c.cvt_s_w(FW, 2);
        c.mul_s(0, FW, 1);
        c.sub_s(0, Z, 0);
        c.cvt_w_s(1, 0);
        c.swc1(1, r32(c, A0));
        c.cvt_w_s(0, FW);
        c.swc1(0, r32(c, V1));
        c.g[Q0][0] = sx(r32(c, Q0).wrapping_add(8));
    } else {
        c.cycles += 5;
        c.g[V0][0] = sx(kernel_rem_pio2f_iq(c, r32(c, JZ4)));
        c.cvt_w_s(0, Z);
        c.swc1(0, r32(c, V0));
        c.g[JX][0] = c.g[N][0] & 7;
    }
    Ok(())
}

/// `fw = scalbnf(1, q0)`; `q[i] = fw * iq[i]`, `fw *= twon8` for i = jz
/// down to 0. Leaves a2 = jz.
pub(crate) fn kernel_rem_pio2f_scale(c: &mut Cpu) -> crate::call::Flow {
    use kernel_rem_pio2f_reg::*;
    c.cycles += 7;
    rem_pio2f_const(c, 12, KERNEL_REM_PIO2F_ONE);
    c.g[A0][0] = c.g[Q0][0];
    callee::SCALBNF.call(c, 0x0040_f23c)?;
    c.g[A2][0] = c.g[JZ][0];
    c.mov_s(FW, 0);
    if (c.g[A2][0] as i64) < 0 {
        return Ok(());
    }
    c.cycles += 6;
    c.g[V0][0] = sx(r32(c, A2) << 2);
    rem_pio2f_const(c, 1, KERNEL_REM_PIO2F_TWON8);
    c.g[V1][0] = sx(kernel_rem_pio2f_iq(c, r32(c, V0))); // &iq[jz]
    c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, QS))); // &q[jz]
    loop {
        c.cycles += 9;
        c.lwc1(0, r32(c, V1));
        c.cvt_s_w(0, 0);
        c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
        c.g[V1][0] = sx(r32(c, V1).wrapping_sub(4));
        c.mul_s(0, FW, 0);
        c.mul_s(FW, FW, 1);
        c.swc1(0, r32(c, V0));
        let more = (c.g[A2][0] as i64) >= 0;
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(4));
        if !more {
            break;
        }
        kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::SCALE);
    }
    c.cycles += 1;
    c.g[A2][0] = c.g[JZ][0];
    Ok(())
}

/// The fq slot of term i (v0 = 4 * (jz - i), t1 = jz - i) and the next i
/// (a2 = a1 = i - 1).
pub(crate) fn kernel_rem_pio2f_fq_next(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = sx(r32(c, T1) << 2);
    c.g[A2][0] = c.g[A1][0];
}

/// `fq[jz - i] = sum of PIo2[k] * q[i + k]` for k = 0..=min(jp, jz - i),
/// i = jz down to 0 (a2 = i, t0 = k, a3 = fq). Leaves v1 = (prec < 3).
pub(crate) fn kernel_rem_pio2f_pio2_sums(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    use kernel_rem_pio2f_slot as slot;
    c.cycles += 2;
    if (c.g[A2][0] as i64) < 0 {
        c.g[V1][0] = c.lw(kernel_rem_pio2f_at(c, slot::PREC_BELOW_3));
        return;
    }
    c.cycles += 2;
    c.g[A3][0] = sx(kernel_rem_pio2f_at(c, slot::FQ));
    loop {
        c.cycles += 4;
        c.g[V0][0] = c.lw(kernel_rem_pio2f_at(c, slot::JK_NEGATIVE));
        c.mtc1(ZERO, FW);
        c.g[T0][0] = 0;
        if c.g[V0][0] != 0 {
            // jp < 0: no products.
            c.cycles += 2;
            c.g[T1][0] = sx(r32(c, JZ).wrapping_sub(r32(c, A2)));
            c.g[A1][0] = sx(r32(c, A2).wrapping_sub(1));
            kernel_rem_pio2f_fq_next(c);
        } else {
            c.cycles += 3;
            c.g[T1][0] = sx(r32(c, JZ).wrapping_sub(r32(c, A2)));
            c.g[T2][0] = c.g[T1][0];
            if (c.g[T1][0] as i64) < 0 {
                // Cannot happen: i <= jz.
                c.cycles += 1;
                c.g[A1][0] = sx(r32(c, A2).wrapping_sub(1));
                kernel_rem_pio2f_fq_next(c);
            } else {
                c.cycles += 3;
                c.g[A1][0] = sx(r32(c, A2).wrapping_sub(1));
                c.g[T3][0] = sx(KERNEL_REM_PIO2F_PIO2_HI);
                loop {
                    c.cycles += 13;
                    c.g[V1][0] = sx(r32(c, A2).wrapping_add(r32(c, T0)));
                    c.g[A0][0] = sx(r32(c, T0) << 2);
                    c.g[V0][0] = sx(KERNEL_REM_PIO2F_PIO2);
                    c.g[V1][0] = sx(r32(c, V1) << 2);
                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, V0)));
                    c.g[V1][0] = sx(r32(c, QS).wrapping_add(r32(c, V1)));
                    c.lwc1(0, r32(c, A0)); // PIo2[k]
                    c.g[T0][0] = sx(r32(c, T0).wrapping_add(1));
                    c.lwc1(1, r32(c, V1)); // q[i + k]
                    c.g[V0][0] = ((c.g[JK][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    c.mul_s(0, 0, 1);
                    c.add_s(FW, FW, 0);
                    if c.g[V0][0] != 0 {
                        // k > jp
                        kernel_rem_pio2f_fq_next(c);
                        break;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[T2][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    let more = c.g[V0][0] == 0;
                    c.g[V0][0] = sx(r32(c, T1) << 2);
                    if !more {
                        // k > jz - i
                        c.cycles += 2;
                        c.g[A2][0] = c.g[A1][0];
                        break;
                    }
                    kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::FQ_DOT);
                }
            }
        }
        c.cycles += 3;
        c.g[V0][0] = sx(r32(c, A3).wrapping_add(r32(c, V0)));
        let more = (c.g[A2][0] as i64) >= 0;
        c.swc1(FW, r32(c, V0));
        if !more {
            break;
        }
        kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::FQ_TERM);
    }
    c.cycles += 1;
    c.g[V1][0] = c.lw(kernel_rem_pio2f_at(c, slot::PREC_BELOW_3));
}

/// `fw += fq[i]` for i = a2 down to 0 (a3 = fq).
pub(crate) fn kernel_rem_pio2f_sum_down(c: &mut Cpu, head: u32) {
    use kernel_rem_pio2f_reg::*;
    loop {
        c.cycles += 7;
        c.g[V0][0] = sx(r32(c, A2) << 2);
        c.g[V0][0] = sx(r32(c, A3).wrapping_add(r32(c, V0)));
        c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
        c.lwc1(0, r32(c, V0));
        c.add_s(FW, FW, 0);
        if (c.g[A2][0] as i64) < 0 {
            break;
        }
        kernel_rem_pio2f_back_edge(c, head);
    }
}

/// `switch (prec)`: y[] from fq[] (negated when ih != 0), v0 = n & 7, and
/// ra reloaded for the epilogue.
pub(crate) fn kernel_rem_pio2f_fold(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    use kernel_rem_pio2f_slot as slot;
    let ra_at = kernel_rem_pio2f_at(c, slot::RA);
    c.cycles += 2;
    c.g[A0][0] = c.lw(kernel_rem_pio2f_at(c, slot::PREC));
    if c.g[V1][0] == 0 {
        // prec >= 3
        c.cycles += 4;
        c.g[A1][0] = c.lw(kernel_rem_pio2f_at(c, slot::PREC));
        c.g[V0][0] = 3;
        let three = c.g[A1][0] == c.g[V0][0];
        c.g[V0][0] = c.g[JX][0];
        if !three {
            c.cycles += 2;
            c.g[RA][0] = c.ld(ra_at);
            return;
        }
        kernel_rem_pio2f_fold3(c);
    } else {
        c.cycles += 2;
        if (c.g[A0][0] as i64) > 0 {
            c.g[A2][0] = c.g[JZ][0];
            kernel_rem_pio2f_fold12(c);
        } else {
            c.cycles += 2;
            let zero = c.g[A0][0] == 0;
            c.g[V0][0] = c.g[JX][0];
            if !zero {
                c.cycles += 2;
                c.g[RA][0] = c.ld(ra_at);
                return;
            }
            kernel_rem_pio2f_fold0(c);
        }
    }
    c.cycles += 1;
    c.g[RA][0] = c.ld(ra_at);
}

/// prec 0: y[0] = the sum of fq[jz..0].
pub(crate) fn kernel_rem_pio2f_fold0(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    use kernel_rem_pio2f_slot as slot;
    let y = r32(c, Y);
    c.cycles += 4;
    c.g[A2][0] = c.g[JZ][0];
    c.mtc1(ZERO, FW);
    if (c.g[A2][0] as i64) < 0 {
        c.swc1(FW, y);
    } else {
        c.cycles += 2;
        c.g[A3][0] = sx(kernel_rem_pio2f_at(c, slot::FQ));
        kernel_rem_pio2f_sum_down(c, kernel_rem_pio2f_head::SUM0);
        c.cycles += 1;
        c.swc1(FW, y);
    }
    c.cycles += 3;
    c.g[A2][0] = c.lw(kernel_rem_pio2f_at(c, slot::IH));
    let ih = c.g[A2][0] != 0;
    c.g[V0][0] = c.g[JX][0];
    if ih {
        c.cycles += 3;
        c.neg_s(0, FW);
        c.swc1(0, y);
    }
}

/// prec 1 and 2: y[0] = the sum of fq[jz..0], y[1] = (fq[0] - y[0]) plus
/// fq[1..=jz] (a2 = jz).
pub(crate) fn kernel_rem_pio2f_fold12(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    use kernel_rem_pio2f_slot as slot;
    let y = r32(c, Y);
    let fq = kernel_rem_pio2f_at(c, slot::FQ);
    c.cycles += 3;
    c.mtc1(ZERO, FW);
    let empty = (c.g[A2][0] as i64) < 0;
    c.lwc1(3, fq);
    if empty {
        c.cycles += 2;
        c.g[V1][0] = ((c.g[A2][0] as i64) < 1) as u64;
        c.swc1(FW, y);
    } else {
        c.cycles += 3;
        c.g[A3][0] = sx(fq);
        c.g[V1][0] = ((c.g[A2][0] as i64) < 1) as u64;
        kernel_rem_pio2f_sum_down(c, kernel_rem_pio2f_head::SUM12);
        c.cycles += 2;
        c.swc1(FW, y);
    }
    c.cycles += 3;
    c.g[T0][0] = c.lw(kernel_rem_pio2f_at(c, slot::IH));
    if c.g[T0][0] != 0 {
        c.cycles += 3;
        c.neg_s(0, FW);
        c.swc1(0, y);
    }
    c.sub_s(FW, 3, FW);
    c.cycles += 2;
    c.g[A2][0] = 1;
    if c.g[V1][0] == 0 {
        c.cycles += 1;
        c.g[A3][0] = sx(fq);
        loop {
            c.cycles += 8;
            c.g[V0][0] = sx(r32(c, A2) << 2);
            c.g[V0][0] = sx(r32(c, A3).wrapping_add(r32(c, V0)));
            c.g[A2][0] = sx(r32(c, A2).wrapping_add(1));
            c.lwc1(0, r32(c, V0));
            c.g[V1][0] = ((c.g[JZ][0] as i64) < (c.g[A2][0] as i64)) as u64;
            c.add_s(FW, FW, 0);
            if c.g[V1][0] != 0 {
                break;
            }
            kernel_rem_pio2f_back_edge(c, kernel_rem_pio2f_head::SUM12_TAIL);
        }
    }
    c.cycles += 4;
    c.swc1(FW, y.wrapping_add(4));
    c.g[V0][0] = c.lw(kernel_rem_pio2f_at(c, slot::IH));
    let ih = c.g[V0][0] != 0;
    c.g[V0][0] = c.g[JX][0];
    if ih {
        c.cycles += 3;
        c.neg_s(0, FW);
        c.swc1(0, y.wrapping_add(4));
    }
}

/// One renormalising step of prec 3 at i (a2, a3 = fq): `fw = fq[i-1] +
/// fq[i]; fq[i] += fq[i-1] - fw; fq[i-1] = fw`; a2 = i - 1.
pub(crate) fn kernel_rem_pio2f_fold3_step(c: &mut Cpu) {
    use kernel_rem_pio2f_reg::*;
    c.g[A0][0] = sx(r32(c, A2).wrapping_sub(1));
    c.g[V0][0] = sx(r32(c, A2) << 2);
    c.g[V1][0] = sx(r32(c, A0) << 2);
    c.g[V0][0] = sx(r32(c, A3).wrapping_add(r32(c, V0)));
    c.g[V1][0] = sx(r32(c, A3).wrapping_add(r32(c, V1)));
    c.lwc1(1, r32(c, V0)); // fq[i]
    c.lwc1(0, r32(c, V1)); // fq[i - 1]
    c.g[A2][0] = c.g[A0][0];
    c.add_s(FW, 0, 1);
    c.sub_s(0, 0, FW);
    c.add_s(1, 1, 0);
    c.swc1(1, r32(c, V0));
    c.swc1(FW, r32(c, V1));
}

/// prec 3: two renormalising passes over fq[] (down to i = 1, then 2),
/// then y = (fq[0], fq[1], the sum of fq[jz..2]).
pub(crate) fn kernel_rem_pio2f_fold3(c: &mut Cpu) {
    use kernel_rem_pio2f_head as head;
    use kernel_rem_pio2f_reg::*;
    use kernel_rem_pio2f_slot as slot;
    let y = r32(c, Y);
    let fq = kernel_rem_pio2f_at(c, slot::FQ);
    c.cycles += 3;
    c.g[A2][0] = c.g[JZ][0];
    let skip = (c.g[A2][0] as i64) <= 0;
    c.g[V0][0] = ((c.g[A2][0] as i64) < 2) as u64;
    if !skip {
        c.cycles += 2;
        c.g[A3][0] = sx(fq);
        loop {
            c.cycles += 14;
            kernel_rem_pio2f_fold3_step(c);
            if (c.g[A2][0] as i64) <= 0 {
                break;
            }
            kernel_rem_pio2f_back_edge(c, head::FOLD3_PASS1);
        }
        c.cycles += 2;
        c.g[A2][0] = c.g[JZ][0];
        c.g[V0][0] = ((c.g[A2][0] as i64) < 2) as u64;
    }
    c.cycles += 2;
    if c.g[V0][0] != 0 {
        c.g[A2][0] = c.g[JZ][0];
    } else {
        c.cycles += 2;
        c.g[A3][0] = sx(fq);
        loop {
            c.cycles += 15;
            kernel_rem_pio2f_fold3_step(c);
            c.g[A1][0] = ((c.g[A2][0] as i64) < 2) as u64;
            if c.g[A1][0] != 0 {
                break;
            }
            kernel_rem_pio2f_back_edge(c, head::FOLD3_PASS2);
        }
        c.cycles += 1;
        c.g[A2][0] = c.g[JZ][0];
    }
    // fw = fq[jz] + ... + fq[2]
    c.cycles += 4;
    c.mtc1(ZERO, FW);
    c.g[V0][0] = ((c.g[A2][0] as i64) < 2) as u64;
    let short = c.g[V0][0] != 0;
    c.lwc1(3, fq);
    c.cycles += 2;
    if short {
        c.lwc1(1, fq.wrapping_add(4));
    } else {
        c.g[A3][0] = sx(fq);
        c.lwc1(1, fq.wrapping_add(4));
        loop {
            c.cycles += 8;
            c.g[V0][0] = sx(r32(c, A2) << 2);
            c.g[V0][0] = sx(r32(c, A3).wrapping_add(r32(c, V0)));
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
            c.lwc1(0, r32(c, V0));
            c.g[V1][0] = ((c.g[A2][0] as i64) < 2) as u64;
            c.add_s(FW, FW, 0);
            if c.g[V1][0] != 0 {
                break;
            }
            kernel_rem_pio2f_back_edge(c, head::SUM3);
        }
        c.cycles += 2;
    }
    c.g[V1][0] = c.lw(kernel_rem_pio2f_at(c, slot::IH));
    c.cycles += 2;
    if c.g[V1][0] != 0 {
        c.neg_s(0, 3);
        c.cycles += 5;
        c.neg_s(1, 1);
        c.neg_s(FW, FW);
        c.swc1(0, y);
        c.swc1(1, y.wrapping_add(4));
        c.swc1(FW, y.wrapping_add(8));
    } else {
        c.cycles += 4;
        c.swc1(FW, y.wrapping_add(8));
        c.swc1(3, y);
        c.swc1(1, y.wrapping_add(4));
    }
    c.cycles += 1;
    c.g[V0][0] = c.g[JX][0];
}

/// Restore the saved registers and return.
pub(crate) fn kernel_rem_pio2f_epilogue(c: &mut Cpu) {
    c.cycles += 12;
    for (reg, off) in KERNEL_REM_PIO2F_SAVED {
        c.g[reg][0] = c.ld(kernel_rem_pio2f_at(c, off));
    }
    c.lwc1(20, kernel_rem_pio2f_at(c, kernel_rem_pio2f_slot::F20));
    let ra = r32(c, RA);
    c.g[SP][0] = sx(sp(c).wrapping_add(kernel_rem_pio2f_slot::SIZE));
    c.pc = ra;
}

// Direct-call targets of this module (address, readable alias in the shard).

/// `void libmpeg_Errorf(Mpeg *m, const char *fmt, ...)` (0x00403470): formats
/// the message into a 0x120-byte stack buffer (`sprintf`) and reports it with
/// `libmpeg_Error(m, buf)`.
pub fn libmpeg_errorf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x120);
        let a = frame.at(c, 0x100);
        c.sd(a, c.g[S0][0]);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x110);
        c.g[A0][0] = c.g[SP][0];
        Callee {
            addr: 0x0041_7828,
            f: ee::s15::f_00417828,
        }
        .call(c, 0x0040_3488)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[SP][0];
        Callee {
            addr: 0x0040_34a8,
            f: ee::s15::f_004034a8,
        }
        .call(c, 0x0040_3494)?;
        frame.restore_ra(c, 0x110);
        let a = frame.at(c, 0x100);
        c.g[S0][0] = c.ld(a);
        frame.close(c);
        Ok(())
    })
}

/// `int libmpeg_DecodeSlice(DecState* dec, int n)` (0x00406318): decodes one
/// MPEG slice of `n` macroblocks. Reads the slice header (`SliceHeader`, a
/// non-zero result is returned at once), then loops per macroblock: waits for
/// the IPU (`WaitBdec`; on failure returns 4 when the abort flag `dec[0x10a0]`
/// was set, else 2), reads the address increment when it is 0 (`ShowBits(23)`,
/// `GetMbIncrement`; returns 3/1 on a flagged error `dec[0x11c]`), reports a
/// macroblock past the end (`Errorf`, 2), decodes a coded macroblock
/// (`DecodeMacroblock`, increment 1) or a skipped one (`SkippedMacroblock`),
/// sets it up (`SetupMacroblock`) and stores the previous one's prediction
/// (`AddPredAndStore`), then toggles the buffer index `dec[0x810]`. Returns 0
/// when all `n` macroblocks are done. Converted from the generated body (a
/// `match pc` body: every register, cycle and call kept); any other `pc` (a
/// resume after an unwound callee or event) runs the generated body (at
/// install: its `__generated` alias).
pub fn libmpeg_decode_slice(c: &mut Cpu) {
    if c.pc != 0x00406318 {
        return libmpeg_decode_slice_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x00406318;
        loop {
            match pc {
                0x00406318 => {
                    c.cycles += 16;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x90), c.g[S3][0]);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[S0][0]);
                    c.g[S3][0] = c.g[A1][0];
                    c.g[S0][0] = c.g[A0][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x40), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x44), 0u64);
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[T0][0] = c.g[SP][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[RA][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[S2][0]);
                    c.g[RA][0] = sx(0x00406350);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[S1][0]);
                    Callee {
                        addr: 0x004061e8,
                        f: ee::s15::libmpeg_SliceHeader,
                    }
                    .call(c, 0x00406350)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa0));
                    if t {
                        pc = 0x004064f8;
                        continue;
                    }
                    pc = 0x00406358;
                    continue;
                }
                0x00406358 => {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                    pc = 0x00406360;
                    continue;
                }
                0x00406360 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S3][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x810));
                        pc = 0x00406378;
                        continue;
                    }
                    pc = 0x00406370;
                    continue;
                }
                0x00406370 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x00406378;
                    continue;
                }
                0x00406378 => {
                    c.cycles += 8;
                    c.g[V1][0] = 0x140;
                    c.g[A0][0] = c.g[S0][0];
                    c.mult(0, 5, 2, 3);
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[RA][0] = sx(0x00406390);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x6cc), 0u64);
                    Callee {
                        addr: 0x00405b70,
                        f: ee::s15::libmpeg_WaitBdec,
                    }
                    .call(c, 0x00406390)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    if t {
                        pc = 0x004063ac;
                        continue;
                    }
                    pc = 0x00406398;
                    continue;
                }
                0x00406398 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10a0));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x4;
                    if t {
                        pc = 0x00406414;
                        continue;
                    }
                    pc = 0x004063a4;
                    continue;
                }
                0x004063a4 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10a0), 0u64);
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x004063ac;
                    continue;
                }
                0x004063ac => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x004063f8;
                        continue;
                    }
                    pc = 0x004063b4;
                    continue;
                }
                0x004063b4 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x004063c0);
                    c.g[A1][0] = 0x17;
                    Callee {
                        addr: 0x004070f0,
                        f: ee::s15::libmpeg_ShowBits,
                    }
                    .call(c, 0x004063c0)?;

                    if c.g[V0][0] == 0u64 {
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                        pc = 0x004063d8;
                        continue;
                    }
                    pc = 0x004063c8;
                    continue;
                }
                0x004063c8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x11c));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x004063e0;
                        continue;
                    }
                    pc = 0x004063d4;
                    continue;
                }
                0x004063d4 => {
                    c.cycles += 1;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                    pc = 0x004063d8;
                    continue;
                }
                0x004063d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0x3;
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x004063e0;
                    continue;
                }
                0x004063e0 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x004063e8);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00405fb8,
                        f: ee::s15::libmpeg_MacroblockAddressIncrement,
                    }
                    .call(c, 0x004063e8)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x11c));
                    let t = c.g[V1][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x44), c.g[V0][0]);
                    if t {
                        pc = 0x00406454;
                        continue;
                    }
                    pc = 0x004063f4;
                    continue;
                }
                0x004063f4 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    pc = 0x004063f8;
                    continue;
                }
                0x004063f8 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S3][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    if t {
                        pc = 0x0040641c;
                        continue;
                    }
                    pc = 0x00406404;
                    continue;
                }
                0x00406404 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0x490000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00406414);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7f70));
                    Callee {
                        addr: 0x004034a8,
                        f: ee::s15::libmpeg_Error,
                    }
                    .call(c, 0x00406414)?;
                    pc = 0x00406414;
                    continue;
                }
                0x00406414 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x0040641c;
                    continue;
                }
                0x0040641c => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x00406460;
                        continue;
                    }
                    pc = 0x00406428;
                    continue;
                }
                0x00406428 => {
                    c.cycles += 11;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x48));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4c));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[T0][0] = c.g[SP][0];
                    c.g[T1][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0040644c);
                    c.g[T2][0] = c.g[S1][0];
                    Callee {
                        addr: 0x004065d0,
                        f: ee::s15::libmpeg_DecodeMacroblock,
                    }
                    .call(c, 0x0040644c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x00406484;
                        continue;
                    }
                    pc = 0x00406454;
                    continue;
                }
                0x00406454 => {
                    c.cycles += 3;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x00406460;
                    continue;
                }
                0x00406460 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4c));
                    c.g[A3][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x00406478);
                    c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x48));
                    Callee {
                        addr: 0x00406510,
                        f: ee::s15::libmpeg_SkippedMacroblock,
                    }
                    .call(c, 0x00406478)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x004064ac;
                        continue;
                    }
                    pc = 0x00406480;
                    continue;
                }
                0x00406480 => {
                    c.cycles += 1;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    pc = 0x00406484;
                    continue;
                }
                0x00406484 => {
                    c.cycles += 10;
                    c.g[T2][0] = c.g[S2][0];
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[T3][0] = c.g[S1][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                    c.g[RA][0] = sx(0x004064a4);
                    c.g[T1][0] = c.g[SP][0];
                    Callee {
                        addr: 0x00403e00,
                        f: ee::s15::libmpeg_SetupMacroblock,
                    }
                    .call(c, 0x004064a4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x004064b4;
                        continue;
                    }
                    pc = 0x004064ac;
                    continue;
                }
                0x004064ac => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                    if t {
                        if back_edge_unwinds(c, 0x00406414) {
                            return Ok(());
                        }
                        pc = 0x00406414;
                        continue;
                    }
                    pc = 0x004064b4;
                    continue;
                }
                0x004064b4 => {
                    c.cycles += 2;

                    if c.g[A0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x810));
                        pc = 0x004064d4;
                        continue;
                    }
                    pc = 0x004064bc;
                    continue;
                }
                0x004064bc => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x810));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x004064cc);
                    c.g[A1][0] = c.g[A1][0] ^ 0x1;
                    Callee {
                        addr: 0x00404b78,
                        f: ee::s15::libmpeg_AddPredAndStore,
                    }
                    .call(c, 0x004064cc)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x810));
                    pc = 0x004064d4;
                    continue;
                }
                0x004064d4 => {
                    c.cycles += 8;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x40), c.g[A0][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x810), c.g[V0][0]);
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x44), c.g[V1][0]);
                    if t {
                        if back_edge_unwinds(c, 0x00406360) {
                            return Ok(());
                        }
                        pc = 0x00406360;
                        continue;
                    }
                    pc = 0x004064f4;
                    continue;
                }
                0x004064f4 => {
                    c.cycles += 1;
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa0));
                    pc = 0x004064f8;
                    continue;
                }
                0x004064f8 => {
                    c.cycles += 6;
                    c.g[S3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00406318, 0x00406510);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `libmpeg_decode_slice` (converted from the `generated` body): any entry
/// other than 0x00406318, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn libmpeg_decode_slice_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00406318 => {
                    c.cycles += 16;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x90), c.g[S3][0]);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[S0][0]);
                    c.g[S3][0] = c.g[A1][0];
                    c.g[S0][0] = c.g[A0][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x40), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x44), 0u64);
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[T0][0] = c.g[SP][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[RA][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[S2][0]);
                    c.g[RA][0] = sx(0x00406350);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[S1][0]);
                    Callee {
                        addr: 0x004061e8,
                        f: ee::s15::libmpeg_SliceHeader,
                    }
                    .call(c, 0x00406350)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa0));
                    if t {
                        pc = 0x004064f8;
                        continue;
                    }
                    pc = 0x00406358;
                    continue;
                }
                0x00406358 => {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                    pc = 0x00406360;
                    continue;
                }
                0x00406360 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S3][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x810));
                        pc = 0x00406378;
                        continue;
                    }
                    pc = 0x00406370;
                    continue;
                }
                0x00406370 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x00406378;
                    continue;
                }
                0x00406378 => {
                    c.cycles += 8;
                    c.g[V1][0] = 0x140;
                    c.g[A0][0] = c.g[S0][0];
                    c.mult(0, 5, 2, 3);
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[RA][0] = sx(0x00406390);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x6cc), 0u64);
                    Callee {
                        addr: 0x00405b70,
                        f: ee::s15::libmpeg_WaitBdec,
                    }
                    .call(c, 0x00406390)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    if t {
                        pc = 0x004063ac;
                        continue;
                    }
                    pc = 0x00406398;
                    continue;
                }
                0x00406398 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10a0));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x4;
                    if t {
                        pc = 0x00406414;
                        continue;
                    }
                    pc = 0x004063a4;
                    continue;
                }
                0x004063a4 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10a0), 0u64);
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x004063ac;
                    continue;
                }
                0x004063ac => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x004063f8;
                        continue;
                    }
                    pc = 0x004063b4;
                    continue;
                }
                0x004063b4 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x004063c0);
                    c.g[A1][0] = 0x17;
                    Callee {
                        addr: 0x004070f0,
                        f: ee::s15::libmpeg_ShowBits,
                    }
                    .call(c, 0x004063c0)?;

                    if c.g[V0][0] == 0u64 {
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                        pc = 0x004063d8;
                        continue;
                    }
                    pc = 0x004063c8;
                    continue;
                }
                0x004063c8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x11c));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x004063e0;
                        continue;
                    }
                    pc = 0x004063d4;
                    continue;
                }
                0x004063d4 => {
                    c.cycles += 1;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                    pc = 0x004063d8;
                    continue;
                }
                0x004063d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0x3;
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x004063e0;
                    continue;
                }
                0x004063e0 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x004063e8);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00405fb8,
                        f: ee::s15::libmpeg_MacroblockAddressIncrement,
                    }
                    .call(c, 0x004063e8)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x11c));
                    let t = c.g[V1][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x44), c.g[V0][0]);
                    if t {
                        pc = 0x00406454;
                        continue;
                    }
                    pc = 0x004063f4;
                    continue;
                }
                0x004063f4 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    pc = 0x004063f8;
                    continue;
                }
                0x004063f8 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S3][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    if t {
                        pc = 0x0040641c;
                        continue;
                    }
                    pc = 0x00406404;
                    continue;
                }
                0x00406404 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0x490000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00406414);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7f70));
                    Callee {
                        addr: 0x004034a8,
                        f: ee::s15::libmpeg_Error,
                    }
                    .call(c, 0x00406414)?;
                    pc = 0x00406414;
                    continue;
                }
                0x00406414 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x0040641c;
                    continue;
                }
                0x0040641c => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x00406460;
                        continue;
                    }
                    pc = 0x00406428;
                    continue;
                }
                0x00406428 => {
                    c.cycles += 11;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x48));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4c));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[T0][0] = c.g[SP][0];
                    c.g[T1][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0040644c);
                    c.g[T2][0] = c.g[S1][0];
                    Callee {
                        addr: 0x004065d0,
                        f: ee::s15::libmpeg_DecodeMacroblock,
                    }
                    .call(c, 0x0040644c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x00406484;
                        continue;
                    }
                    pc = 0x00406454;
                    continue;
                }
                0x00406454 => {
                    c.cycles += 3;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x004064f4;
                        continue;
                    }
                    pc = 0x00406460;
                    continue;
                }
                0x00406460 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4c));
                    c.g[A3][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x00406478);
                    c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x48));
                    Callee {
                        addr: 0x00406510,
                        f: ee::s15::libmpeg_SkippedMacroblock,
                    }
                    .call(c, 0x00406478)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x004064ac;
                        continue;
                    }
                    pc = 0x00406480;
                    continue;
                }
                0x00406480 => {
                    c.cycles += 1;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    pc = 0x00406484;
                    continue;
                }
                0x00406484 => {
                    c.cycles += 10;
                    c.g[T2][0] = c.g[S2][0];
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[T3][0] = c.g[S1][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                    c.g[RA][0] = sx(0x004064a4);
                    c.g[T1][0] = c.g[SP][0];
                    Callee {
                        addr: 0x00403e00,
                        f: ee::s15::libmpeg_SetupMacroblock,
                    }
                    .call(c, 0x004064a4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x004064b4;
                        continue;
                    }
                    pc = 0x004064ac;
                    continue;
                }
                0x004064ac => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x11c), 0u64);
                    if t {
                        if back_edge_unwinds(c, 0x00406414) {
                            return Ok(());
                        }
                        pc = 0x00406414;
                        continue;
                    }
                    pc = 0x004064b4;
                    continue;
                }
                0x004064b4 => {
                    c.cycles += 2;

                    if c.g[A0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x810));
                        pc = 0x004064d4;
                        continue;
                    }
                    pc = 0x004064bc;
                    continue;
                }
                0x004064bc => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x810));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x004064cc);
                    c.g[A1][0] = c.g[A1][0] ^ 0x1;
                    Callee {
                        addr: 0x00404b78,
                        f: ee::s15::libmpeg_AddPredAndStore,
                    }
                    .call(c, 0x004064cc)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x810));
                    pc = 0x004064d4;
                    continue;
                }
                0x004064d4 => {
                    c.cycles += 8;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x40), c.g[A0][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x810), c.g[V0][0]);
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x44), c.g[V1][0]);
                    if t {
                        if back_edge_unwinds(c, 0x00406360) {
                            return Ok(());
                        }
                        pc = 0x00406360;
                        continue;
                    }
                    pc = 0x004064f4;
                    continue;
                }
                0x004064f4 => {
                    c.cycles += 1;
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa0));
                    pc = 0x004064f8;
                    continue;
                }
                0x004064f8 => {
                    c.cycles += 6;
                    c.g[S3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00406318, 0x00406510);
                    return Ok(());
                }
            }
        }
    });
}

/// `libmpeg_Error` (0x4034a8).
pub(crate) const OC1123_ERROR: Callee = Callee {
    addr: 0x0040_34a8,
    f: ee::s15::f_004034a8,
};

/// `DIntr` (0x42c078): disables interrupts, returns the previous state.
pub(crate) const OC1123_DINTR: Callee = Callee {
    addr: 0x0042_c078,
    f: ee::s15::f_0042c078,
};

/// `EIntr` (0x42c0c0): re-enables interrupts.
pub(crate) const OC1123_EINTR: Callee = Callee {
    addr: 0x0042_c0c0,
    f: ee::s15::f_0042c0c0,
};

/// `libmpeg_DispatchCallback` (0x402c30).
pub(crate) const OC1123_DISPATCH: Callee = Callee {
    addr: 0x0040_2c30,
    f: ee::s15::f_00402c30,
};

/// `AddDmacHandler` (0x423ac0): registers a DMA channel handler, returns its id.
pub(crate) const OC1123_ADD_HANDLER: Callee = Callee {
    addr: 0x0042_3ac0,
    f: ee::s15::f_00423ac0,
};

/// `RemoveDmacHandler` (0x423ad0).
pub(crate) const OC1123_REMOVE_HANDLER: Callee = Callee {
    addr: 0x0042_3ad0,
    f: ee::s15::f_00423ad0,
};

/// `EnableDmac` (0x4249b8).
pub(crate) const OC1123_ENABLE_DMAC: Callee = Callee {
    addr: 0x0042_49b8,
    f: ee::s15::f_004249b8,
};

/// `DisableDmac` (0x424950).
pub(crate) const OC1123_DISABLE_DMAC: Callee = Callee {
    addr: 0x0042_4950,
    f: ee::s15::f_00424950,
};

/// `void libmpeg_IpuCscDma(MpegDec* dec, u32 addr, int size)` (0x408df0, 448
/// bytes). The long-picture variant of `libmpeg_IpuCsc`: it registers a DMA
/// chunk handler (`0x408ca8`) that feeds the transfer in 1023-quadword chunks
/// (`n = size / 1023 + 1` of them, counted in `cnt` in the transfer state),
/// starts the IPU CSC command, waits for all chunks, and reports a handler
/// stop through `libmpeg_Error`. Interrupts are off during the start.
pub fn oc1123_ipu_csc_dma(c: &mut Cpu) {
    guest(c, oc1123_ipu_csc_dma_body);
}

pub(crate) fn oc1123_ipu_csc_dma_body(c: &mut Cpu) -> Flow {
    c.cycles += 16;
    c.g[A3][0] = 0x3ff;
    let frame = Frame::open(c, 0x80);
    c.div(0, A2, A3);
    let sp0 = sp(c);
    c.sd(sp0 + 0x40, c.g[S0][0]);
    // addr + 0xFFC00, masked to 28 bits
    c.g[V0][0] = 0x000f_fc00;
    c.g[S0][0] = c.g[A1][0];
    c.g[V1][0] = 0x0fff_ffff;
    c.sd(sp0 + 0x50, c.g[S1][0]);
    c.sd(sp0 + 0x70, c.g[RA][0]);
    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.sd(sp0 + 0x60, c.g[S2][0]);
    c.g[V0][0] &= c.g[V1][0];

    // The transfer state on the stack: cnt (+0x20), stop (+0x24), size
    // (+0x28), addr (+0x2c), n (+0x30).
    c.cycles += 12;
    c.g[V1][0] = 0x1000_0000;
    c.sw(sp0 + 0x28, c.g[A2][0]);
    c.g[S1][0] = c.g[A0][0];
    c.sw(sp0 + 0x2c, c.g[V0][0]);
    c.g[A3][0] = sx(sp0 + 0x20);
    c.sw(sp0 + 0x24, 0);
    c.g[V1][0] |= 0x2010;
    c.sw(sp0 + 0x20, 0);
    c.g[T0][0] = c.lo[0];
    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
    c.sw(sp0 + 0x30, c.g[T0][0]);

    // Wait while the IPU is busy.
    loop {
        c.cycles += 7;
        c.g[V0][0] = Addr(0x1000_2010).lw(c);
        if (c.g[V0][0] as i64) >= 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0040_8e60);
        }
    }

    c.cycles += 30;
    c.g[A1][0] = 0x0041_0000;
    c.g[A0][0] = 0x3;
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x7358));
    c.g[A2][0] = 0;
    // Chunk handler 0x408ca8 on DMA channel 3.
    OC1123_ADD_HANDLER.call(c, 0x0040_8e90)?;
    c.g[S2][0] = c.g[V0][0];
    c.g[V1][0] = 0x8;
    c.g[V0][0] = 0x1000_e010;
    c.g[A0][0] = 0x3;
    c.sw(c.g[V0][0] as u32, c.g[V1][0]);
    OC1123_ENABLE_DMAC.call(c, 0x0040_8eac)?;
    OC1123_DINTR.call(c, 0x0040_8eb4)?;
    c.g[V1][0] = 0x0fff_ffff;
    c.g[A0][0] = 0x1000_b010;
    c.g[V1][0] = c.g[S0][0] & c.g[V1][0];
    c.g[A1][0] = 0x1000_0000;
    // MADR = addr & 0x0fffffff
    c.sw(c.g[A0][0] as u32, c.g[V1][0]);
    c.g[A1][0] |= 0xb020;
    c.g[V1][0] = 0xffc0;
    c.g[A0][0] = 0x1000_0000;
    // QWC = 0xffc0 (one chunk)
    c.sw(c.g[A1][0] as u32, c.g[V1][0]);
    c.g[A0][0] |= 0xb000;
    c.g[V1][0] = 0x100;
    c.sw(c.g[A0][0] as u32, c.g[V1][0]);
    let intr_was_off = c.g[V0][0] == 0;
    c.g[V0][0] = 0x1000_0000;
    if !intr_was_off {
        c.cycles += 3;
        OC1123_EINTR.call(c, 0x0040_8efc)?;
        c.g[V0][0] = 0x1000_0000;
    }

    // Start the IPU CSC command (0x70000000 | 3 ... the DMA-driven form).
    c.cycles += 12;
    c.g[V1][0] = 0x7000_0000;
    c.g[V0][0] |= 0x2000;
    c.g[V1][0] |= 0x3ff;
    c.sw(c.g[V0][0] as u32, c.g[V1][0]);
    c.g[A2][0] = 0x4;
    c.g[A0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x858)).lw(c);
    c.g[A1][0] = sx(sp0);
    c.sw(sp0, c.g[A2][0]);
    OC1123_DISPATCH.call(c, 0x0040_8f24)?;
    c.g[A0][0] = Addr(sp0 + 0x24).lw(c);
    c.g[V1][0] = Addr(sp0 + 0x30).lw(c);

    // Wait until every chunk has been fed (cnt < n).
    loop {
        c.cycles += 7;
        c.g[V0][0] = Addr(sp0 + 0x20).lw(c);
        c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
        if c.g[V0][0] == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0040_8f30);
        }
    }

    // A handler stop is reported through libmpeg_Error.
    c.cycles += 2;
    let stopped = c.g[A0][0] != 0;
    c.g[A0][0] = c.g[S1][0];
    if stopped {
        c.cycles += 3;
        c.g[A1][0] = sx(0x004a_0000u32.wrapping_sub(0x7f28));
        OC1123_ERROR.call(c, 0x0040_8f60)?;
    }

    c.cycles += 2;
    c.g[V1][0] = 0x1000_2010;
    // Wait for the IPU to go idle.
    loop {
        c.cycles += 7;
        c.g[V0][0] = Addr(0x1000_2010).lw(c);
        if (c.g[V0][0] as i64) >= 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0040_8f68);
        }
    }

    c.cycles += 11;
    c.g[A0][0] = 0x3;
    OC1123_DISABLE_DMAC.call(c, 0x0040_8f8c)?;
    c.g[A1][0] = c.g[S2][0];
    c.g[A0][0] = 0x3;
    OC1123_REMOVE_HANDLER.call(c, 0x0040_8f98)?;
    c.g[RA][0] = c.ld(sp0 + 0x70);
    c.g[S2][0] = c.ld(sp0 + 0x60);
    c.g[S1][0] = c.ld(sp0 + 0x50);
    c.g[S0][0] = c.ld(sp0 + 0x40);
    frame.close(c);
    Ok(())
}

// IPU registers as the decoder sees them: command (write), control (busy and
// error bits) and the bit-stream reads.
#[cfg(test)]
pub(crate) const IPU_CMD: u32 = 0x1000_2000;

#[cfg(test)]
pub(crate) const IPU_CTRL: u32 = 0x1000_2010;

pub(crate) const CALLEE_DISPATCH_CALLBACK: Callee = Callee {
    addr: 0x0040_2c30,
    f: ee::s15::f_00402c30,
};

pub(crate) const CALLEE_SEQUENCE_HEADER: Callee = Callee {
    addr: 0x0040_3620,
    f: ee::s15::f_00403620,
};

pub(crate) const CALLEE_GET_BITS: Callee = Callee {
    addr: 0x0040_72e8,
    f: ee::s15::f_004072e8,
};

pub(crate) const CALLEE_NEXT_START_CODE: Callee = Callee {
    addr: 0x0040_7438,
    f: ee::s15::f_00407438,
};

pub(crate) const CALLEE_PICTURE_HEADER: Callee = Callee {
    addr: 0x0040_7630,
    f: ee::s15::f_00407630,
};

pub(crate) const CALLEE_GROUP_OF_PICTURES: Callee = Callee {
    addr: 0x0040_7ad0,
    f: ee::s15::f_00407ad0,
};

/// `lw reg, off(reg)` (sign-extended 32-bit load).
macro_rules! lw_at {
    ($c:ident, $r:ident, $off:expr) => {{
        let a = ($c.g[$r][0] as u32).wrapping_add($off);
        $c.lw(a)
    }};
}

/// `sd reg, off(sp)`.
macro_rules! sd_sp {
    ($c:ident, $off:expr, $reg:ident) => {{
        let v = $c.g[$reg][0];
        let a = sp_slot($c, $off);
        $c.sd(a, v);
    }};
}

/// `ld reg, off(sp)`.
macro_rules! ld_sp {
    ($c:ident, $off:expr, $reg:ident) => {{
        let a = sp_slot($c, $off);
        $c.g[$reg][0] = $c.ld(a);
    }};
}

/// The address `off(sp)`.
#[inline]
pub(crate) fn sp_slot(c: &Cpu, off: u32) -> u32 {
    sp(c).wrapping_add(off)
}

/// `void libmpeg_GetHeader(MpegDec* d)` (0x407520): scans the start codes of
/// the stream and parses each header: the sequence header (0x1b3), the group
/// of pictures (0x1b8), the picture (0x100, which also calls back), and stops at
/// the sequence end (0x1b7). Other codes are skipped.
pub fn libmpeg_get_header(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        c.g[SP][0] = sx(sp(c).wrapping_sub(0xa0));
        sd_sp!(c, 0x80, S6);
        sd_sp!(c, 0x70, S5);
        c.g[S6][0] = 5;
        sd_sp!(c, 0x60, S4);
        c.g[S5][0] = 0x1b3;
        sd_sp!(c, 0x50, S3);
        c.g[S4][0] = 0x100;
        sd_sp!(c, 0x40, S2);
        c.g[S3][0] = 0x1b7;
        sd_sp!(c, 0x30, S1);
        c.g[S2][0] = 0x1b8;
        sd_sp!(c, 0x20, S0);
        c.g[S1][0] = u64::MAX;
        sd_sp!(c, 0x90, RA);
        c.g[S0][0] = c.g[A0][0];
        loop {
            c.cycles += 8;
            c.g[A0][0] = c.g[S0][0];
            CALLEE_NEXT_START_CODE.call(c, 0x0040_7568)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = 0x20;
            CALLEE_GET_BITS.call(c, 0x0040_7574)?;
            let code = c.g[V0][0];
            c.g[V1][0] = code;
            let sequence = c.g[V1][0] == c.g[S5][0];
            c.g[V0][0] = (c.g[V1][0] < 0x1b4) as u64;
            if sequence {
                c.cycles += 4;
                c.g[A0][0] = c.g[S0][0];
                CALLEE_SEQUENCE_HEADER.call(c, 0x0040_75b8)?;
                event_or_continue(c, 0x0040_7560);
                continue;
            }
            c.cycles += 2;
            if c.g[V0][0] != 0 {
                c.cycles += 2;
                if c.g[V1][0] == c.g[S4][0] {
                    // A picture: its header, the callback, then the exit.
                    c.cycles += 13;
                    c.g[A0][0] = c.g[S0][0];
                    CALLEE_PICTURE_HEADER.call(c, 0x0040_75d8)?;
                    c.g[A0][0] = lw_at!(c, S0, 0x858);
                    c.g[A1][0] = c.g[SP][0];
                    let s = sp(c);
                    c.sw(s, c.g[S6][0]);
                    sd_sp!(c, 0x10, S1);
                    sd_sp!(c, 0x8, S1);
                    CALLEE_DISPATCH_CALLBACK.call(c, 0x0040_75f0)?;
                    ld_sp!(c, 0x10, V0);
                    ld_sp!(c, 0x8, V1);
                    let a830 = (c.g[S0][0] as u32).wrapping_add(0x830);
                    c.sd(a830, c.g[V0][0]);
                    let a828 = (c.g[S0][0] as u32).wrapping_add(0x828);
                    c.sd(a828, c.g[V1][0]);
                    c.g[V0][0] = lw_at!(c, S0, 0x150);
                    get_header_exit(c);
                    return Ok(());
                }
                c.cycles += 2;
                event_or_continue(c, 0x0040_7560);
                continue;
            }
            // V0 == 0: the stop code, the group of pictures, or an unknown one.
            c.cycles += 2;
            let stop = c.g[V1][0] == c.g[S3][0];
            c.g[V0][0] = 0;
            if stop {
                get_header_exit(c);
                return Ok(());
            }
            c.cycles += 2;
            if c.g[V1][0] == c.g[S2][0] {
                c.cycles += 4;
                c.g[A0][0] = c.g[S0][0];
                CALLEE_GROUP_OF_PICTURES.call(c, 0x0040_75c8)?;
                event_or_continue(c, 0x0040_7560);
                continue;
            }
            c.cycles += 2;
            event_or_continue(c, 0x0040_7560);
        }
    })
}

/// A loop back edge with an event check (the caller continues the loop).
#[inline]
pub(crate) fn event_or_continue(c: &mut Cpu, head: u32) {
    if event_due(c) {
        deliver_event_here(c, head);
    }
}

/// The epilogue of `GetHeader`: restores the saved registers and returns.
pub(crate) fn get_header_exit(c: &mut Cpu) {
    c.cycles += 10;
    ld_sp!(c, 0x90, RA);
    ld_sp!(c, 0x80, S6);
    ld_sp!(c, 0x70, S5);
    ld_sp!(c, 0x60, S4);
    ld_sp!(c, 0x50, S3);
    ld_sp!(c, 0x40, S2);
    ld_sp!(c, 0x30, S1);
    ld_sp!(c, 0x20, S0);
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(sp(c).wrapping_add(0xa0));
    c.pc = t;
}

// Direct-call targets of the decode and output chain (readable aliases).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::elf_image;
    use crate::difftest::fill;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    /// A machine with the game image loaded (jump tables, `.lit4`), `gp`
    /// set and `pc` at `entry` (the generated slot dispatches on it).
    pub(crate) fn oc383_machine(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = Rng(0x0383_0000_0000 ^ salt ^ (seed as u64) << 20);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = sx(GAME_GP);
        c.pc = entry;
        r
    }

    use crate::difftest::check_paths;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::Events;
    use crate::game::misc::tests::event_at;
    use crate::game::misc::tests::require_heads;
    use crate::game::seg::seg_2fe810::REM_PIO2F_TWO_OVER_PI;

    /// The generated body the tests compare against.
    pub(crate) const KERNEL_REM_PIO2F_GENERATED: GuestFn = ee::s15::f_0040ec58__generated;

    pub(crate) const KERNEL_REM_PIO2F_ENTRY: u32 = 0x0040_ec58;

    /// The x pieces, y[] (pre-filled) and a made-up `ipio2` table.
    pub(crate) const KERNEL_REM_PIO2F_X_AT: u32 = DATA + 0x24;

    pub(crate) const KERNEL_REM_PIO2F_Y_AT: u32 = DATA + 0x134;

    pub(crate) const KERNEL_REM_PIO2F_TABLE_AT: u32 = DATA + 0x404;

    /// The function's frame below the test stack.
    pub(crate) const KERNEL_REM_PIO2F_FRAME_AT: u32 =
        crate::difftest::SP - kernel_rem_pio2f_slot::SIZE;

    /// A machine with registers scrambled, the game image loaded (init_jk,
    /// PIo2, two_over_pi), gp set and pc at the entry.
    pub(crate) fn kernel_rem_pio2f_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x0040_ec58_0000 ^ salt ^ (seed as u64) << 20);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = sx(GAME_GP);
        c.pc = KERNEL_REM_PIO2F_ENTRY;
        r
    }

    /// One call: x pieces (float bits), e0, prec, the `ipio2` table, and a
    /// replacement for `init_jk[prec]` (its word written over in RAM).
    pub(crate) struct KernelRemPio2fCall {
        pub(crate) x: Vec<u32>,
        pub(crate) e0: i32,
        pub(crate) prec: i32,
        pub(crate) ipio2: u32,
        pub(crate) jk: Option<i32>,
    }

    /// Place `call`: y[] and the frame pre-filled with junk, the three words
    /// below the frame (`iq[-1..-3]`, read when jk is 0 or below) set from
    /// `below`, the arguments in a0-a3/t0/t1.
    pub(crate) fn kernel_rem_pio2f_place(
        c: &mut Cpu,
        r: &mut Rng,
        call: &KernelRemPio2fCall,
        below: [u32; 3],
    ) {
        fill(
            c,
            r,
            KERNEL_REM_PIO2F_FRAME_AT - 0x40,
            (kernel_rem_pio2f_slot::SIZE + 0x40) / 4,
        );
        for (i, w) in below.iter().enumerate() {
            c.bus
                .write32(KERNEL_REM_PIO2F_FRAME_AT - 4 * (i as u32 + 1), *w);
        }
        fill(c, r, KERNEL_REM_PIO2F_Y_AT, 4);
        for (i, w) in call.x.iter().enumerate() {
            c.bus.write32(KERNEL_REM_PIO2F_X_AT + 4 * i as u32, *w);
        }
        if let Some(jk) = call.jk {
            let at = KERNEL_REM_PIO2F_INIT_JK.wrapping_add((call.prec as u32) << 2);
            c.bus.write32(at, jk as u32);
        }
        c.g[A0][0] = sx(KERNEL_REM_PIO2F_X_AT);
        c.g[A1][0] = sx(KERNEL_REM_PIO2F_Y_AT);
        c.g[A2][0] = sx(call.e0 as u32);
        c.g[A3][0] = sx(call.x.len() as u32);
        c.g[T0][0] = sx(call.prec as u32);
        c.g[T1][0] = sx(call.ipio2);
    }

    /// A made-up `ipio2` table of chunks 1..=254 with `zeros` cleared.
    pub(crate) fn kernel_rem_pio2f_table(c: &mut Cpu, r: &mut Rng, first: u32, zeros: &[usize]) {
        for i in 0..64u32 {
            let v = if i == 0 {
                first
            } else {
                1 + r.next_u32() % 254
            };
            c.bus.write32(KERNEL_REM_PIO2F_TABLE_AT + 4 * i, v);
        }
        for &i in zeros {
            c.bus.write32(KERNEL_REM_PIO2F_TABLE_AT + 4 * i as u32, 0);
        }
    }

    /// The caller's x pieces: x[0] in 128..=255, the others 0..=255, the
    /// last non-zero, each times `scale`.
    pub(crate) fn kernel_rem_pio2f_pieces(r: &mut Rng, nx: usize, scale: f32) -> Vec<u32> {
        let mut x: Vec<u32> = (0..nx)
            .map(|i| {
                if i == 0 {
                    128 + r.next_u32() % 128
                } else {
                    r.next_u32() % 256
                }
            })
            .collect();
        if x[nx - 1] == 0 {
            x[nx - 1] = 1;
        }
        x.iter().map(|&v| (v as f32 * scale).to_bits()).collect()
    }

    /// A seeded call: precision 0-3, q0 = -5..2 (e0 - 3 mod 8), and an
    /// input kind: the caller's pieces with the game's two_over_pi table
    /// (kinds 0, 1), pieces that are multiples of 256 (a zero low chunk,
    /// kind 2), x = 1 with a made-up table whose chunks 1 (and 2)
    /// are zero (recomputation, kind 3), e0 below 3 (jv clamped, z >= 256,
    /// kind 4). `wide` picks a large jv and, for prec 3, init_jk[3] = 4..9
    /// instead of the 0 in the image. Every digit is independent of the
    /// others: the seed is `((((wide * 5 + kind) * 8 + residue) * 4 + prec)
    /// * 3 + nx) * 3 + below`.
    pub(crate) fn kernel_rem_pio2f_case(c: &mut Cpu, seed: u32) {
        let mut r = kernel_rem_pio2f_machine(c, seed, 0xec58);
        let prec = (seed / 9 % 4) as i32;
        let residue = (seed / 36 % 8) as i32;
        let kind = seed / 288 % 5;
        let wide = seed / 1440 % 2 == 1;
        let nx = 1 + (seed / 3 % 3) as usize;
        let below = match seed % 3 {
            0 => [0, 0, 1 + r.next_u32() % 255],
            1 => [0, 1 + r.next_u32() % 255, 1 + r.next_u32() % 255],
            _ => [
                1 + r.next_u32() % 255,
                1 + r.next_u32() % 255,
                1 + r.next_u32() % 255,
            ],
        };
        let jv = (if wide {
            2 + r.next_u32() % 12
        } else {
            r.next_u32() % 2
        }) as i32;
        let jk = if prec == 3 && wide {
            Some(4 + (r.next_u32() % 6) as i32)
        } else {
            None
        };
        let mut call = KernelRemPio2fCall {
            x: Vec::new(),
            e0: 3 + 8 * jv + residue,
            prec,
            ipio2: REM_PIO2F_TWO_OVER_PI,
            jk,
        };
        match kind {
            0 | 1 => call.x = kernel_rem_pio2f_pieces(&mut r, nx, 1.0),
            2 => call.x = kernel_rem_pio2f_pieces(&mut r, nx, 256.0),
            3 => {
                call.x = [1.0f32, 0.0, 0.0][..nx]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect();
                call.e0 = 3 + residue;
                call.ipio2 = KERNEL_REM_PIO2F_TABLE_AT;
                let first = 1 + r.next_u32() % 254;
                let zeros: &[usize] = if wide { &[1, 2][..] } else { &[1][..] };
                kernel_rem_pio2f_table(c, &mut r, first, zeros);
            }
            _ => {
                call.x = kernel_rem_pio2f_pieces(&mut r, nx, 1.0);
                call.e0 = -12 + 2 * residue;
            }
        }
        kernel_rem_pio2f_place(c, &mut r, &call, below);
    }

    /// `__kernel_rem_pio2f` over every precision, q0 class and input kind:
    /// the game's 2/pi table, recomputation with more terms, zero chunks,
    /// rounding up with the borrow, z >= 256, init_jk[3] as in the image.
    #[test]
    fn kernel_rem_pio2f_matches() {
        check(
            KERNEL_REM_PIO2F_GENERATED,
            kernel_rem_pio2f,
            2880,
            &|c, seed| kernel_rem_pio2f_case(c, seed),
        );
    }

    /// Short calls with init_jk[prec] = -1 (m < 0, no terms, z read from
    /// `q[-1]`, the chunk below the frame as `iq[jz-1]`), and prec 15 (the
    /// image's 0 after init_jk, an unknown precision):
    /// 0: prec 0, q0 = 1, ih = 1 (mask 0x7f), y[0] = -0: 273 cycles;
    /// 1: prec 1, q0 = 2, ih = 1 (mask 0x3f), both y negated: 287;
    /// 2: prec 3, q0 = 0, ih = 1 from iq[jz-1] >> 8, y negated: 265;
    /// 3: prec 3, q0 = -5, z >= 0.5 (ih = 2, no borrow), y negated: 270;
    /// 4: prec 3, q0 = -5, ih = 0: 255;
    /// 5: prec 0, e0 = -6 (jv clamped to 0, q0 = -14), ih = 2, z >= 256
    ///    split, one chunk scaled, jp < 0 sum, y[0] summed, negated: 315;
    /// 6: prec 15 (jk = 0), one term and one PIo2 product, no y: 330;
    /// 7: prec -2, no y: 238.
    #[test]
    fn kernel_rem_pio2f_short_paths_match() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = kernel_rem_pio2f_machine(c, seed, 0xec59);
            // (prec, init_jk patch, e0, z = q[-1], iq[-2])
            let (prec, jk, e0, z, iq2): (i32, Option<i32>, i32, f32, u32) = match seed % 8 {
                0 => (0, Some(-1), 9, 3.25, 0x1c5),
                1 => (1, Some(-1), 10, 3.375, 0xe1),
                2 => (3, Some(-1), 8, 3.25, 0x1ff),
                3 => (3, Some(-1), 3, 20.0, 0x11),
                4 => (3, Some(-1), 3, 8.0, 0x11),
                5 => (0, Some(-1), -6, 12288.0, 0x11),
                6 => (15, None, 3, 0.0, 0x11),
                _ => (-2, Some(-1), 3, 8.0, 0x11),
            };
            let call = KernelRemPio2fCall {
                x: vec![1.0f32.to_bits()],
                e0,
                prec,
                ipio2: REM_PIO2F_TWO_OVER_PI,
                jk,
            };
            kernel_rem_pio2f_place(c, &mut r, &call, [0x33, iq2, 0x55]);
            // q[-1] is fq[19], read as z when jz = -1.
            let q_minus_1 = KERNEL_REM_PIO2F_FRAME_AT + kernel_rem_pio2f_slot::Q - 4;
            c.bus.write32(q_minus_1, z.to_bits());
        };
        check_paths(
            KERNEL_REM_PIO2F_GENERATED,
            kernel_rem_pio2f,
            64,
            &[273, 287, 265, 270, 255, 315, 330, 238],
            &setup,
        );
    }

    /// The main paths, pinned with the generated body's cycle totals: one
    /// seed per precision, input kind, table width, piece count, chunk
    /// shape and q0 class (see `kernel_rem_pio2f_case`).
    #[test]
    fn kernel_rem_pio2f_paths_match() {
        const SEEDS: [u32; 16] = [
            36, 81, 126, 171, 72, 432, 792, 864, 1224, 1854, 21, 24, 19, 20, 180, 252,
        ];
        const TOTALS: [u64; 16] = [
            1150, 2069, 2084, 775, 1320, 1320, 1284, 1009, 1131, 2621, 2228, 2366, 2205, 2205,
            1150, 1166,
        ];
        check_paths(
            KERNEL_REM_PIO2F_GENERATED,
            kernel_rem_pio2f,
            SEEDS.len() as u32,
            &TOTALS,
            &|c, seed| kernel_rem_pio2f_case(c, SEEDS[seed as usize]),
        );
    }

    /// The event-test calls (x = 1, 0, 0 with a made-up table, so the
    /// paths are known): 0: prec 2, q0 = 1, chunks 1 and 2 zero (three more
    /// terms, the zero scan, two chopped chunks); 1: prec 0, q0 = -5,
    /// z = 0.5 (ih = 2) and chunk 4 zero (the borrow loop's three arms);
    /// 2: prec 3 with init_jk[3] = 4 and ih = 2 (both prec-3 passes).
    pub(crate) fn kernel_rem_pio2f_event_call(c: &mut Cpu, seed: u32, base: u32) {
        let mut r = kernel_rem_pio2f_machine(c, seed, 0xec5a);
        let mut t = Rng(0x0040_ec58 + base as u64);
        let (prec, jk, e0, first, zeros): (i32, Option<i32>, i32, u32, &[usize]) = match base {
            0 => (2, None, 9, 0x55, &[1, 2][..]),
            1 => (0, None, 3, 0x70, &[4][..]),
            _ => (3, Some(4), 3, 0x51, &[][..]),
        };
        kernel_rem_pio2f_table(c, &mut t, first, zeros);
        let call = KernelRemPio2fCall {
            x: [1.0f32, 0.0, 0.0].iter().map(|v| v.to_bits()).collect(),
            e0,
            prec,
            ipio2: KERNEL_REM_PIO2F_TABLE_AT,
            jk,
        };
        kernel_rem_pio2f_place(c, &mut r, &call, [0x33, 0x44, 0x55]);
    }

    thread_local! {
        /// The back-edge checks of a spied run: (loop head, cycles).
        static KERNEL_REM_PIO2F_CHECKS: std::cell::RefCell<Vec<(u32, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
        /// Per event-test call: each loop head once, with the cycles of its
        /// first back-edge check after entering at cycle 1000.
        static KERNEL_REM_PIO2F_HEADS: std::cell::RefCell<Vec<Vec<(u32, u64)>>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Event hook that notes every back-edge check and delivers nothing.
    pub(crate) fn kernel_rem_pio2f_note_check(c: &mut Cpu) -> bool {
        assert!(
            c.cycles < crate::difftest::CYCLE_BUDGET,
            "runaway at {:#x}",
            c.pc
        );
        KERNEL_REM_PIO2F_CHECKS.with(|v| v.borrow_mut().push((c.pc, c.cycles)));
        c.next_event = 0;
        false
    }

    /// The loop heads of event-test call `base` and the cycle offset (from
    /// 1000) of each one's first back-edge check, from a spied generated
    /// run (the paths do not depend on the scrambled registers or junk).
    pub(crate) fn kernel_rem_pio2f_heads(base: u32) -> Vec<(u32, u64)> {
        let cached = KERNEL_REM_PIO2F_HEADS.with(|h| h.borrow().get(base as usize).cloned());
        if let Some(heads) = cached {
            return heads;
        }
        let mut all = Vec::new();
        for b in 0..3 {
            let mut c = crate::difftest::fresh();
            kernel_rem_pio2f_event_call(&mut c, 0, b);
            let _ = event_at(&mut c, KERNEL_REM_PIO2F_ENTRY, 0, 2);
            KERNEL_REM_PIO2F_CHECKS.with(|v| v.borrow_mut().clear());
            c.hooks.event = kernel_rem_pio2f_note_check;
            c.next_event = 0;
            KERNEL_REM_PIO2F_GENERATED(&mut c);
            let checks = KERNEL_REM_PIO2F_CHECKS.with(|v| std::mem::take(&mut *v.borrow_mut()));
            let mut heads: Vec<(u32, u64)> = Vec::new();
            for (pc, cycles) in checks {
                if !heads.iter().any(|&(h, _)| h == pc) {
                    heads.push((pc, cycles - 1000));
                }
            }
            all.push(heads);
        }
        KERNEL_REM_PIO2F_HEADS.with(|h| *h.borrow_mut() = all.clone());
        all[base as usize].clone()
    }

    /// Seeds per event-test call: two modes per targeted head.
    pub(crate) const KERNEL_REM_PIO2F_EVENT_SLOTS: u32 = 32;

    /// An event-test call with the first event due at the first back-edge
    /// check of one loop head in turn, unwinding (even slots) or not.
    pub(crate) fn kernel_rem_pio2f_events_setup(c: &mut Cpu, seed: u32) -> Events {
        let base = seed / KERNEL_REM_PIO2F_EVENT_SLOTS % 3;
        let slot = seed % KERNEL_REM_PIO2F_EVENT_SLOTS;
        let heads = kernel_rem_pio2f_heads(base);
        kernel_rem_pio2f_event_call(c, seed, base);
        let (_, at) = heads[(slot / 2) as usize % heads.len()];
        event_at(c, KERNEL_REM_PIO2F_ENTRY, at, slot % 2)
    }

    driven!(kernel_rem_pio2f_gen_driven, KERNEL_REM_PIO2F_GENERATED);

    driven!(kernel_rem_pio2f_hand_driven, kernel_rem_pio2f);

    /// `__kernel_rem_pio2f` with the first event at each of its 20 loop
    /// heads (resumes expected: none, every loop is structured).
    #[test]
    fn kernel_rem_pio2f_events() {
        use kernel_rem_pio2f_head as h;
        let seeds = 3 * KERNEL_REM_PIO2F_EVENT_SLOTS;
        check_events(
            kernel_rem_pio2f_gen_driven,
            kernel_rem_pio2f_hand_driven,
            seeds,
            &kernel_rem_pio2f_events_setup,
        );
        require_heads(
            KERNEL_REM_PIO2F_GENERATED,
            seeds,
            &[
                h::FILL_F,
                h::Q_TERM,
                h::Q_DOT,
                h::RECOMPUTE,
                h::DISTILL,
                h::CARRY,
                h::ZERO_SCAN,
                h::K_SCAN,
                h::NEW_TERM,
                h::NEW_DOT,
                h::CHOP,
                h::SCALE,
                h::FQ_TERM,
                h::FQ_DOT,
                h::SUM0,
                h::SUM12,
                h::SUM12_TAIL,
                h::FOLD3_PASS1,
                h::FOLD3_PASS2,
                h::SUM3,
            ],
            &kernel_rem_pio2f_events_setup,
        );
    }

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    use crate::difftest::check_lohi;

    // ------------------------------------------------------------------
    // libmpeg_SequenceHeader

    // ------------------------------------------------------------------
    // libmpeg_SetupMacroblock

    // ------------------------------------------------------------------
    // libmpeg_SetupPredBlock

    // ------------------------------------------------------------------
    // libmpeg_WaitBdec

    /// Gate word of this module's fakes (the magic at `OC1117_CTRL` in the machine's RAM).
    pub(crate) const OC1117_CTRL: u32 = DATA + 0x0b_4000;

    pub(crate) const OC1117_MAGIC: u32 = 0x1117_6e5a;

    /// The MPEG state and its decoder in the test machine.
    pub(crate) const OC1117_MPEG: u32 = DATA + 0x0b_0000;

    pub(crate) const OC1117_DEC: u32 = DATA + 0x0b_2000;

    pub(crate) static OC1117_PREV_ERROR: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1117_PREV_OUTPUT_FRAME: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1117_PREV_FIELD_PAIR: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1117_PREV_DISPATCH: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1117_PREV_PRINTF: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1117_PREV_SPRINTF: AtomicUsize = AtomicUsize::new(0);

    /// A gated fake's answer: return at once, with `v0` zero.
    pub(crate) fn oc1117_leaf(c: &mut Cpu) {
        c.g[V0][0] = 0;
        crate::abi::ret(c);
    }

    macro_rules! oc1117_gated {
        ($name:ident, $prev:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1117_CTRL) != OC1117_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                oc1117_leaf(c)
            }
        };
    }

    oc1117_gated!(
        oc1117_fake_error,
        OC1117_PREV_ERROR,
        ee::s15::f_004034a8__generated
    );

    oc1117_gated!(
        oc1117_fake_output_frame,
        OC1117_PREV_OUTPUT_FRAME,
        ee::s15::f_004086c0__generated
    );

    oc1117_gated!(
        oc1117_fake_field_pair,
        OC1117_PREV_FIELD_PAIR,
        ee::s15::f_004087d0__generated
    );

    oc1117_gated!(
        oc1117_fake_dispatch,
        OC1117_PREV_DISPATCH,
        ee::s15::f_00402c30__generated
    );

    oc1117_gated!(
        oc1117_fake_printf,
        OC1117_PREV_PRINTF,
        ee::s15::f_00425c60__generated
    );

    oc1117_gated!(
        oc1117_fake_sprintf,
        OC1117_PREV_SPRINTF,
        ee::s15::f_00417828__generated
    );

    /// Hooks this module's gated fakes into the override slots (once per process).
    pub(crate) fn oc1117_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004034A8),
            oc1117_fake_error,
            &OC1117_PREV_ERROR,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004086C0),
            oc1117_fake_output_frame,
            &OC1117_PREV_OUTPUT_FRAME,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004087D0),
            oc1117_fake_field_pair,
            &OC1117_PREV_FIELD_PAIR,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00402C30),
            oc1117_fake_dispatch,
            &OC1117_PREV_DISPATCH,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00425C60),
            oc1117_fake_printf,
            &OC1117_PREV_PRINTF,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc1117_fake_sprintf,
            &OC1117_PREV_SPRINTF,
        );
    }

    /// `Errorf`: the `sprintf` into the stack buffer, then `libmpeg_Error`
    /// with the decoder and the buffer.
    #[test]
    fn libmpeg_errorf_matches() {
        oc1117_install_fakes();
        check(
            ee::s15::f_00403470__generated,
            libmpeg_errorf,
            100,
            &|c, seed| {
                let _ = machine(c, seed, 0x403470, 0);
                c.bus.write32(OC1117_CTRL, OC1117_MAGIC);
                c.g[A0][0] = sx(OC1117_DEC);
                c.g[A1][0] = sx(OC1117_MPEG + 0x100);
                c.pc = 0x0040_3470;
            },
        );
    }

    /// Gate word of this module's callee fakes (in the machine's RAM): with it
    /// unset every fake runs the body it replaced.
    pub(crate) const OC1120_CTRL: u32 = DATA + 0xf_9000;

    pub(crate) const OC1120_MAGIC: u32 = 0x1120_c0de;

    /// Mailbox of fake `k`: call count, 8 results, 8 side stores, two outputs.
    pub(crate) const OC1120_MB: u32 = OC1120_CTRL + 0x100;

    pub(crate) const OC1120_MB_SIZE: u32 = 0x80;

    /// The decoder state (`dec`) and the picture record of the fixtures.
    pub(crate) const OC1120_DEC: u32 = DATA + 0x2000;

    /// `dec[0x11c]`: the error flag the callees may set.
    pub(crate) const OC1120_ERR: u32 = 0x11c;

    /// The index of each fake's mailbox.
    pub(crate) const K_SLICE_HEADER: u32 = 0;

    pub(crate) const K_WAIT_BDEC: u32 = 1;

    pub(crate) const K_SHOW_BITS: u32 = 2;

    pub(crate) const K_MB_INCREMENT: u32 = 3;

    pub(crate) const K_ERRORF: u32 = 4;

    pub(crate) const K_DECODE_MB: u32 = 5;

    pub(crate) const K_SKIPPED_MB: u32 = 6;

    pub(crate) const K_SETUP_MB: u32 = 7;

    pub(crate) const K_ADD_PRED: u32 = 8;

    pub(crate) const K_GET_BITS: u32 = 9;

    pub(crate) const K_MV1: u32 = 10;

    pub(crate) const K_MV2: u32 = 11;

    pub(crate) const K_CLEAR: u32 = 12;

    pub(crate) const K_71F8: u32 = 13;

    pub(crate) const K_MB_TYPE: u32 = 14;

    pub(crate) const K_BLOCK_WAIT: u32 = 15;

    pub(crate) const K_IPU_COMMAND: u32 = 16;

    pub(crate) const K_DINTR: u32 = 17;

    pub(crate) const K_EINTR: u32 = 18;

    pub(crate) const K_CSC_DMA: u32 = 19;

    pub(crate) const K_CSC: u32 = 20;

    pub(crate) const K_DISPATCH: u32 = 21;

    pub(crate) const K_ENABLE_DMAC: u32 = 22;

    pub(crate) const K_DISABLE_DMAC: u32 = 23;

    pub(crate) const K_REMOVE_HANDLER: u32 = 24;

    pub(crate) const K_ADD_HANDLER: u32 = 25;

    /// A callee fake: logs the call (every register, cycles, target), then
    /// takes its result from the mailbox's next entry (zero-extended like the
    /// plain fakes), optionally stores the entry's side word minus one to
    /// `a0[0x11c]` (0: no store) and, for `SliceHeader`, the two output words
    /// through `a2` and `a3`.
    pub(crate) fn oc1120_fake(c: &mut Cpu, addr: u32, k: u32, side: bool, outs: bool) {
        let a0 = c.g[A0][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let mb = OC1120_MB + OC1120_MB_SIZE * k;
        let n = c.bus.read32(mb);
        c.bus.write32(mb, n + 1);
        let i = 4 * (n % 8);
        let result = c.bus.read32(mb + 4 + i);
        c.g[V0][0] = result as u64;
        if side {
            let s = c.bus.read32(mb + 0x24 + i);
            if s != 0 {
                c.bus.write32(a0 + OC1120_ERR, s - 1);
            }
        }
        if outs {
            let (o0, o1) = (c.bus.read32(mb + 0x44), c.bus.read32(mb + 0x48));
            c.bus.write32(a2, o0);
            c.bus.write32(a3, o1);
        }
    }

    macro_rules! oc1120_fakes {
        ($(($fake:ident, $addr:expr, $slot:ident, $gen:ident, $k:expr, $side:expr, $outs:expr)),* $(,)?) => {
            $(
                pub(crate) fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1120_CTRL) != OC1120_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ee::s15::$gen);
                    }
                    oc1120_fake(c, $addr, $k, $side, $outs)
                }
            )*

            /// Put every fake in its override slot (each once per process).
            pub(crate) fn oc1120_install_fakes() {
                $( fakes::hook(addr_of_mut!(ee::s15::$slot), $fake, fakes::prev_cell($fake)); )*
            }
        };
    }

    oc1120_fakes!(
        (
            oc1120_fake_slice_header,
            0x004061e8,
            OVERRIDE_004061E8,
            f_004061e8__generated,
            K_SLICE_HEADER,
            false,
            true
        ),
        (
            oc1120_fake_wait_bdec,
            0x00405b70,
            OVERRIDE_00405B70,
            f_00405b70__generated,
            K_WAIT_BDEC,
            false,
            false
        ),
        (
            oc1120_fake_show_bits,
            0x004070f0,
            OVERRIDE_004070F0,
            f_004070f0__generated,
            K_SHOW_BITS,
            true,
            false
        ),
        (
            oc1120_fake_mb_increment,
            0x00405fb8,
            OVERRIDE_00405FB8,
            f_00405fb8__generated,
            K_MB_INCREMENT,
            true,
            false
        ),
        (
            oc1120_fake_errorf,
            0x004034a8,
            OVERRIDE_004034A8,
            f_004034a8__generated,
            K_ERRORF,
            false,
            false
        ),
        (
            oc1120_fake_decode_mb,
            0x004065d0,
            OVERRIDE_004065D0,
            f_004065d0__generated,
            K_DECODE_MB,
            false,
            false
        ),
        (
            oc1120_fake_skipped_mb,
            0x00406510,
            OVERRIDE_00406510,
            f_00406510__generated,
            K_SKIPPED_MB,
            false,
            false
        ),
        (
            oc1120_fake_setup_mb,
            0x00403e00,
            OVERRIDE_00403E00,
            f_00403e00__generated,
            K_SETUP_MB,
            false,
            false
        ),
        (
            oc1120_fake_add_pred,
            0x00404b78,
            OVERRIDE_00404B78,
            f_00404b78__generated,
            K_ADD_PRED,
            false,
            false
        ),
        (
            oc1120_fake_get_bits,
            0x004072e8,
            OVERRIDE_004072E8,
            f_004072e8__generated,
            K_GET_BITS,
            false,
            false
        ),
        (
            oc1120_fake_mv1,
            0x00406ca0,
            OVERRIDE_00406CA0,
            f_00406ca0__generated,
            K_MV1,
            true,
            false
        ),
        (
            oc1120_fake_mv2,
            0x00406b00,
            OVERRIDE_00406B00,
            f_00406b00__generated,
            K_MV2,
            true,
            false
        ),
        (
            oc1120_fake_clear,
            0x00408af8,
            OVERRIDE_00408AF8,
            f_00408af8__generated,
            K_CLEAR,
            false,
            false
        ),
        (
            oc1120_fake_71f8,
            0x004071f8,
            OVERRIDE_004071F8,
            f_004071f8__generated,
            K_71F8,
            false,
            false
        ),
        (
            oc1120_fake_mb_type,
            0x00406f78,
            OVERRIDE_00406F78,
            f_00406f78__generated,
            K_MB_TYPE,
            false,
            false
        ),
        (
            oc1120_fake_block_wait,
            0x00406e20,
            OVERRIDE_00406E20,
            f_00406e20__generated,
            K_BLOCK_WAIT,
            true,
            false
        ),
        (
            oc1120_fake_ipu_command,
            0x00406df0,
            OVERRIDE_00406DF0,
            f_00406df0__generated,
            K_IPU_COMMAND,
            false,
            false
        ),
        (
            oc1120_fake_dintr,
            0x0042c078,
            OVERRIDE_0042C078,
            f_0042c078__generated,
            K_DINTR,
            false,
            false
        ),
        (
            oc1120_fake_eintr,
            0x0042c0c0,
            OVERRIDE_0042C0C0,
            f_0042c0c0__generated,
            K_EINTR,
            false,
            false
        ),
        (
            oc1120_fake_csc_dma,
            0x00408df0,
            OVERRIDE_00408DF0,
            f_00408df0__generated,
            K_CSC_DMA,
            false,
            false
        ),
        (
            oc1120_fake_csc,
            0x00408b80,
            OVERRIDE_00408B80,
            f_00408b80__generated,
            K_CSC,
            false,
            false
        ),
        (
            oc1120_fake_dispatch,
            0x00402c30,
            OVERRIDE_00402C30,
            f_00402c30__generated,
            K_DISPATCH,
            false,
            false
        ),
        (
            oc1120_fake_enable_dmac,
            0x004249b8,
            OVERRIDE_004249B8,
            f_004249b8__generated,
            K_ENABLE_DMAC,
            false,
            false
        ),
        (
            oc1120_fake_disable_dmac,
            0x00424950,
            OVERRIDE_00424950,
            f_00424950__generated,
            K_DISABLE_DMAC,
            false,
            false
        ),
        (
            oc1120_fake_remove_handler,
            0x00423ad0,
            OVERRIDE_00423AD0,
            f_00423ad0__generated,
            K_REMOVE_HANDLER,
            false,
            false
        ),
        (
            oc1120_fake_add_handler,
            0x00423ac0,
            OVERRIDE_00423AC0,
            f_00423ac0__generated,
            K_ADD_HANDLER,
            false,
            false
        ),
    );

    /// A machine with the fakes on and every mailbox cleared.
    pub(crate) fn oc1120_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc1120_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC1120_CTRL, OC1120_MAGIC);
        for k in 0..26 {
            for w in 0..0x20 {
                c.bus.write32(OC1120_MB + OC1120_MB_SIZE * k + 4 * w, 0);
            }
        }
        r
    }

    /// Fill fake `k`'s eight (result, side) entries from `f(i)`.
    pub(crate) fn oc1120_mb(c: &mut Cpu, k: u32, mut f: impl FnMut(u32) -> (u32, u32)) {
        let mb = OC1120_MB + OC1120_MB_SIZE * k;
        for i in 0..8 {
            let (result, side) = f(i);
            c.bus.write32(mb + 4 + 4 * i, result);
            c.bus.write32(mb + 0x24 + 4 * i, side);
        }
    }

    /// The two output words `SliceHeader` stores (mbAddress, mbIncrement).
    pub(crate) fn oc1120_mb_outs(c: &mut Cpu, k: u32, o0: u32, o1: u32) {
        let mb = OC1120_MB + OC1120_MB_SIZE * k;
        c.bus.write32(mb + 0x44, o0);
        c.bus.write32(mb + 0x48, o1);
    }

    /// `true` for about `num` in `den` draws.
    pub(crate) fn oc1120_chance(r: &mut Rng, num: u32, den: u32) -> bool {
        r.next_u32() % den < num
    }

    /// How many different cycle totals the generated body reaches over the
    /// seeds (each total is a different path through the function).
    pub(crate) fn oc1120_paths(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> usize {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        seen.len()
    }

    // ------------------------------------------------------------------
    // libmpeg_DecodeSlice

    /// `SliceHeader` returns 0 (rarely an error) and stores the first
    /// macroblock address (0..n+1) and increment (0..3); then each macroblock
    /// draws its callee results (success 4 in 5), `ShowBits` and
    /// `GetMbIncrement` may flag an error in `dec[0x11c]`.
    pub(crate) fn oc1120_slice_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1120_machine(c, seed, 0x406318, 14);
        fill(c, &mut r, OC1120_DEC, 0x440);
        let n = 1 + seed % 5;
        c.bus.write32(OC1120_DEC + 0x810, seed / 5 % 2);
        let abort = if seed / 10 % 3 == 0 {
            1 + r.next_u32() % 9
        } else {
            0
        };
        c.bus.write32(OC1120_DEC + 0x10a0, abort);
        oc1120_mb(c, K_SLICE_HEADER, |_| {
            (
                if oc1120_chance(&mut r, 1, 6) {
                    1 + r.next_u32() % 4
                } else {
                    0
                },
                0,
            )
        });
        let (a, inc) = (r.next_u32() % (n + 2), r.next_u32() % 4);
        oc1120_mb_outs(c, K_SLICE_HEADER, a, inc);
        oc1120_mb(c, K_WAIT_BDEC, |_| (oc1120_chance(&mut r, 4, 5) as u32, 0));
        oc1120_mb(c, K_SHOW_BITS, |_| {
            let side = [0, 0, 0, 1, 2][(r.next_u32() % 5) as usize];
            (oc1120_chance(&mut r, 4, 5) as u32, side)
        });
        oc1120_mb(c, K_MB_INCREMENT, |_| {
            let side = [0, 0, 0, 1, 2][(r.next_u32() % 5) as usize];
            ([0, 1, 1, 2, 3][(r.next_u32() % 5) as usize], side)
        });
        oc1120_mb(c, K_DECODE_MB, |_| (oc1120_chance(&mut r, 5, 6) as u32, 0));
        oc1120_mb(c, K_SKIPPED_MB, |_| (oc1120_chance(&mut r, 5, 6) as u32, 0));
        oc1120_mb(c, K_SETUP_MB, |_| (oc1120_chance(&mut r, 5, 6) as u32, 0));
        c.g[A0][0] = OC1120_DEC as u64;
        c.g[A1][0] = n as u64;
        c.pc = 0x0040_6318;
    }

    /// Slice-header error, the loop ending by count, a failed `WaitBdec`
    /// (with and without the abort flag), `ShowBits` zero or flagged, the
    /// increment read (and its flag), a macroblock past the end, coded and
    /// skipped macroblocks failing or not, setup failing, and the
    /// `AddPredAndStore` call from the second macroblock on.
    #[test]
    fn libmpeg_decode_slice_matches() {
        oc1120_install_fakes();
        check_lohi(
            ee::s15::f_00406318__generated,
            libmpeg_decode_slice,
            600,
            &oc1120_slice_setup,
        );
        let paths = oc1120_paths(ee::s15::f_00406318__generated, 600, &oc1120_slice_setup);
        assert!(paths >= 10, "only {paths} paths");
    }

    // ------------------------------------------------------------------
    // libmpeg_DecodeMacroblock

    // ------------------------------------------------------------------
    // libmpeg_CopyOutputRaw

    // ------------------------------------------------------------------
    // libmpeg_ConvertPictureCsc

    /// Gate of the callee fakes: they answer only while this word holds
    /// `OC1123_MAGIC` (otherwise the bodies they replaced run).
    pub(crate) const OC1123_CTRL: u32 = DATA + 0x0079_0000;

    pub(crate) const OC1123_MAGIC: u32 = 0x1123_c0de;

    /// The DIntr result the fake returns (0 or not), and the stop flag the
    /// chunk-handler fake leaves in the transfer state.
    pub(crate) const OC1123_INTR: u32 = DATA + 0x0079_0010;

    pub(crate) const OC1123_STOP: u32 = DATA + 0x0079_0018;

    /// The mpeg system state (its +0x858 field is the dispatch object).
    pub(crate) const OC1123_MPEG: u32 = DATA + 0x0079_4000;

    pub(crate) const OC1123_OBJ: u32 = DATA + 0x0079_5000;

    pub(crate) fn oc1123_gated(c: &mut Cpu) -> bool {
        c.bus.read32(OC1123_CTRL) == OC1123_MAGIC
    }

    /// A callee fake that logs the call and returns (gate on), or runs the
    /// body it replaced (gate off).
    macro_rules! oc1123_fake {
        ($name:ident, $target:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if !oc1123_gated(c) {
                    return fakes::fall_back(c, fakes::prev_cell($name), $generated);
                }
                fakes::fake_call(c, $target);
            }
        };
    }

    oc1123_fake!(
        oc1123_fake_sprintf,
        0x0041_7828,
        ee::s15::f_00417828__generated
    );

    oc1123_fake!(
        oc1123_fake_error,
        0x0040_34a8,
        ee::s15::f_004034a8__generated
    );

    oc1123_fake!(
        oc1123_fake_eintr,
        0x0042_c0c0,
        ee::s15::f_0042c0c0__generated
    );

    oc1123_fake!(
        oc1123_fake_ipu_command,
        0x0040_6df0,
        ee::s15::f_00406df0__generated
    );

    oc1123_fake!(
        oc1123_fake_enable,
        0x0042_49b8,
        ee::s15::f_004249b8__generated
    );

    oc1123_fake!(
        oc1123_fake_disable,
        0x0042_4950,
        ee::s15::f_00424950__generated
    );

    oc1123_fake!(
        oc1123_fake_remove,
        0x0042_3ad0,
        ee::s15::f_00423ad0__generated
    );

    /// DIntr: returns the state the test put in OC1123_INTR (zero included).
    pub(crate) fn oc1123_fake_dintr(c: &mut Cpu) {
        if !oc1123_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1123_fake_dintr),
                ee::s15::f_0042c078__generated,
            );
        }
        let state = c.bus.read32(OC1123_INTR);
        fakes::fake_call(c, 0x0042_c078);
        c.g[V0][0] = state as u64;
    }

    /// AddDmacHandler: the chunk handler is never run; the transfer state
    /// (a3) is left as if every chunk was fed, with the stop flag from the test.
    pub(crate) fn oc1123_fake_add_handler(c: &mut Cpu) {
        if !oc1123_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1123_fake_add_handler),
                ee::s15::f_00423ac0__generated,
            );
        }
        let state = c.g[A3][0] as u32;
        let n = c.bus.read32(state + 0x10);
        let stop = c.bus.read32(OC1123_STOP);
        fakes::fake_call(c, 0x0042_3ac0);
        c.bus.write32(state, n);
        c.bus.write32(state + 4, stop);
    }

    /// DispatchCallback: the DMA the caller started has finished (CHCR's STR
    /// bit is cleared, the way the IPU would clear it), and the IPU is idle:
    /// the CSC command has no input in the test machine, so BUSY would stay
    /// set. A CTRL write with RST (bit 30) resets the IPU and clears BUSY.
    pub(crate) fn oc1123_fake_dispatch(c: &mut Cpu) {
        if !oc1123_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1123_fake_dispatch),
                ee::s15::f_00402c30__generated,
            );
        }
        fakes::fake_call(c, 0x0040_2c30);
        c.sw(0x1000_b000, 0);
        c.sw(0x1000_2010, 1u64 << 30);
    }

    pub(crate) fn oc1123_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc1123_fake_sprintf,
            fakes::prev_cell(oc1123_fake_sprintf),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004034A8),
            oc1123_fake_error,
            fakes::prev_cell(oc1123_fake_error),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0042C078),
            oc1123_fake_dintr,
            fakes::prev_cell(oc1123_fake_dintr),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0042C0C0),
            oc1123_fake_eintr,
            fakes::prev_cell(oc1123_fake_eintr),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00406DF0),
            oc1123_fake_ipu_command,
            fakes::prev_cell(oc1123_fake_ipu_command),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00402C30),
            oc1123_fake_dispatch,
            fakes::prev_cell(oc1123_fake_dispatch),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00423AC0),
            oc1123_fake_add_handler,
            fakes::prev_cell(oc1123_fake_add_handler),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00423AD0),
            oc1123_fake_remove,
            fakes::prev_cell(oc1123_fake_remove),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004249B8),
            oc1123_fake_enable,
            fakes::prev_cell(oc1123_fake_enable),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00424950),
            oc1123_fake_disable,
            fakes::prev_cell(oc1123_fake_disable),
        );
    }

    #[test]
    fn oc1123_ipu_csc_dma_matches() {
        oc1123_install_fakes();
        check(
            ee::s15::f_00408df0__generated,
            oc1123_ipu_csc_dma,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x1123_0005, 2);
                c.pc = 0x0040_8df0;
                c.bus.write32(OC1123_CTRL, OC1123_MAGIC);
                let intr = if seed % 2 == 0 { 0 } else { r.next_u32() | 0x1 };
                c.bus.write32(OC1123_INTR, intr);
                // The chunk handler reports a stop on a fifth of the seeds.
                c.bus
                    .write32(OC1123_STOP, if seed % 5 == 0 { 1 } else { 0 });
                c.bus.write32(OC1123_MPEG + 0x858, OC1123_OBJ);
                c.g[A0][0] = sx(OC1123_MPEG);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32() % 0x2000);
            },
        );
    }

    use super::ee;

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// The gate word of this module's fakes, the mailbox of answers (one per
    /// logged call, in order) and the word answered once the mailbox is used up
    /// (so every loop of the callers ends).
    pub(crate) const GATE: u32 = DATA + 0x20_0000;

    pub(crate) const MAGIC: u32 = 0x1591_c0de;

    pub(crate) const TAIL: u32 = GATE + 0x08;

    pub(crate) const MBOX: u32 = GATE + 0x100;

    pub(crate) const MBOX_LEN: usize = 40;

    pub(crate) static PREV_CALLBACK: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_NEXT_START: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_FLUSH: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_GET_BITS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_SHOW_BITS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_SEQUENCE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_GROUP: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_PICTURE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_DISPATCH: AtomicUsize = AtomicUsize::new(0);

    /// Log the call (returning to `ra`) and answer the next mailbox word in v0.
    pub(crate) fn oc1591_answer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let result = if (n as usize) < MBOX_LEN {
            c.bus.read32(MBOX + 4 * n)
        } else {
            c.bus.read32(TAIL)
        };
        fakes::fake_call(c, target);
        c.g[V0][0] = result as u64;
    }

    /// The host callback: logs the call and makes the IPU idle and its command
    /// word ready, so every poll loop ends.
    pub(crate) fn oc1591_fake_callback(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_CALLBACK, ee::s15::f_00402c80__generated);
        }
        fakes::fake_call(c, 0x0040_2c80);
        c.bus.write32(IPU_CTRL, 0);
        c.bus.write64(IPU_CMD, 5);
    }

    pub(crate) fn oc1591_fake_next_start(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_NEXT_START, ee::s15::f_00407438__generated);
        }
        oc1591_answer(c, 0x0040_7438);
    }

    pub(crate) fn oc1591_fake_flush(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_FLUSH, ee::s15::f_004071f8__generated);
        }
        oc1591_answer(c, 0x0040_71f8);
    }

    pub(crate) fn oc1591_fake_get_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_GET_BITS, ee::s15::f_004072e8__generated);
        }
        oc1591_answer(c, 0x0040_72e8);
    }

    pub(crate) fn oc1591_fake_show_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_SHOW_BITS, ee::s15::f_004070f0__generated);
        }
        oc1591_answer(c, 0x0040_70f0);
    }

    pub(crate) fn oc1591_fake_sequence(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_SEQUENCE, ee::s15::f_00403620__generated);
        }
        oc1591_answer(c, 0x0040_3620);
    }

    pub(crate) fn oc1591_fake_group(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_GROUP, ee::s15::f_00407ad0__generated);
        }
        oc1591_answer(c, 0x0040_7ad0);
    }

    pub(crate) fn oc1591_fake_picture(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_PICTURE, ee::s15::f_00407630__generated);
        }
        oc1591_answer(c, 0x0040_7630);
    }

    pub(crate) fn oc1591_fake_dispatch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_DISPATCH, ee::s15::f_00402c30__generated);
        }
        oc1591_answer(c, 0x0040_2c30);
    }

    /// Hook this module's fakes into their override slots (once per process).
    pub(crate) fn oc1591_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00402C80),
            oc1591_fake_callback,
            &PREV_CALLBACK,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00407438),
            oc1591_fake_next_start,
            &PREV_NEXT_START,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004071F8),
            oc1591_fake_flush,
            &PREV_FLUSH,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004072E8),
            oc1591_fake_get_bits,
            &PREV_GET_BITS,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004070F0),
            oc1591_fake_show_bits,
            &PREV_SHOW_BITS,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00403620),
            oc1591_fake_sequence,
            &PREV_SEQUENCE,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00407AD0),
            oc1591_fake_group,
            &PREV_GROUP,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00407630),
            oc1591_fake_picture,
            &PREV_PICTURE,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00402C30),
            oc1591_fake_dispatch,
            &PREV_DISPATCH,
        );
    }

    /// Gate this module's fakes on, with the mailbox words and the tail word.
    pub(crate) fn oc1591_arm(c: &mut Cpu, results: &[u32], tail: u32) {
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(TAIL, tail);
        for (k, v) in results.iter().enumerate() {
            c.bus.write32(MBOX + 4 * k as u32, *v);
        }
    }

    #[test]
    fn libmpeg_get_header_matches() {
        oc1591_install_fakes();
        check(
            ee::s15::f_00407520__generated,
            libmpeg_get_header,
            200,
            &|c, seed| {
                let mut r = Rng(0x7520_0000 ^ seed as u64);
                scramble(c, &mut r);
                // Start codes: sequence (1b3), group (1b8), picture (100), other, end (1b7).
                let codes = [0x1b3, 0x1b8, 0x100, 0x5, 0x1b5, 0x1b7];
                let mut results = [0u32; MBOX_LEN];
                for (k, v) in results.iter_mut().enumerate() {
                    *v = codes[(seed as usize + k * 7) % codes.len()];
                }
                oc1591_arm(c, &results, 0x1b7);
                c.g[A0][0] = sx(DATA);
                c.bus.write32(DATA + 0x858, DATA + 0x100);
                c.bus.write32(DATA + 0x150, r.next_u32() & 7);
            },
        );
    }
}
