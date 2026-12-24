//! `seg_2fe810` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_2fe810-1`): newlib's `__ieee754_rem_pio2f` range reduction.
//!
//! `npio2_hw` (`0x0049_9540`) and `two_over_pi` (`0x0049_9228`) stay in guest read-only data.
//! `fabsf` (`0x0040_f8a0`) and the held `__kernel_rem_pio2f` (`0x0040_ec58`) stay calls by
//! address: `fabsf` through `gcall` and the kernel through a whole 64-bit `call_full` (the
//! kernel's whole `v0` is passed on when `x > 0`). The three-float `tx` array is a typed
//! scratch frame lent to that single kernel call, opened with the old frame size (`0x50`) so
//! its address and the callee's frame match the old body's.
//!
//! Floats: every arithmetic operation and conversion goes through [`FpuF32`] in the old FPU
//! order (`sub`, `add`, `mul`, `cvt.w.s`, `cvt.s.w`, `neg`/`abs` bit operations), so the
//! truncating PS2 results and comparisons are bit-exact. Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers, volatile FPU register leftovers, stale
//! argument registers for callees that ignore them, and event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none. No function is held out of `TYPED`; `__kernel_rem_pio2f` is held in
//! `seg_2fe810_2` and called here by address.

use crate::abi::{arg, farg};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `fabsf` (`0x0040_f8a0`).
const FABSF: u32 = 0x0040_f8a0;
/// `__kernel_rem_pio2f` (`0x0040_ec58`, held in `seg_2fe810_2`).
const KERNEL_REM_PIO2F: u32 = 0x0040_ec58;

// --- Guest read-only data and loop heads. ------------------------------------------------------

/// `npio2_hw[]` (`0x0049_9540`, 32 words).
const NPIO2_HW: u32 = 0x0049_9540;
/// `two_over_pi` (`0x0049_9228`).
const TWO_OVER_PI: u32 = 0x0049_9228;

/// `tx` scratch frame size (the old body's frame, `sp -= 0x50`).
const FRAME_SIZE: u32 = 0x50;

/// Loop back-edge heads of the scalbn and nx scan loops.
const SCALBN_LOOP_HEAD: u32 = 0x0040_eb90;
const NX_SCAN_LOOP_HEAD: u32 = 0x0040_ebd8;

// --- `pi/2` pieces and constants (newlib `e_rem_pio2f.c`). ------------------------------------

const PIO2_1: FpuF32 = FpuF32(0x3fc9_0f80);
const PIO2_1T: FpuF32 = FpuF32(0x3735_4443);
const PIO2_2: FpuF32 = FpuF32(0x3735_4400);
const PIO2_2T: FpuF32 = FpuF32(0x2e85_a308);
const PIO2_3: FpuF32 = FpuF32(0x2e85_a300);
const PIO2_3T: FpuF32 = FpuF32(0x248d_3132);
const INV_PIO2: FpuF32 = FpuF32(0x3f22_f984);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const TWO8: FpuF32 = FpuF32(0x4380_0000);

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restore `sp` on normal return (an
/// unwinding callee leaves the frame open, as the old body's early `return` does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let base = (saved as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = saved;
    }
    r
}

// --- __ieee754_rem_pio2f (0x40e878). ----------------------------------------------------------

/// `int __ieee754_rem_pio2f(float x, float* y)` (0x40e878): reduces `x` by `n * pi/2` into
/// `y[0] + y[1]` and returns `n`. Small magnitudes (`|x| <= pi/4`) copy `x` and 0; the special
/// range below `3pi/4` subtracts or adds the first one or two `pi/2` pieces; medium inputs
/// round `|x| * 2/pi` and refine through up to three pieces when the high halves cancel; huge
/// ones split `|x|` into three 8-bit exponent floats and call `__kernel_rem_pio2f`; exponent
/// 255 inputs store `x - x` (`0`) twice and return 0.
pub fn ieee754_rem_pio2f(c: &mut Cpu, y: u32, x: FpuF32) -> R<u64> {
    with_stack(c, FRAME_SIZE, |c, frame| {
        let ix = x.0 & 0x7fff_ffff;
        let hx_nonnegative = (x.0 & 0x8000_0000) == 0;
        let positive = (x.0 as i32) > 0;
        if ix <= 0x3f49_0fd8 {
            // |x| <= pi/4: y = (x, 0), n = 0.
            c.sw(y, x.0 as u64);
            c.sw(y.wrapping_add(4), 0);
            return Ok(0);
        }
        if ix <= 0x4016_cbe3 {
            // |x| < 3pi/4: subtract for x > 0, add for x < 0.
            let near_half = (ix & 0xffff_fff0) == 0x3fc9_0fd0;
            let z = if positive { x - PIO2_1 } else { x + PIO2_1 };
            let z = if near_half {
                if positive {
                    z - PIO2_2
                } else {
                    z + PIO2_2
                }
            } else {
                z
            };
            let tail = if near_half { PIO2_2T } else { PIO2_1T };
            let y0 = if positive { z - tail } else { z + tail };
            let rest = z - y0;
            let y1 = if positive { rest - tail } else { rest + tail };
            c.sw(y, y0.0 as u64);
            c.sw(y.wrapping_add(4), y1.0 as u64);
            return Ok(if positive { 1 } else { u64::MAX });
        }
        if ix <= 0x4349_0f80 {
            // |x| <= 2^7 * pi/2: medium range.
            c.f[12] = x.0;
            gcall(c, FABSF, [0u32; 0])?;
            let t = FpuF32(c.f[0]);
            let scaled = t * INV_PIO2;
            let shifted = scaled + HALF;
            let n_i = shifted.to_i32();
            let fn_ = FpuF32::from_i32(n_i);
            let p1 = fn_ * PIO2_1;
            let mut w = fn_ * PIO2_1T;
            let mut rem = t - p1;
            // `f0 = remainder - w` is computed before the quick check on both paths.
            let mut y0 = rem - w;
            let mut quick = false;
            if n_i < 32 {
                let idx = (n_i as u32).wrapping_sub(1);
                let at = NPIO2_HW.wrapping_add(idx.wrapping_shl(2));
                let table = c.lw(at);
                if ((ix as u64) & 0xffff_ffff_ffff_ff00) != table {
                    c.sw(y, y0.0 as u64);
                    y0 = FpuF32(c.lw(y) as u32);
                    quick = true;
                }
            }
            if !quick {
                let j = ((ix as i32) >> 23) as u32;
                c.sw(y, y0.0 as u64);
                let high = (y0.0 >> 23) & 0xff;
                let gap = (j.wrapping_sub(high) as i32) as i64;
                if gap < 9 {
                    y0 = FpuF32(c.lw(y) as u32);
                } else {
                    // Second iteration: the next 24 bits of pi/2.
                    let base = rem;
                    let p2 = fn_ * PIO2_2;
                    let t2 = fn_ * PIO2_2T;
                    rem = base - p2;
                    let diff = base - rem;
                    let diff2 = diff - p2;
                    w = t2 - diff2;
                    y0 = rem - w;
                    c.sw(y, y0.0 as u64);
                    let high = (y0.0 >> 23) & 0xff;
                    let gap = (j.wrapping_sub(high) as i32) as i64;
                    if gap < 26 {
                        y0 = FpuF32(c.lw(y) as u32);
                    } else {
                        // Third iteration: all remaining cases.
                        let base = rem;
                        let p3 = fn_ * PIO2_3;
                        let t3 = fn_ * PIO2_3T;
                        rem = base - p3;
                        let diff = base - rem;
                        let diff2 = diff - p3;
                        w = t3 - diff2;
                        y0 = rem - w;
                        c.sw(y, y0.0 as u64);
                        y0 = FpuF32(c.lw(y) as u32);
                    }
                }
            }
            let y1 = (rem - y0) - w;
            c.sw(y.wrapping_add(4), y1.0 as u64);
            let n = sx(n_i as u32);
            if hx_nonnegative {
                return Ok(n);
            }
            let neg_y0 = -y0;
            let neg_y1 = -y1;
            c.sw(y, neg_y0.0 as u64);
            c.sw(y.wrapping_add(4), neg_y1.0 as u64);
            return Ok(sx(0u32.wrapping_sub(n_i as u32)));
        }
        if ix > 0x7f7f_ffff {
            // Inf or NaN bit patterns: y = (x - x, x - x), n = 0.
            #[allow(clippy::eq_op)]
            let zero = x - x;
            c.sw(y, zero.0 as u64);
            c.sw(y.wrapping_add(4), zero.0 as u64);
            return Ok(0);
        }
        // |x| > 2^7 * pi/2: z = scalbn(|x|, ilogb(x) - 7), split into three base-256 pieces.
        let e0 = ((ix as i32) >> 23).wrapping_sub(0x86) as u32;
        let zbits = ix.wrapping_sub(e0.wrapping_shl(23));
        let mut z = FpuF32(zbits);
        c.f[12] = z.0;
        for i in 0..2u32 {
            let piece = FpuF32::from_i32(z.to_i32());
            c.sw(frame.wrapping_add(i.wrapping_shl(2)), piece.0 as u64);
            z = (z - piece) * TWO8;
            c.f[12] = z.0;
            if i == 0 && event_due(c) {
                deliver_event_here(c, SCALBN_LOOP_HEAD);
            }
        }
        c.sw(frame.wrapping_add(8), z.0 as u64);
        // Skip trailing zero pieces (tx[0] is always nonzero: z is in [128, 256)).
        let mut nx = 3u32;
        if FpuF32(z.0).eq_s(FpuF32::ZERO) {
            nx = 2;
            loop {
                let idx = nx.wrapping_sub(1);
                let piece = FpuF32(c.lw(frame.wrapping_add(idx.wrapping_shl(2))) as u32);
                if !piece.eq_s(FpuF32::ZERO) {
                    break;
                }
                nx = idx;
                if event_due(c) {
                    deliver_event_here(c, NX_SCAN_LOOP_HEAD);
                }
            }
        }
        let result = call_full(
            c,
            KERNEL_REM_PIO2F,
            [
                frame as u64,
                y as u64,
                sx(e0),
                sx(nx),
                2,
                sx(TWO_OVER_PI),
                0,
                0,
            ],
        )?;
        if hx_nonnegative {
            return Ok(result);
        }
        let y0 = FpuF32(c.lw(y) as u32);
        let y1 = FpuF32(c.lw(y.wrapping_add(4)) as u32);
        let neg_y0 = -y0;
        let neg_y1 = -y1;
        c.sw(y, neg_y0.0 as u64);
        c.sw(y.wrapping_add(4), neg_y1.0 as u64);
        Ok(sx(0u32.wrapping_sub(result as u32)))
    })
}

/// `__ieee754_rem_pio2f` for typed callers: the reduced pair `[y0, y1]` and `n` come back by
/// value. The body keeps `y` as its working store (and lends it to `__kernel_rem_pio2f` for huge
/// inputs), so it runs on a private two-word scratch below `sp` that never escapes.
pub fn ieee754_rem_pio2f_value(c: &mut Cpu, x: FpuF32) -> R<([FpuF32; 2], u64)> {
    with_stack(c, 8, |c, y| {
        let n = ieee754_rem_pio2f(c, y, x)?;
        let y0 = FpuF32(c.lw(y) as u32);
        let y1 = FpuF32(c.lw(y.wrapping_add(4)) as u32);
        Ok(([y0, y1], n))
    })
}

fn a_ieee754_rem_pio2f(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ieee754_rem_pio2f(c, arg(c, 0), farg(c, 0));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0040_e878, a_ieee754_rem_pio2f, "__ieee754_rem_pio2f")];

// ---------------------------------------------------------------------------------------------
// Tests.

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, boundary};
    use crate::difftest::{elf_image, fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810`).
    const GATE: u32 = DATA + 0x45a0;
    const MAGIC: u32 = 0x5e31_0018;

    /// The private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE + 0x3_ff00;
    const Y_SLOT: u32 = FIXTURE + 0x100;

    const ENTRY: u32 = 0x0040_e878;

    /// One `x` bit pattern per branch class (both signs): |x| <= pi/4; special below 3pi/4
    /// (near pi/2 and far); medium quick (n = 2, 3), medium non-quick first/second/third
    /// iteration (n < 32 equality and n >= 32); inf/NaN bit patterns; large with nx = 1, 2, 3
    /// (including the lower and upper boundaries). The two unreachable paths are the nx scan
    /// running past tx[0] (tx[0] is always in 128..=255) and the `npio2_hw[n-1]` table access
    /// with n <= 0 (medium `|x| >= 3pi/4` gives n >= 2). The scalbn/nx loop event back edges are
    /// not reached: the 60 Hz fixtures never make an event due (cycles stay below next_event).
    const CASES: [u32; 46] = [
        // |x| <= pi/4
        0x0000_0000,
        0x8000_0000,
        0x3f00_0000,
        0xbf00_0000,
        0x3f49_0fd8,
        0xbf49_0fd8,
        // |x| < 3pi/4: far and near pi/2, both signs
        0x4000_0000,
        0xc000_0000,
        0x3fc9_0fd0,
        0xbfc9_0fd0,
        0x3fc9_0fdf,
        0xbfc9_0fdf,
        0x4016_cbe3,
        0xc016_cbe3,
        // medium: boundaries, quick, non-quick 1st/2nd/3rd, both signs
        0x4016_cbe4,
        0xc016_cbe4,
        0x4096_cf00,
        0xc096_cf00,
        0x4049_0f00,
        0xc049_0f00,
        0x4096_cb00,
        0xc096_cb00,
        0x4096_cbe4,
        0xc096_cbe4,
        0x4250_0000,
        0xc250_0000,
        0x4324_e6d3,
        0xc324_e6d3,
        0x4349_0f80,
        0xc349_0f80,
        0x41a3_5cdd,
        0xc1a3_5cdd,
        // inf/NaN bit patterns
        0x7f80_0000,
        0x7fc0_0000,
        0xff80_0000,
        0xffff_ffff,
        // large: boundaries and nx = 1, 2, 3, both signs
        0x4349_0f81,
        0xc349_0f81,
        0x4400_0000,
        0xc400_0000,
        0x4480_0001,
        0xc480_0001,
        0x7ebb_5d00,
        0xfebb_5d00,
        0x7f7f_ffff,
        0xff7f_ffff,
    ];

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        elf_image(c);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        r
    }

    fn old_ieee754_rem_pio2f(c: &mut Cpu) {
        ssx3_ee::s15::f_0040e878__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ieee754_rem_pio2f(c: &mut Cpu) {
        a_ieee754_rem_pio2f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn ieee754_rem_pio2f_boundary() {
        boundary(
            old_ieee754_rem_pio2f,
            new_ieee754_rem_pio2f,
            CASES.len() as u32,
            &|c, seed| {
                let mut r = prepare(c, seed);
                let x = CASES[seed as usize % CASES.len()];
                let y = Y_SLOT + 4 * (seed % 8);
                fill(c, &mut r, Y_SLOT, 0x20);
                c.f[12] = x;
                c.f[13] = r.next_u32();
                // The pointer is the low word; the high half is stale (s1 keeps it, stores use
                // the low word). a1-a3 are zero so the audit does not pair ignored fabsf lanes.
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | y as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }
}
