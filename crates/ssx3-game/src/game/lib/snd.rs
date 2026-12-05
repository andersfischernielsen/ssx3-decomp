//! `src/lib/snd.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x003c_b540,
    snd_dsp_resample_process,
    "SND_DspResample_Process",
)];

/// Fields of the driver state block.
pub(crate) mod state {}

/// Fields of the second global block.
pub(crate) mod sync {}

/// `SndChannel` (0x8c bytes).
pub(crate) mod chan {}

/// Addresses of `SND_UtkDecodeExcitation`.
pub(crate) mod exc {}

// ---------------------------------------------------------------------------
// Sound driver globals.

// ---------------------------------------------------------------------------
// Register arithmetic as the compiled code does it.

/// `addiu`.
#[inline(always)]
pub(crate) fn addiu(a: u64, imm: i32) -> u64 {
    sx((a as u32).wrapping_add(imm as u32))
}

/// `sll`.
#[inline(always)]
pub(crate) fn sll(v: u64, n: u32) -> u64 {
    sx((v as u32) << n)
}

/// The address `base + off` (32-bit).
#[inline(always)]
pub(crate) fn at(base: u64, off: u32) -> Addr {
    Addr((base as u32).wrapping_add(off))
}

/// An FPU register.
#[inline(always)]
pub(crate) fn fpr(c: &Cpu, r: usize) -> FpuF32 {
    FpuF32(c.f[r])
}

/// `cvt.w.s` then `mfc1`: the integer bits.
#[inline(always)]
pub(crate) fn cvt_w(v: FpuF32) -> u32 {
    v.to_i32() as u32
}

// ---------------------------------------------------------------------------
// SND_DspResample_Process: the hand-written EE DSP resampler.
//
// The caller sets up more than the standard ABI arguments: `s0`, `s1`, `s2`
// and `t7` are read as input pointers before the function ever writes them
// (this is hand-written assembly, and the generated body does not initialise
// them). The port therefore reads the same registers at the same points. The
// object (`a0`) holds the format at +0x1c, a "done" flag at +0x24, a sample
// count at +0x26 and a resample callback pointer at +0x8.

/// `int SND_DspResample_Process(DspObj *o, void *in, s32 *out, s32 end)`
/// (0x3cb540): copy `o->count` samples into the caller's output, or run the
/// MMI/VU0 block that resamples `o->count` samples into `[out, end)` at the
/// rate in `o->+0x20`.
pub fn snd_dsp_resample_process(c: &mut Cpu) {
    crate::call::guest(c, |c| {
        // Prologue (object at 0x30, input at 0x00, output cursor at 0x08;
        // 0x20 tracks the cursor for the fast path). `t2` keeps a2 while a2
        // receives a3.
        c.cycles += 22;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xe0));
        let sp = c.g[SP][0] as u32;
        c.g[T2][0] = c.g[A2][0];
        c.sw(sp.wrapping_add(0x30), c.g[A0][0]);
        c.g[A2][0] = c.g[A3][0];
        c.sw(sp, c.g[A1][0]);
        c.g[V0][0] = 0x1_0000;
        c.sq(16, sp.wrapping_add(0xd0));
        c.sq(17, sp.wrapping_add(0xc0));
        c.g[T0][0] = c.g[A1][0];
        c.sq(18, sp.wrapping_add(0xb0));
        c.sq(19, sp.wrapping_add(0xa0));
        c.sq(20, sp.wrapping_add(0x90));
        c.sq(21, sp.wrapping_add(0x80));
        c.sq(22, sp.wrapping_add(0x70));
        c.sq(23, sp.wrapping_add(0x60));
        c.sq(30, sp.wrapping_add(0x50));
        c.sd(sp.wrapping_add(0x40), c.g[RA][0]);
        c.sw(sp.wrapping_add(0x4), c.g[A0][0]);
        c.g[V1][0] = Addr(c.g[A0][0] as u32).off(0x1c).lw(c);
        c.sw(sp.wrapping_add(0x20), c.g[T2][0]);
        let other_format = c.g[V1][0] != c.g[V0][0];
        c.sw(sp.wrapping_add(0x8), c.g[A2][0]);

        if !other_format {
            // Fast path (format 0x10000): pass the input through.
            c.cycles += 3;
            let active = Addr(c.g[A0][0] as u32).off(0x24).lh(c);
            c.g[V0][0] = active;
            let nonzero = c.g[V0][0] != 0;
            c.g[V0][0] = c.lw(sp.wrapping_add(0x30));
            if nonzero {
                // Copy lh(o->+0x26) samples from the object to the output.
                c.cycles += 7;
                c.g[A0][0] = c.lw(sp.wrapping_add(0x30));
                c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x26).lh(c);
                c.g[V0][0] = 0x4;
                c.g[A3][0] = Addr(c.g[A0][0] as u32).off(0x26).lhu(c);
                c.g[V0][0] = sx(4u32.wrapping_sub(c.g[V1][0] as u32));
                let empty = (c.g[V0][0] as i64) <= 0;
                c.g[A0][0] = 0;
                if !empty {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw(sp.wrapping_add(0x30));
                    c.g[T1][0] = 0x4;
                    c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x28));
                    loop {
                        c.cycles += 17;
                        c.g[V0][0] = sx((c.g[A3][0] as u32) << 16);
                        c.g[T9][0] = c.lw(sp.wrapping_add(0x8));
                        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 16) as u32);
                        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.lwc1(0, c.g[V0][0] as u32);
                        c.swc1(0, c.g[T9][0] as u32);
                        c.g[T9][0] = sx((c.g[T9][0] as u32).wrapping_add(0x4));
                        c.sw(sp.wrapping_add(0x8), c.g[T9][0]);
                        c.g[FP][0] = c.lw(sp.wrapping_add(0x30));
                        c.g[V0][0] = Addr(c.g[FP][0] as u32).off(0x26).lh(c);
                        c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                        c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                        let more = c.g[V0][0] != 0;
                        c.g[A3][0] = Addr(c.g[FP][0] as u32).off(0x26).lhu(c);
                        if !more {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x003c_b5e0);
                        }
                    }
                }
            } else {
                c.cycles += 4;
                c.g[V1][0] = Addr(c.g[A0][0] as u32).off(0x26).lh(c);
                c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            }

            // Done check: no resample callback means the object is finished.
            c.cycles += 4;
            c.g[V0][0] = c.lw(sp.wrapping_add(0x30));
            c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x8).lw(c);
            let no_callback = c.g[A0][0] == 0;
            c.g[V1][0] = c.lw(sp.wrapping_add(0x30));
            if !no_callback {
                c.cycles += 6;
                c.g[A2][0] = c.g[T2][0];
                let target = Addr(c.g[A0][0] as u32).lw(c);
                c.g[V0][0] = target;
                c.g[T0][0] = Addr(c.g[V1][0] as u32).off(0x1a).lbu(c);
                c.g[A3][0] = c.lw(sp.wrapping_add(0x8));
                crate::call::call_ptr(c, target as u32, 0x003c_b648)?;
                c.g[T0][0] = c.g[V0][0];
            }

            c.cycles += 2;
            let done = (c.g[T0][0] as i64) > 0;
            c.g[A2][0] = c.lw(sp.wrapping_add(0x30));
            if !done {
                c.cycles += 4;
                c.g[A0][0] = c.lw(sp.wrapping_add(0x30));
                c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x24).lh(c);
                let active = c.g[V0][0] != 0;
                c.g[A1][0] = c.lw(sp.wrapping_add(0x30));
                if !active {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh(Addr(c.g[A0][0] as u32).off(0x24).0, c.g[V0][0]);
                    c.g[A1][0] = c.lw(sp.wrapping_add(0x30));
                }
                c.cycles += 6;
                c.g[V0][0] = c.g[T0][0];
                c.sw((c.g[A1][0] as u32).wrapping_add(0x34), 0);
                c.sw((c.g[A1][0] as u32).wrapping_add(0x28), 0);
                c.sw((c.g[A1][0] as u32).wrapping_add(0x2c), 0);
                c.sw((c.g[A1][0] as u32).wrapping_add(0x30), 0);
                return epilogue(c);
            }

            c.cycles += 3;
            c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x24).lh(c);
            let finished = c.g[V0][0] != 0;
            c.g[V1][0] = c.lw(sp);
            if finished {
                c.cycles += 4;
                c.g[A0][0] = c.lw(sp.wrapping_add(0x8));
                c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[A3][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            } else {
                c.cycles += 9;
                c.g[V1][0] = 0x1;
                c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x26).lh(c);
                c.sh(Addr(c.g[A2][0] as u32).off(0x24).0, c.g[V1][0]);
                c.g[T9][0] = c.lw(sp);
                c.g[FP][0] = c.lw(sp.wrapping_add(0x8));
                c.g[V0][0] = sx((c.g[T9][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[A3][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V0][0] as u32));
            }
            c.cycles += 11;
            c.lwc1(1, c.g[A3][0] as u32);
            c.g[A1][0] = c.lw(sp.wrapping_add(0x30));
            c.g[V0][0] = c.lw(sp);
            c.swc1(1, (c.g[A1][0] as u32).wrapping_add(0x28));
            c.lwc1(0, (c.g[A3][0] as u32).wrapping_add(0x4));
            c.swc1(0, (c.g[A1][0] as u32).wrapping_add(0x2c));
            c.lwc1(1, (c.g[A3][0] as u32).wrapping_add(0x8));
            c.swc1(1, (c.g[A1][0] as u32).wrapping_add(0x30));
            c.lwc1(0, (c.g[A3][0] as u32).wrapping_add(0xc));
            c.swc1(0, (c.g[A1][0] as u32).wrapping_add(0x34));
            return epilogue(c);
        }

        // Second half: only reached when the format is not 0x10000.
        c.cycles += 8;
        c.g[T9][0] = c.lw(sp);
        c.g[FP][0] = c.lw(sp.wrapping_add(0x30));
        c.mult(0, 2, 3, 25);
        c.g[V1][0] = Addr(c.g[FP][0] as u32).off(0x20).lw(c);
        c.g[A0][0] = Addr(c.g[FP][0] as u32).off(0x24).lh(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        let active = c.g[A0][0] != 0;
        c.g[A1][0] = sx((c.g[V0][0] as u32) >> 16);
        if active {
            // Already running: copy the object's current 4-float frame out.
            c.cycles += 12;
            c.g[A0][0] = c.lw(sp.wrapping_add(0x30));
            c.g[T9][0] = c.lw(sp.wrapping_add(0x20));
            c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x28));
            c.swc1(0, c.g[T9][0] as u32);
            c.lwc1(1, (c.g[A0][0] as u32).wrapping_add(0x2c));
            c.swc1(1, (c.g[T9][0] as u32).wrapping_add(0x4));
            c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x30));
            c.swc1(0, (c.g[T9][0] as u32).wrapping_add(0x8));
            c.lwc1(1, (c.g[A0][0] as u32).wrapping_add(0x34));
            c.swc1(1, (c.g[T9][0] as u32).wrapping_add(0xc));
            c.g[T9][0] = sx((c.g[T9][0] as u32).wrapping_add(0x10));
            c.sw(sp.wrapping_add(0x20), c.g[T9][0]);
        } else {
            // Starting: `a1` (already `len + 4 - count`) samples to emit.
            c.cycles += 5;
            c.g[V1][0] = Addr(c.g[FP][0] as u32).off(0x26).lh(c);
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
            c.g[A0][0] = 0;
            let empty = (c.g[V1][0] as i64) <= 0;
            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            if !empty {
                c.cycles += 2;
                c.g[V0][0] = c.lw(sp.wrapping_add(0x20));
                loop {
                    c.cycles += 9;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.sw(c.g[V0][0] as u32, 0);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw(sp.wrapping_add(0x30));
                    c.sw(sp.wrapping_add(0x20), c.g[V0][0]);
                    c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x26).lh(c);
                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[V0][0] = c.lw(sp.wrapping_add(0x20));
                    if !more {
                        c.cycles += 2;
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x003c_b730);
                    }
                }
            }
        }

        c.cycles += 2;
        let empty = (c.g[A1][0] as i64) <= 0;
        c.g[FP][0] = c.lw(sp.wrapping_add(0x30));
        if empty {
            c.cycles += 1;
            c.g[A0][0] = c.lw(sp.wrapping_add(0x30));
        } else {
            c.cycles += 3;
            c.g[A0][0] = Addr(c.g[FP][0] as u32).off(0x8).lw(c);
            if c.g[A0][0] == 0 {
                c.g[A0][0] = c.lw(sp.wrapping_add(0x30));
            } else {
                c.cycles += 7;
                c.g[T0][0] = Addr(c.g[FP][0] as u32).off(0x1a).lbu(c);
                let target = Addr(c.g[A0][0] as u32).lw(c);
                c.g[V0][0] = target;
                c.g[A3][0] = c.lw(sp.wrapping_add(0x20));
                crate::call::call_ptr(c, target as u32, 0x003c_b7b0)?;
                c.g[T0][0] = c.g[V0][0];
                let done = (c.g[T0][0] as i64) > 0;
                c.g[A0][0] = c.lw(sp.wrapping_add(0x30));
                if !done {
                    c.cycles += 3;
                    c.g[V0][0] = Addr(c.g[FP][0] as u32).off(0x24).lh(c);
                    let active = c.g[V0][0] != 0;
                    c.g[V0][0] = c.lw(sp.wrapping_add(0x30));
                    if !active {
                        c.cycles += 3;
                        c.g[V0][0] = 0x1;
                        c.sh(Addr(c.g[FP][0] as u32).off(0x24).0, c.g[V0][0]);
                        c.g[V0][0] = c.lw(sp.wrapping_add(0x30));
                    }
                    c.cycles += 7;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x34), 0);
                    c.g[V0][0] = c.g[T0][0];
                    c.g[V1][0] = c.lw(sp.wrapping_add(0x30));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x28), 0);
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x2c), 0);
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x30), 0);
                    return epilogue(c);
                }
            }
        }

        // Emit the remaining samples.
        c.cycles += 3;
        c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x24).lh(c);
        let active = c.g[V0][0] == 0;
        c.g[V0][0] = 0x4;
        if active {
            c.cycles += 3;
            c.g[A2][0] = c.lw(sp.wrapping_add(0x30));
            c.g[V0][0] = 0x1;
            c.sh(Addr(c.g[A2][0] as u32).off(0x24).0, c.g[V0][0]);
        } else {
            c.cycles += 7;
            c.g[V1][0] = Addr(c.g[A0][0] as u32).off(0x26).lh(c);
            c.g[A1][0] = c.lw(sp.wrapping_add(0x20));
            c.g[V0][0] = sx(4u32.wrapping_sub(c.g[V1][0] as u32));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
            c.sw(sp.wrapping_add(0x20), c.g[A1][0]);
        }

        // MMI/VU0 resample: 16-bit packed samples in, 4-float frames out.
        c.cycles += 29;
        c.g[T9][0] = c.lw(sp.wrapping_add(0x4));
        c.g[FP][0] = c.lw(sp);
        c.g[V0][0] = c.lw(sp.wrapping_add(0x20));
        c.g[V1][0] = c.lw(sp.wrapping_add(0x8));
        c.g[A0][0] = c.g[T9][0];
        c.g[A1][0] = c.g[FP][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A3][0] = c.g[V1][0];
        c.g[T2][0] = Addr(c.g[A0][0] as u32).off(0x1c).lw(c);
        c.g[T0][0] = sx((c.g[T2][0] as u32) << 2);
        c.pextlw(8, 8, 8);
        c.pextlw(8, 8, 8);
        c.g[T3][0] = sx((c.g[T2][0] as u32) << 1);
        c.g[T4][0] = sx((c.g[T3][0] as u32).wrapping_add(c.g[T2][0] as u32));
        c.pextlw(9, 11, 0);
        c.pextlw(14, 12, 10);
        c.pextlw(9, 14, 9);
        c.paddw(10, 9, 8);
        c.paddw(11, 10, 8);
        c.paddw(12, 11, 8);
        c.psllw(8, 8, 2);
        c.g[T5][0] = Addr(c.g[A0][0] as u32).off(0x20).lw(c);
        c.pextlw(13, 13, 13);
        c.pextlw(13, 13, 13);
        c.g[T6][0] = 0x3780_0000;
        c.qmtc2(14, 1);
        c.g[A1][0] = sx((c.g[A1][0] as u32) << 2);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A3][0] as u32));
        c.mtsab(0, 4);
        loop {
            c.cycles += 129;
            c.paddw(14, 13, 9);
            c.paddw(15, 13, 10);
            c.paddw(16, 13, 11);
            c.paddw(17, 13, 12);
            c.paddw(13, 13, 8);
            c.pinteh(18, 0, 14);
            c.pinteh(19, 0, 15);
            c.pinteh(20, 0, 16);
            c.pinteh(21, 0, 17);
            c.qmtc2(18, 2);
            c.qmtc2(19, 3);
            c.qmtc2(20, 4);
            c.qmtc2(21, 5);
            c.vu0().itof(0, 0b1111, 2, 2);
            c.vu0().itof(0, 0b1111, 3, 3);
            c.pextlw(18, 6, 6);
            c.vu0().itof(0, 0b1111, 4, 4);
            c.vu0().itof(0, 0b1111, 5, 5);
            c.vu0().mul(0b1111, 2, 2, Src::Bc(1, X));
            c.vu0().mul(0b1111, 3, 3, Src::Bc(1, X));
            c.pextlw(18, 18, 18);
            c.vu0().mul(0b1111, 4, 4, Src::Bc(1, X));
            c.vu0().mul(0b1111, 5, 5, Src::Bc(1, X));
            c.psrlw(14, 14, 16);
            c.psrlw(15, 15, 16);
            c.psrlw(16, 16, 16);
            c.psrlw(17, 17, 16);
            c.psllw(14, 14, 2);
            c.psllw(15, 15, 2);
            c.psllw(16, 16, 2);
            c.psllw(17, 17, 2);
            c.paddw(14, 14, 18);
            c.paddw(15, 15, 18);
            c.paddw(16, 16, 18);
            c.paddw(17, 17, 18);
            c.qfsrv(18, 0, 14);
            c.g[S3][0] = Addr(c.g[T6][0] as u32).lw(c);
            c.g[S4][0] = Addr(c.g[T6][0] as u32).off(0x4).lw(c);
            c.qfsrv(14, 0, 18);
            c.g[S5][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[S6][0] = Addr(c.g[S2][0] as u32).off(0x4).lw(c);
            c.g[S2][0] = c.g[T6][0] >> 32;
            c.g[S7][0] = Addr(c.g[T6][0] as u32).lw(c);
            c.g[T8][0] = Addr(c.g[T6][0] as u32).off(0x4).lw(c);
            c.pextlw(19, 23, 19);
            c.g[S7][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[T6][0] = Addr(c.g[S2][0] as u32).off(0x4).lw(c);
            c.pextlw(20, 24, 20);
            c.pextlw(21, 23, 21);
            c.pextlw(22, 14, 22);
            c.pextlw(19, 21, 19);
            c.pextlw(20, 22, 20);
            c.qmtc2(19, 6);
            c.qmtc2(20, 10);
            c.qfsrv(18, 0, 15);
            c.g[S3][0] = Addr(c.g[T7][0] as u32).lw(c);
            c.g[S4][0] = Addr(c.g[T7][0] as u32).off(0x4).lw(c);
            c.qfsrv(15, 0, 18);
            c.g[S5][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[S6][0] = Addr(c.g[S2][0] as u32).off(0x4).lw(c);
            c.g[S2][0] = c.g[T7][0] >> 32;
            c.g[S7][0] = Addr(c.g[T7][0] as u32).lw(c);
            c.g[T8][0] = Addr(c.g[T7][0] as u32).off(0x4).lw(c);
            c.pextlw(19, 23, 19);
            c.g[S7][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[T6][0] = Addr(c.g[S2][0] as u32).off(0x4).lw(c);
            c.pextlw(20, 24, 20);
            c.pextlw(21, 23, 21);
            c.pextlw(22, 14, 22);
            c.pextlw(19, 21, 19);
            c.pextlw(20, 22, 20);
            c.qmtc2(19, 7);
            c.qmtc2(20, 11);
            c.qfsrv(18, 0, 16);
            c.g[S3][0] = Addr(c.g[S0][0] as u32).lw(c);
            c.g[S4][0] = Addr(c.g[S0][0] as u32).off(0x4).lw(c);
            c.qfsrv(16, 0, 18);
            c.g[S5][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[S6][0] = Addr(c.g[S2][0] as u32).off(0x4).lw(c);
            c.g[S2][0] = c.g[S0][0] >> 32;
            c.g[S7][0] = Addr(c.g[S0][0] as u32).lw(c);
            c.g[T8][0] = Addr(c.g[S0][0] as u32).off(0x4).lw(c);
            c.pextlw(19, 23, 19);
            c.g[S7][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[T6][0] = Addr(c.g[S2][0] as u32).off(0x4).lw(c);
            c.pextlw(20, 24, 20);
            c.pextlw(21, 23, 21);
            c.pextlw(22, 14, 22);
            c.pextlw(19, 21, 19);
            c.pextlw(20, 22, 20);
            c.qmtc2(19, 8);
            c.qmtc2(20, 12);
            c.qfsrv(18, 0, 17);
            c.g[S3][0] = Addr(c.g[S1][0] as u32).lw(c);
            c.g[S4][0] = Addr(c.g[S1][0] as u32).off(0x4).lw(c);
            c.qfsrv(17, 0, 18);
            c.g[S5][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[S6][0] = Addr(c.g[S2][0] as u32).off(0x4).lw(c);
            c.g[S2][0] = c.g[S1][0] >> 32;
            c.g[S7][0] = Addr(c.g[S1][0] as u32).lw(c);
            c.g[T8][0] = Addr(c.g[S1][0] as u32).off(0x4).lw(c);
            c.pextlw(19, 23, 19);
            c.g[S7][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[T6][0] = Addr(c.g[S2][0] as u32).off(0x4).lw(c);
            c.pextlw(20, 24, 20);
            c.pextlw(21, 23, 21);
            c.pextlw(22, 14, 22);
            c.pextlw(19, 21, 19);
            c.pextlw(20, 22, 20);
            c.qmtc2(19, 9);
            c.qmtc2(20, 13);
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x40));
            c.vu0().sub(0b1111, 10, 10, Src::Vec(6));
            c.vu0().sub(0b1111, 11, 11, Src::Vec(7));
            c.vu0().sub(0b1111, 12, 12, Src::Vec(8));
            c.vu0().sub(0b1111, 13, 13, Src::Vec(9));
            c.vu0().mul(0b1111, 10, 10, Src::Vec(2));
            c.vu0().mul(0b1111, 11, 11, Src::Vec(3));
            c.vu0().mul(0b1111, 12, 12, Src::Vec(4));
            c.vu0().mul(0b1111, 13, 13, Src::Vec(5));
            c.vu0().add(0b1111, 10, 10, Src::Vec(6));
            c.vu0().add(0b1111, 11, 11, Src::Vec(7));
            c.vu0().add(0b1111, 12, 12, Src::Vec(8));
            c.vu0().add(0b1111, 13, 13, Src::Vec(9));
            c.sqc2(10, (c.g[A3][0] as u32).wrapping_sub(0x40));
            c.sqc2(11, (c.g[A3][0] as u32).wrapping_sub(0x30));
            c.sqc2(12, (c.g[A3][0] as u32).wrapping_sub(0x20));
            let more = c.g[A1][0] != c.g[A3][0];
            c.sqc2(13, (c.g[A3][0] as u32).wrapping_sub(0x10));
            if !more {
                c.cycles += 21;
                c.sw((c.g[A0][0] as u32).wrapping_add(0x20), c.g[T5][0]);
                c.g[A0][0] = c.lw(sp.wrapping_add(0x30));
                c.g[V0][0] = c.g[FP][0];
                c.g[A2][0] = c.lw(sp.wrapping_add(0x20));
                c.g[A1][0] = Addr(c.g[A0][0] as u32).off(0x20).lw(c);
                c.g[A0][0] = Addr(c.g[A0][0] as u32).off(0x26).lh(c);
                c.g[V1][0] = sx((c.g[A1][0] as u32) >> 16);
                c.g[T9][0] = c.lw(sp.wrapping_add(0x30));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                c.g[A1][0] = c.g[A1][0] & 0xffff;
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[A3][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[A3][0] as u32);
                c.swc1(0, (c.g[T9][0] as u32).wrapping_add(0x28));
                c.lwc1(1, (c.g[A3][0] as u32).wrapping_add(0x4));
                c.swc1(1, (c.g[T9][0] as u32).wrapping_add(0x2c));
                c.lwc1(0, (c.g[A3][0] as u32).wrapping_add(0x8));
                c.swc1(0, (c.g[T9][0] as u32).wrapping_add(0x30));
                c.lwc1(1, (c.g[A3][0] as u32).wrapping_add(0xc));
                c.sw((c.g[T9][0] as u32).wrapping_add(0x20), c.g[A1][0]);
                c.swc1(1, (c.g[T9][0] as u32).wrapping_add(0x34));
                return epilogue(c);
            }
            if event_due(c) {
                deliver_event_here(c, 0x003c_b89c);
            }
        }
    })
}

/// The shared return: restore the callee-saved registers, drop the frame, go
/// back to `ra`. (The `v0` the caller reads is whatever the path left there.)
pub(crate) fn epilogue(c: &mut Cpu) -> crate::call::Flow {
    c.cycles += 12;
    let sp = c.g[SP][0] as u32;
    c.lq(16, sp.wrapping_add(0xd0));
    c.lq(17, sp.wrapping_add(0xc0));
    c.lq(18, sp.wrapping_add(0xb0));
    c.lq(19, sp.wrapping_add(0xa0));
    c.lq(20, sp.wrapping_add(0x90));
    c.lq(21, sp.wrapping_add(0x80));
    c.lq(22, sp.wrapping_add(0x70));
    c.lq(23, sp.wrapping_add(0x60));
    c.lq(30, sp.wrapping_add(0x50));
    c.g[RA][0] = c.ld(sp.wrapping_add(0x40));
    let ra = c.g[RA][0] as u32;
    c.g[SP][0] = sx(sp.wrapping_add(0xe0));
    c.pc = ra;
    Ok(())
}

pub(crate) mod utk {}

// ---------------------------------------------------------------------------
// SND_DecUtk_DecodeLoop (0x3c9520, EA SND library)

pub(crate) mod pan {}

pub(crate) mod release {

    // State fields.

    // Channel fields (0x8c bytes each).

    // Voice status block fields.

    // Status table entries.
}

/// `addu`-style 32-bit add of a register and a value, sign-extended.
#[inline(always)]
pub(crate) fn add(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// `sll r, 5` / `sll r, 2` / ...: 32-bit shift, sign-extended.
#[inline(always)]
pub(crate) fn shl(a: u64, n: u32) -> u64 {
    sx((a as u32) << n)
}

// ---------------------------------------------------------------------------
// SND_EeMix (0x3c8968)

// ---------------------------------------------------------------------------
// SNDSTRM_HandleChunk (0x3b7080).

// ---------------------------------------------------------------------------
// SND_ChannelApplyLowpass (0x3c3178)

pub(crate) mod callee {
    use super::Callee;
    use ssx3_ee as ee;

    pub const RIDER_METRIX_ROUNDED_TRICK_POINTS: Callee = Callee {
        addr: 0x0011_7948,
        f: ee::s00::RiderMetrix_GetRoundedTrickPoints,
    };

    pub const RIDER_METRIX_REMOVE_HUD_MESSAGE: Callee = Callee {
        addr: 0x0011_79e0,
        f: ee::s00::RiderMetrix_RemoveHUDMessage,
    };

    pub const RIDER_METRIX_SHOW_HUD_NUMBER: Callee = Callee {
        addr: 0x0011_7b88,
        f: ee::s00::RiderMetrix_ShowHUDNumber,
    };

    pub const RIDER_METRIX_TRICK_BONUS: Callee = Callee {
        addr: 0x0011_7908,
        f: ee::s00::RiderMetrix_GetTrickBonus,
    };

    pub const BANK_MONITOR_TIMER_KILL: Callee = Callee {
        addr: 0x002a_d940,
        f: ee::s08::BankMonitor_TimerKill,
    };

    pub const BANK_MONITOR_TIMER_SET_PERIOD: Callee = Callee {
        addr: 0x002a_d970,
        f: ee::s08::BankMonitor_TimerSetPeriod,
    };

    pub const BANK_MONITOR_TIMER_ENABLE: Callee = Callee {
        addr: 0x002a_d980,
        f: ee::s08::BankMonitor_TimerEnable,
    };

    pub const MEM_POOL_ALLOC: Callee = Callee {
        addr: 0x0031_9e48,
        f: ee::s10::MEM_PoolAlloc,
    };

    pub const DYNAMIC_PARTICLE_MODIFIER_CTOR: Callee = Callee {
        addr: 0x0034_5c90,
        f: ee::s11::DynamicParticleModifier_ctor,
    };

    pub const MODOBJ_LINK_PARTICLE_MODIFIER: Callee = Callee {
        addr: 0x0035_5658,
        f: ee::s11::ModObj_LinkParticleModifier,
    };

    pub const MOD_OBJ_SAVE: Callee = Callee {
        addr: 0x0035_6b30,
        f: ee::s11::ModObj_Save,
    };

    pub const STREAM_BUFFER_QUEUE: Callee = Callee {
        addr: 0x002a_a320,
        f: ee::s08::StreamBuffer_Queue,
    };

    pub const STRCPY: Callee = Callee {
        addr: 0x0041_66f4,
        f: ee::s15::strcpy,
    };
}

// ---------------------------------------------------------------------------
// SNDSTRM_SetPan (0x3b7f60)
// ---------------------------------------------------------------------------

/// The stream table `SNDSTRM_GetStream` indexes (relative to `0x510000`):
/// `0x50a0a0` the stream pointers, `0x50a92e` the stream count.
#[cfg(test)]
pub(crate) const SND_GETSTREAM_TABLE: u32 = 0x0050_a0a0;

#[cfg(test)]
pub(crate) const SND_GETSTREAM_COUNT: u32 = 0x0050_a92e;

// ---------------------------------------------------------------------------
// Callees.

#[cfg(test)]
/// `SND_Lock` / `SND_Unlock` call these hooks.
pub(crate) const SND_LOCK_HOOK: u32 = 0x0044_c46c;

#[cfg(test)]
pub(crate) const SND_UNLOCK_HOOK: u32 = 0x0044_c470;

#[allow(dead_code)]
pub(crate) const SND_STATE: u32 = 0x0050_a8e8;
#[cfg(test)]
pub(crate) const SND_LOCK_DEPTH: u32 = SND_STATE + 0x176;

#[cfg(test)]
pub(crate) const SND_STREAMS: u32 = 0x0050_a0a0;

#[cfg(test)]
pub(crate) const SND_STREAM_COUNT: u32 = 0x0050_a92e;

/// Addresses and offsets of `SND_SifDmaUpload` (0x3c4788).
#[allow(dead_code)]
pub(crate) const SND_DMA_STATE: u32 = 0x0050_ad00;
#[allow(dead_code)]
pub(crate) const SND_DMA_QUEUED: u32 = 0x0cc0;

#[cfg(test)]
pub(crate) mod tests {
    use ssx3_ee as ee;
    crate::difftest::events::driven!(oc238_gen_prebuffering, ee::s13::f_003b70f8__generated);
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    #[test]
    fn snd_dsp_resample_process_matches() {
        use crate::difftest::fakes;
        check(
            ssx3_ee::s14::f_003cb540__generated,
            snd_dsp_resample_process,
            40,
            &|c, seed| {
                fakes::machine(c, seed, 0x3cb5_40, 2);
                let o = DATA;
                // Format at +0x1c selects the pass-through half (0x10000) or
                // the resampling half (anything else).
                let fast = seed % 2 == 0;
                c.bus
                    .write32(o + 0x1c, if fast { 0x1_0000 } else { 0x2_0000 });
                c.bus.write16(o + 0x24, if seed % 4 == 0 { 1 } else { 0 });
                c.bus.write16(o + 0x26, (seed % 3) as u16);
                c.bus.write32(o + 0x20, 0x1_0000);
                c.bus.write8(o + 0x1a, 0);
                // The resample callback: `o+0x8` points at a one-word slot
                // holding a fake target (outside the function table, so the
                // call lands in the `miss` hook).
                c.bus.write32(o + 0x8, DATA + 0x300);
                c.bus.write32(DATA + 0x300, fakes::FAKE);
                for i in 0..4u32 {
                    c.bus.write32(o + 0x28 + 4 * i, 0x3f80_0000 + i);
                }
                // The hand-written routine's extra input pointers (s0, s1,
                // s2, t7) and the mult operands used for the sample count.
                for (i, reg) in [S0, S1, S2, T7].into_iter().enumerate() {
                    c.g[reg][0] = (DATA + 0x2000 + 0x100 * i as u32) as u64;
                    c.bus.write32(DATA + 0x2000 + 0x100 * i as u32, 0);
                    c.bus.write32(DATA + 0x2004 + 0x100 * i as u32, 0);
                }
                // Arguments: the object, the number of floats to emit (16, so
                // the MMI loop is one 0x40-byte step), the cursor buffer and
                // the output start.
                c.g[A0][0] = o as u64;
                c.g[A1][0] = 16;
                c.g[A2][0] = (DATA + 0x2600) as u64;
                c.g[A3][0] = (DATA + 0x2400) as u64;
                // Unwind through the callback on the first two seeds.
                if seed < 2 {
                    c.bus.write32(fakes::LOG_UNWIND_AT, 0);
                }
            },
        );
    }

    use crate::difftest::fakes::FAKE;

    use crate::difftest::events::{schedule, Events};

    use ssx3_ee_rt::Cpu;

    crate::difftest::events::driven!(gen_set_volume, ee::s13::f_003b85f0__generated);

    use crate::difftest::events::driven;

    driven!(psh_gen_driven, ee::s13::f_003bb820__generated);

    driven!(fade_gen_driven, ee::s13::f_003b8530__generated);

    crate::difftest::events::driven!(sndstrm_start_channel_gen, ee::s13::f_003c6760__generated);

    // -- shared fake callees (WScriptMan_TryRunKillScript, MeshAnim_Randomize
    //    Nodes, SpeechSystem_StreamWaitCallback) ---------------------------
    //
    // These three tests fake callees that other units' tests call too, and the
    // suite runs its tests in parallel, so a fake acts only in a machine that
    // carries `FAKE_MAGIC` at `FAKE_CTRL` in its own RAM; every other machine
    // (and the other side of the diff) gets the body the fake replaced.

    pub(crate) const FAKE_CTRL: u32 = DATA + 0x5_f000;

    pub(crate) const FAKE_MAGIC: u32 = 0x0c3a_11e5;

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Runs the body a fake replaced (nothing when there was none).
    fn run_prev(c: &mut Cpu, prev: &AtomicUsize) {
        let p = prev.load(Ordering::Relaxed);
        if p == 0 {
            return;
        }
        // SAFETY: `p` is a `fn(&mut Cpu)` read from an override slot.
        let f = unsafe { std::mem::transmute::<usize, fn(&mut Cpu)>(p) };
        f(c)
    }

    // -- WScriptMan_TryRunKillScript fake callees -------------------------
    //
    // `HasKillScript` is faked (logging through `difftest::fakes::fake` so the
    // argument dance is compared) to pick the "no script" and "run it" paths;
    // the world's script lookup is faked to "not found" (-1, which a forced
    // fake result cannot express) so `RunKillScript` takes its short path.

    static PREV_HAS_KILL: AtomicUsize = AtomicUsize::new(0);

    static PREV_WORLD_OBJECT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn wscript_fake_has_kill_script(c: &mut Cpu) {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC {
            return run_prev(c, &PREV_HAS_KILL);
        }
        let ret = c.g[RA][0] as u32;
        crate::difftest::fakes::fake(c, crate::game::util::menu::WSCRIPT_HAS_KILL_SCRIPT, ret);
        // The control word: 0 = no kill script, else one.
        let control = c.bus.read32(crate::difftest::fakes::LOG_RESULTS);
        c.g[V0][0] = (control != 0) as u64;
    }

    pub(crate) fn wscript_fake_world_object(c: &mut Cpu) {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC {
            return run_prev(c, &PREV_WORLD_OBJECT);
        }
        c.g[V0][0] = u64::MAX;
        c.pc = c.g[RA][0] as u32;
    }

    /// Installs the fakes (once per process; see [`crate::difftest::fakes::hook`]).
    pub(crate) struct WscriptFakeSlots;

    impl WscriptFakeSlots {
        pub(crate) fn install() -> Self {
            use std::ptr::addr_of_mut;
            crate::difftest::fakes::hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A598),
                wscript_fake_has_kill_script,
                &PREV_HAS_KILL,
            );
            crate::difftest::fakes::hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A6B78),
                wscript_fake_world_object,
                &PREV_WORLD_OBJECT,
            );
            Self
        }
    }

    // -- MeshAnim_RandomizeNodes fake callee ------------------------------
    //
    // The RNG (`Rand_NextMain`) is faked, logging every register at each of
    // the five calls per node so the caller's argument dance is compared.

    static PREV_RAND: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn mesh_anim_fake_rand(c: &mut Cpu) {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC {
            return run_prev(c, &PREV_RAND);
        }
        let ret = c.g[RA][0] as u32;
        crate::difftest::fakes::fake(c, crate::game::object::instanceman::MESH_RAND, ret);
    }

    /// Installs the RNG fake (once per process; see [`crate::difftest::fakes::hook`]).
    pub(crate) struct MeshAnimFakeSlots;

    impl MeshAnimFakeSlots {
        pub(crate) fn install() -> Self {
            crate::difftest::fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_003177F0),
                mesh_anim_fake_rand,
                &PREV_RAND,
            );
            Self
        }
    }

    // -- SpeechSystem_StreamWaitCallback fake callees ---------------------
    //
    // The stream-array getters and the bank timer are faked (logging every
    // register at the call); their control values live at a fixed address.

    pub(crate) const STREAM_FAKE_CONTROL: u32 = 0x0080_5000;

    pub(crate) fn stream_fake_log(c: &mut Cpu, target: u32) {
        let ret = c.g[RA][0] as u32;
        crate::difftest::fakes::fake(c, target, ret);
    }

    static PREV_GET_STATE: AtomicUsize = AtomicUsize::new(0);
    static PREV_IS_PLAYING: AtomicUsize = AtomicUsize::new(0);
    static PREV_TIME_LEFT: AtomicUsize = AtomicUsize::new(0);
    static PREV_ADD_TIMER: AtomicUsize = AtomicUsize::new(0);
    static PREV_INSTANCE_SLOT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn stream_fake_get_state(c: &mut Cpu) {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC {
            return run_prev(c, &PREV_GET_STATE);
        }
        stream_fake_log(c, crate::game::sound::bankmonitor::STREAM_ARRAY_GET_STATE);
        c.g[V0][0] = c.bus.read32(STREAM_FAKE_CONTROL) as u64;
    }

    pub(crate) fn stream_fake_is_playing(c: &mut Cpu) {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC {
            return run_prev(c, &PREV_IS_PLAYING);
        }
        stream_fake_log(c, crate::game::sound::bankmonitor::STREAM_ARRAY_IS_PLAYING);
        c.g[V0][0] = c.bus.read32(STREAM_FAKE_CONTROL + 4) as u64;
    }

    pub(crate) fn stream_fake_time_left(c: &mut Cpu) {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC {
            return run_prev(c, &PREV_TIME_LEFT);
        }
        stream_fake_log(c, crate::game::sound::bankmonitor::STREAM_ARRAY_TIME_LEFT);
        c.f[0] = c.bus.read32(STREAM_FAKE_CONTROL + 8);
    }

    pub(crate) fn stream_fake_add_timer(c: &mut Cpu) {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC {
            return run_prev(c, &PREV_ADD_TIMER);
        }
        stream_fake_log(c, crate::game::sound::bankmonitor::STREAM_MONITOR_ADD_TIMER);
    }

    pub(crate) fn stream_fake_instance_slot(c: &mut Cpu) {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC {
            return run_prev(c, &PREV_INSTANCE_SLOT);
        }
        stream_fake_log(c, crate::game::sound::bankmonitor::STREAM_INSTANCE_SLOT);
        c.g[V0][0] = c.bus.read32(STREAM_FAKE_CONTROL + 12) as u64;
    }

    /// Installs the fakes (once per process; see [`crate::difftest::fakes::hook`]).
    pub(crate) struct StreamFakeSlots;

    impl StreamFakeSlots {
        pub(crate) fn install() -> Self {
            use ssx3_ee::s08::*;
            use std::ptr::addr_of_mut;
            crate::difftest::fakes::hook(
                addr_of_mut!(OVERRIDE_002AAE08),
                stream_fake_get_state,
                &PREV_GET_STATE,
            );
            crate::difftest::fakes::hook(
                addr_of_mut!(OVERRIDE_002AB028),
                stream_fake_is_playing,
                &PREV_IS_PLAYING,
            );
            crate::difftest::fakes::hook(
                addr_of_mut!(OVERRIDE_002AAE78),
                stream_fake_time_left,
                &PREV_TIME_LEFT,
            );
            crate::difftest::fakes::hook(
                addr_of_mut!(OVERRIDE_002ADCA0),
                stream_fake_add_timer,
                &PREV_ADD_TIMER,
            );
            crate::difftest::fakes::hook(
                addr_of_mut!(OVERRIDE_002B1220),
                stream_fake_instance_slot,
                &PREV_INSTANCE_SLOT,
            );
            Self
        }
    }

    driven!(oc325_gen_free_slot, ee::s14::f_003d7c38__generated);

    use std::ptr::addr_of_mut;

    /// A fake SND lock/unlock hook and stream-table state: a random nesting
    /// depth; `streams_ready` installs one stream whose request list holds one
    /// node matching handle 0.
    pub(crate) fn snd_world(c: &mut Cpu, r: &mut Rng, streams_ready: bool) {
        c.bus.write32(SND_LOCK_HOOK, FAKE);
        c.bus.write32(SND_UNLOCK_HOOK, FAKE + 0x10);
        c.bus.write8(SND_LOCK_DEPTH, (r.next_u32() & 0xff) as u8);
        let count = if streams_ready { 1 } else { 0 };
        c.bus.write8(SND_STREAM_COUNT, count);
        let stream = DATA + 0x4000;
        let node = DATA + 0x5000;
        c.bus.write32(SND_STREAMS, stream);
        c.bus
            .write32(stream + 0x11c, if streams_ready { node } else { 0 });
        c.bus.write32(node, 0); // next
        c.bus.write32(node + 0xc, 0); // the handle it matches
    }

    // ------------------------------------------------------------ SNDSTRM

    /// Gated slot fakes (the suite runs tests in parallel): a fake runs only
    /// while its magic is at this address of the machine's RAM, else the body
    /// the slot held.
    pub(crate) const OC337_CTRL: u32 = DATA + 0x20_0000;

    /// Arm the fake whose magic is `magic`.
    pub(crate) fn oc337_arm(c: &mut Cpu, magic: u32) {
        c.bus.write32(OC337_CTRL, magic);
    }

    /// Run event seeds: after the fixture, schedule an event at the first
    /// back edge (for both bodies alike).
    pub(crate) fn oc337_events(c: &mut Cpu, seed: u32, entry: u32) -> Events {
        let mut r = Rng(entry as u64 ^ (seed as u64) << 12);
        let mode = schedule(c, &mut r, seed, entry);
        if mode != Events::Off {
            c.next_event = c.cycles + 4;
        }
        mode
    }

    driven!(oc337_gen_find_by_channel, ee::s14::f_003ce378__generated);

    driven!(oc337_gen_sub_index, ee::s14::f_003ce118__generated);

    /// The gate of this module's fakes (in each test machine's RAM).
    pub(crate) const OC375_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC375_MAGIC: u32 = 0x0c37_5a7e;

    /// Scripted results: up to 16 `(target, v0)` pairs (v0 sign-extended).
    pub(crate) const OC375_TAB: u32 = OC375_CTRL + 0x10;

    /// A logged fake (may unwind) whose `v0` comes from the script.
    pub(crate) fn oc375_fake(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        for i in 0..16 {
            if c.bus.read32(OC375_TAB + 8 * i) == target {
                let v = c.bus.read32(OC375_TAB + 8 * i + 4);
                let h = c.g[V1][0];
                c.g[V0][0] = match v {
                    OC375_COIN => h >> 7 & 1,
                    OC375_SMALL => sx(((h >> 9) % 5) as u32).wrapping_sub(2),
                    _ => sx(v),
                };
            }
        }
    }

    /// Scripted `v0` markers: 0 or 1, or -2..2, from the call's hash.
    pub(crate) const OC375_COIN: u32 = 0x7fff_c014;

    pub(crate) const OC375_SMALL: u32 = 0x7fff_5a11;

    /// Script `v0` for calls to `target`.
    pub(crate) fn oc375_script(c: &mut Cpu, target: u32, v0: u32) {
        for i in 0..16 {
            let t = c.bus.read32(OC375_TAB + 8 * i);
            if t == 0 || t == target {
                c.bus.write32(OC375_TAB + 8 * i, target);
                c.bus.write32(OC375_TAB + 8 * i + 4, v0);
                return;
            }
        }
        panic!("oc375 script full");
    }

    /// Fake machine: the gate on, the fakes hooked.
    pub(crate) fn oc375_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc375_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC375_CTRL, OC375_MAGIC);
        r
    }

    macro_rules! oc375_gated {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC375_CTRL) == OC375_MAGIC {
                    return oc375_fake(c, $addr);
                }
                fakes::fall_back(c, &$prev, $gen)
            }
        };
    }

    oc375_gated!(
        oc375_fake_stream_queue,
        OC375_PREV_STREAM_QUEUE,
        0x002a_ad78,
        ee::s08::f_002aad78__generated
    );

    oc375_gated!(
        oc375_fake_radius_vanish,
        OC375_PREV_RADIUS_VANISH,
        0x002a_9988,
        ee::s08::f_002a9988__generated
    );

    oc375_gated!(
        oc375_fake_closer_view,
        OC375_PREV_CLOSER_VIEW,
        0x0028_8940,
        ee::s07::f_00288940__generated
    );

    oc375_gated!(
        oc375_fake_get_be,
        OC375_PREV_GET_BE,
        0x0014_dc80,
        ee::s01::f_0014dc80__generated
    );

    oc375_gated!(
        oc375_fake_get_interface,
        OC375_PREV_GET_INTERFACE,
        0x0014_dd58,
        ee::s01::f_0014dd58__generated
    );

    oc375_gated!(
        oc375_fake_replay_playing,
        OC375_PREV_REPLAY_PLAYING,
        0x0028_8ae0,
        ee::s07::f_00288ae0__generated
    );

    oc375_gated!(
        oc375_fake_bank_add,
        OC375_PREV_BANK_ADD,
        0x002a_cfe0,
        ee::s08::f_002acfe0__generated
    );

    oc375_gated!(
        oc375_fake_get_stream,
        OC375_PREV_GET_STREAM,
        0x002a_b188,
        ee::s08::f_002ab188__generated
    );

    oc375_gated!(
        oc375_fake_set_stream,
        OC375_PREV_SET_STREAM,
        0x002a_bcf8,
        ee::s08::f_002abcf8__generated
    );

    oc375_gated!(
        oc375_fake_match_conditions,
        OC375_PREV_MATCH_CONDITIONS,
        0x003d_85c8,
        ee::s14::f_003d85c8__generated
    );

    oc375_gated!(
        oc375_fake_sample_allowed,
        OC375_PREV_SAMPLE_ALLOWED,
        0x003d_8780,
        ee::s14::f_003d8780__generated
    );

    oc375_gated!(
        oc375_fake_history_find,
        OC375_PREV_HISTORY_FIND,
        0x003d_6e30,
        ee::s14::f_003d6e30__generated
    );

    oc375_gated!(
        oc375_fake_mc_queue_push,
        OC375_PREV_MC_QUEUE_PUSH,
        0x0030_c7c0,
        ee::s10::f_0030c7c0__generated
    );

    oc375_gated!(
        oc375_fake_mc_current,
        OC375_PREV_MC_CURRENT,
        0x0030_aeb8,
        ee::s10::f_0030aeb8__generated
    );

    oc375_gated!(
        oc375_fake_mc_find,
        OC375_PREV_MC_FIND,
        0x0030_b388,
        ee::s10::f_0030b388__generated
    );

    oc375_gated!(
        oc375_fake_mc_type2,
        OC375_PREV_MC_TYPE2,
        0x0030_b8c0,
        ee::s10::f_0030b8c0__generated
    );

    oc375_gated!(
        oc375_fake_mc_find_by_id,
        OC375_PREV_MC_FIND_BY_ID,
        0x0030_b320,
        ee::s10::f_0030b320__generated
    );

    oc375_gated!(
        oc375_fake_mc_sound_sys,
        OC375_PREV_MC_SOUND_SYS,
        0x0028_b180,
        ee::s07::f_0028b180__generated
    );

    oc375_gated!(
        oc375_fake_mc_abort_sound,
        OC375_PREV_MC_ABORT_SOUND,
        0x0029_dbb0,
        ee::s08::f_0029dbb0__generated
    );

    oc375_gated!(
        oc375_fake_mc_be_q1,
        OC375_PREV_MC_BE_Q1,
        0x0015_3e28,
        ee::s01::f_00153e28__generated
    );

    oc375_gated!(
        oc375_fake_mc_be_q2,
        OC375_PREV_MC_BE_Q2,
        0x0015_3dd0,
        ee::s01::f_00153dd0__generated
    );

    oc375_gated!(
        oc375_fake_mc_be_q3,
        OC375_PREV_MC_BE_Q3,
        0x0015_3ed8,
        ee::s01::f_00153ed8__generated
    );

    oc375_gated!(
        oc375_fake_mc_be_q4,
        OC375_PREV_MC_BE_Q4,
        0x0015_3fd8,
        ee::s01::f_00153fd8__generated
    );

    oc375_gated!(
        oc375_fake_mc_be_q5,
        OC375_PREV_MC_BE_Q5,
        0x0015_3e80,
        ee::s01::f_00153e80__generated
    );

    oc375_gated!(
        oc375_fake_mc_be_q6,
        OC375_PREV_MC_BE_Q6,
        0x0015_3d78,
        ee::s01::f_00153d78__generated
    );

    oc375_gated!(
        oc375_fake_find_event,
        OC375_PREV_FIND_EVENT,
        0x003d_7110,
        ee::s14::f_003d7110__generated
    );

    oc375_gated!(
        oc375_fake_find_bank_user_data,
        OC375_PREV_FIND_BANK_USER_DATA,
        0x003d_81f0,
        ee::s14::f_003d81f0__generated
    );

    oc375_gated!(
        oc375_fake_eval_part_choice,
        OC375_PREV_EVAL_PART_CHOICE,
        0x003d_b208,
        ee::s14::f_003db208__generated
    );

    oc375_gated!(
        oc375_fake_pick_weighted,
        OC375_PREV_PICK_WEIGHTED,
        0x003d_8cb0,
        ee::s14::f_003d8cb0__generated
    );

    oc375_gated!(
        oc375_fake_random_no_repeat,
        OC375_PREV_RANDOM_NO_REPEAT,
        0x003d_b5c0,
        ee::s14::f_003db5c0__generated
    );

    oc375_gated!(
        oc375_fake_check_event_masks,
        OC375_PREV_CHECK_EVENT_MASKS,
        0x003d_9ed0,
        ee::s14::f_003d9ed0__generated
    );

    oc375_gated!(
        oc375_fake_resolve_event_parts,
        OC375_PREV_RESOLVE_EVENT_PARTS,
        0x003d_95b8,
        ee::s14::f_003d95b8__generated
    );

    oc375_gated!(
        oc375_fake_sentence_append,
        OC375_PREV_SENTENCE_APPEND,
        0x003d_9ac8,
        ee::s14::f_003d9ac8__generated
    );

    oc375_gated!(
        oc375_fake_match_flags,
        OC375_PREV_MATCH_FLAGS,
        0x003d_b3b8,
        ee::s14::f_003db3b8__generated
    );

    oc375_gated!(
        oc375_fake_find_bank_by_id,
        OC375_PREV_FIND_BANK_BY_ID,
        0x003d_6d50,
        ee::s14::f_003d6d50__generated
    );

    oc375_gated!(
        oc375_fake_notify_part,
        OC375_PREV_NOTIFY_PART,
        0x003d_b040,
        ee::s14::f_003db040__generated
    );

    oc375_gated!(
        oc375_fake_find_bank_type,
        OC375_PREV_FIND_BANK_TYPE,
        0x003d_8330,
        ee::s14::f_003d8330__generated
    );

    oc375_gated!(
        oc375_fake_decode_sample,
        OC375_PREV_DECODE_SAMPLE,
        0x003d_b838,
        ee::s14::f_003db838__generated
    );

    oc375_gated!(
        oc375_fake_notify_play,
        OC375_PREV_NOTIFY_PLAY,
        0x003d_9830,
        ee::s14::f_003d9830__generated
    );

    oc375_gated!(
        oc375_fake_reset_sentence,
        OC375_PREV_RESET_SENTENCE,
        0x003d_9a40,
        ee::s14::f_003d9a40__generated
    );

    oc375_gated!(
        oc375_fake_get_time,
        OC375_PREV_GET_TIME,
        0x003d_b9a0,
        ee::s14::f_003db9a0__generated
    );

    oc375_gated!(
        oc375_fake_free_queue_slot,
        OC375_PREV_FREE_QUEUE_SLOT,
        0x003d_7c38,
        ee::s14::f_003d7c38__generated
    );

    oc375_gated!(
        oc375_fake_alloc_queue_slot,
        OC375_PREV_ALLOC_QUEUE_SLOT,
        0x003d_72a0,
        ee::s14::f_003d72a0__generated
    );

    oc375_gated!(
        oc375_fake_instance_slot,
        OC375_PREV_INSTANCE_SLOT,
        0x002b_1220,
        ee::s08::f_002b1220__generated
    );

    oc375_gated!(
        oc375_fake_current_request,
        OC375_PREV_CURRENT_REQUEST,
        0x002a_b150,
        ee::s08::f_002ab150__generated
    );

    oc375_gated!(
        oc375_fake_add_timer,
        OC375_PREV_ADD_TIMER,
        0x002a_dca0,
        ee::s08::f_002adca0__generated
    );

    oc375_gated!(
        oc375_fake_volume_scale,
        OC375_PREV_VOLUME_SCALE,
        0x002a_b0d0,
        ee::s08::f_002ab0d0__generated
    );

    oc375_gated!(
        oc375_fake_clear_prebuffer,
        OC375_PREV_CLEAR_PREBUFFER,
        0x002b_1248,
        ee::s08::f_002b1248__generated
    );

    oc375_gated!(
        oc375_fake_build_nodes,
        OC375_PREV_BUILD_NODES,
        0x0035_c0e8,
        ee::s11::f_0035c0e8__generated
    );

    oc375_gated!(
        oc375_fake_update_bounds,
        OC375_PREV_UPDATE_BOUNDS,
        0x0035_c040,
        ee::s11::f_0035c040__generated
    );

    oc375_gated!(
        oc375_fake_get_nash,
        OC375_PREV_GET_NASH,
        0x002d_1be0,
        ee::s09::f_002d1be0__generated
    );

    oc375_gated!(
        oc375_fake_world_instance,
        OC375_PREV_WORLD_INSTANCE,
        0x002d_1bd8,
        ee::s09::f_002d1bd8__generated
    );

    oc375_gated!(
        oc375_fake_key_from_aabb,
        OC375_PREV_KEY_FROM_AABB,
        0x0032_8f28,
        ee::s10::f_00328f28__generated
    );

    oc375_gated!(
        oc375_fake_hash_remove,
        OC375_PREV_HASH_REMOVE,
        0x0032_84b8,
        ee::s10::f_003284b8__generated
    );

    oc375_gated!(
        oc375_fake_delete,
        OC375_PREV_DELETE,
        0x0031_7e50,
        ee::s10::f_00317e50__generated
    );

    oc375_gated!(
        oc375_fake_alloc_named,
        OC375_PREV_ALLOC_NAMED,
        0x0031_7d70,
        ee::s10::f_00317d70__generated
    );

    //@FAKES@

    pub(crate) fn oc375_install_fakes() {
        use std::ptr::addr_of_mut;
        // SAFETY: override slots are plain fn pointers; `hook` serialises.
        {
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AAD78),
                oc375_fake_stream_queue,
                &OC375_PREV_STREAM_QUEUE,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002A9988),
                oc375_fake_radius_vanish,
                &OC375_PREV_RADIUS_VANISH,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00288940),
                oc375_fake_closer_view,
                &OC375_PREV_CLOSER_VIEW,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
                oc375_fake_get_be,
                &OC375_PREV_GET_BE,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
                oc375_fake_get_interface,
                &OC375_PREV_GET_INTERFACE,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00288AE0),
                oc375_fake_replay_playing,
                &OC375_PREV_REPLAY_PLAYING,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002ACFE0),
                oc375_fake_bank_add,
                &OC375_PREV_BANK_ADD,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AB188),
                oc375_fake_get_stream,
                &OC375_PREV_GET_STREAM,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002ABCF8),
                oc375_fake_set_stream,
                &OC375_PREV_SET_STREAM,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D85C8),
                oc375_fake_match_conditions,
                &OC375_PREV_MATCH_CONDITIONS,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D8780),
                oc375_fake_sample_allowed,
                &OC375_PREV_SAMPLE_ALLOWED,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D6E30),
                oc375_fake_history_find,
                &OC375_PREV_HISTORY_FIND,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_0030C7C0),
                oc375_fake_mc_queue_push,
                &OC375_PREV_MC_QUEUE_PUSH,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_0030AEB8),
                oc375_fake_mc_current,
                &OC375_PREV_MC_CURRENT,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_0030B388),
                oc375_fake_mc_find,
                &OC375_PREV_MC_FIND,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_0030B8C0),
                oc375_fake_mc_type2,
                &OC375_PREV_MC_TYPE2,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_0030B320),
                oc375_fake_mc_find_by_id,
                &OC375_PREV_MC_FIND_BY_ID,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_0028B180),
                oc375_fake_mc_sound_sys,
                &OC375_PREV_MC_SOUND_SYS,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_0029DBB0),
                oc375_fake_mc_abort_sound,
                &OC375_PREV_MC_ABORT_SOUND,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_00153E28),
                oc375_fake_mc_be_q1,
                &OC375_PREV_MC_BE_Q1,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_00153DD0),
                oc375_fake_mc_be_q2,
                &OC375_PREV_MC_BE_Q2,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_00153ED8),
                oc375_fake_mc_be_q3,
                &OC375_PREV_MC_BE_Q3,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_00153FD8),
                oc375_fake_mc_be_q4,
                &OC375_PREV_MC_BE_Q4,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_00153E80),
                oc375_fake_mc_be_q5,
                &OC375_PREV_MC_BE_Q5,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_00153D78),
                oc375_fake_mc_be_q6,
                &OC375_PREV_MC_BE_Q6,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D7110),
                oc375_fake_find_event,
                &OC375_PREV_FIND_EVENT,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D81F0),
                oc375_fake_find_bank_user_data,
                &OC375_PREV_FIND_BANK_USER_DATA,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DB208),
                oc375_fake_eval_part_choice,
                &OC375_PREV_EVAL_PART_CHOICE,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D8CB0),
                oc375_fake_pick_weighted,
                &OC375_PREV_PICK_WEIGHTED,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DB5C0),
                oc375_fake_random_no_repeat,
                &OC375_PREV_RANDOM_NO_REPEAT,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D9ED0),
                oc375_fake_check_event_masks,
                &OC375_PREV_CHECK_EVENT_MASKS,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D95B8),
                oc375_fake_resolve_event_parts,
                &OC375_PREV_RESOLVE_EVENT_PARTS,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D9AC8),
                oc375_fake_sentence_append,
                &OC375_PREV_SENTENCE_APPEND,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DB3B8),
                oc375_fake_match_flags,
                &OC375_PREV_MATCH_FLAGS,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D6D50),
                oc375_fake_find_bank_by_id,
                &OC375_PREV_FIND_BANK_BY_ID,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DB040),
                oc375_fake_notify_part,
                &OC375_PREV_NOTIFY_PART,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D8330),
                oc375_fake_find_bank_type,
                &OC375_PREV_FIND_BANK_TYPE,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DB838),
                oc375_fake_decode_sample,
                &OC375_PREV_DECODE_SAMPLE,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D9830),
                oc375_fake_notify_play,
                &OC375_PREV_NOTIFY_PLAY,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D9A40),
                oc375_fake_reset_sentence,
                &OC375_PREV_RESET_SENTENCE,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DB9A0),
                oc375_fake_get_time,
                &OC375_PREV_GET_TIME,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D7C38),
                oc375_fake_free_queue_slot,
                &OC375_PREV_FREE_QUEUE_SLOT,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D72A0),
                oc375_fake_alloc_queue_slot,
                &OC375_PREV_ALLOC_QUEUE_SLOT,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002B1220),
                oc375_fake_instance_slot,
                &OC375_PREV_INSTANCE_SLOT,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AB150),
                oc375_fake_current_request,
                &OC375_PREV_CURRENT_REQUEST,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002ADCA0),
                oc375_fake_add_timer,
                &OC375_PREV_ADD_TIMER,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AB0D0),
                oc375_fake_volume_scale,
                &OC375_PREV_VOLUME_SCALE,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002B1248),
                oc375_fake_clear_prebuffer,
                &OC375_PREV_CLEAR_PREBUFFER,
            );
            fakes::hook(
                addr_of_mut!(ee::s11::OVERRIDE_0035C0E8),
                oc375_fake_build_nodes,
                &OC375_PREV_BUILD_NODES,
            );
            fakes::hook(
                addr_of_mut!(ee::s11::OVERRIDE_0035C040),
                oc375_fake_update_bounds,
                &OC375_PREV_UPDATE_BOUNDS,
            );
            fakes::hook(
                addr_of_mut!(ee::s09::OVERRIDE_002D1BE0),
                oc375_fake_get_nash,
                &OC375_PREV_GET_NASH,
            );
            fakes::hook(
                addr_of_mut!(ee::s09::OVERRIDE_002D1BD8),
                oc375_fake_world_instance,
                &OC375_PREV_WORLD_INSTANCE,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_00328F28),
                oc375_fake_key_from_aabb,
                &OC375_PREV_KEY_FROM_AABB,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_003284B8),
                oc375_fake_hash_remove,
                &OC375_PREV_HASH_REMOVE,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_00317E50),
                oc375_fake_delete,
                &OC375_PREV_DELETE,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_00317D70),
                oc375_fake_alloc_named,
                &OC375_PREV_ALLOC_NAMED,
            );
            //@HOOKS@
        }
    }

    crate::difftest::events::driven!(oc692_gen_brp, ee::s13::f_003b6788__generated);

    crate::difftest::events::driven!(oc692_gen_smv, ee::s13::f_003b8160__generated);

    crate::difftest::events::driven!(oc692_gen_ipt, ee::s13::f_003bc0b0__generated);

    crate::difftest::events::driven!(oc692_gen_seed, ee::s13::f_003bc588__generated);

    crate::difftest::events::driven!(oc692_gen_acfg, ee::s13::f_003c0e28__generated);

    crate::difftest::events::driven!(oc692_gen_iic, ee::s13::f_003c1638__generated);

    macro_rules! oc695_fakes {
        ($($name:ident $prev:ident $addr:literal $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC695_CTRL) != OC695_MAGIC {
                        return fakes::fall_back(c, &$prev, ee::$shard::$gen);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*
        };
    }

    oc695_fakes! {}

    driven!(oc696_gen_mix_scaled, ee::s14::f_003cbb78__generated);

    use crate::difftest::DATA as DATA_m2;

    use crate::difftest::DATA as DATA_m5;
    use crate::difftest::DATA as DATA_m6;

    /// The word that arms oc792's callee fakes in a machine's RAM.
    pub(crate) const OC792_CTRL: u32 = DATA_m5 + 0x34_0000;

    pub(crate) const OC792_MAGIC: u32 = 0x0792_f4ce;

    pub(crate) const OC792_AUX: u32 = DATA_m5 + 0x2_0000;

    /// The mailbox word of the fake for `addr` (0: the fake's own result).
    pub(crate) fn oc792_mail(addr: u32) -> u32 {
        DATA_m5 + 0x34_1000 + (addr & 0xffc)
    }

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc792_arm(c: &mut Cpu) {
        c.bus.write32(OC792_CTRL, OC792_MAGIC);
    }

    /// Make the fake for `addr` return `v` in `v0` (stored +3).
    pub(crate) fn oc792_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc792_mail(addr), v.wrapping_add(3));
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox unless it unwound.
    pub(crate) fn oc792_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc792_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 3) as u64;
        }
    }

    macro_rules! oc792_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC792_CTRL) != OC792_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc792_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc792_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc792_fakes!(
        (
            oc792_fk_2a6430,
            OC792_PREV_2A6430,
            ee::s08::OVERRIDE_002A6430,
            ee::s08::f_002a6430__generated,
            0x002a_6430
        ),
        (
            oc792_fk_2ae478,
            OC792_PREV_2AE478,
            ee::s08::OVERRIDE_002AE478,
            ee::s08::f_002ae478__generated,
            0x002a_e478
        ),
        (
            oc792_fk_1a04c8,
            OC792_PREV_1A04C8,
            ee::s03::OVERRIDE_001A04C8,
            ee::s03::f_001a04c8__generated,
            0x001a_04c8
        ),
        (
            oc792_fk_19e498,
            OC792_PREV_19E498,
            ee::s03::OVERRIDE_0019E498,
            ee::s03::f_0019e498__generated,
            0x0019_e498
        ),
        (
            oc792_fk_317e50,
            OC792_PREV_317E50,
            ee::s10::OVERRIDE_00317E50,
            ee::s10::f_00317e50__generated,
            0x0031_7e50
        ),
        (
            oc792_fk_3b6a38,
            OC792_PREV_3B6A38,
            ee::s13::OVERRIDE_003B6A38,
            ee::s13::f_003b6a38__generated,
            0x003b_6a38
        ),
        (
            oc792_fk_3b8530,
            OC792_PREV_3B8530,
            ee::s13::OVERRIDE_003B8530,
            ee::s13::f_003b8530__generated,
            0x003b_8530
        ),
    );

    pub(crate) const OC794_THIS: u32 = DATA_m6 + 0x1_0000;

    use crate::difftest::DATA as DATA_m3;

    pub(crate) use crate::game::ui::uivector::tests::SEEDS_7 as SEEDS;

    /// Gate word: the fakes below answer only while this magic is in the
    /// machine's RAM (the suite runs tests in parallel), else they run the
    /// body their slot held.
    pub(crate) const OC1130_CTRL: u32 = DATA_m2 + 0x2e_0000;

    pub(crate) const OC1130_MAGIC: u32 = 0x1130_c001;

    /// Forced results, one word per fake (`result + 3`; 0 = the fake's own
    /// pointer result).
    pub(crate) const OC1130_MAIL: u32 = DATA_m2 + 0x2f_0000;

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result unless it unwound.
    pub(crate) fn oc1130_fake_body(c: &mut Cpu, addr: u32, idx: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(OC1130_MAIL + 4 * idx);
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        if mail != 0 {
            c.g[V0][0] = sx(mail.wrapping_sub(3));
        }
    }

    macro_rules! oc1130_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1130_CTRL) != OC1130_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1130_fake_body(c, $addr, $idx);
                }
            )*
            pub(crate) fn oc1130_install() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc1130_fakes!(
        (
            oc1130_fake_load_char,
            OC1130_PREV_LOAD_CHAR,
            ee::s03::OVERRIDE_0019E960,
            ee::s03::f_0019e960__generated,
            0x0019_e960,
            0
        ),
        (
            oc1130_fake_poll_models,
            OC1130_PREV_POLL_MODELS,
            ee::s03::OVERRIDE_001A0100,
            ee::s03::f_001a0100__generated,
            0x001a_0100,
            1
        ),
        (
            oc1130_fake_poll_textures,
            OC1130_PREV_POLL_TEXTURES,
            ee::s03::OVERRIDE_0019FD58,
            ee::s03::f_0019fd58__generated,
            0x0019_fd58,
            2
        ),
        (
            oc1130_fake_setup_model,
            OC1130_PREV_SETUP_MODEL,
            ee::s03::OVERRIDE_0019ED80,
            ee::s03::f_0019ed80__generated,
            0x0019_ed80,
            3
        ),
        (
            oc1130_fake_bolt_materials,
            OC1130_PREV_BOLT_MATERIALS,
            ee::s03::OVERRIDE_0019F780,
            ee::s03::f_0019f780__generated,
            0x0019_f780,
            4
        ),
        (
            oc1130_fake_apply_transform,
            OC1130_PREV_APPLY_TRANSFORM,
            ee::s03::OVERRIDE_0019F2D0,
            ee::s03::f_0019f2d0__generated,
            0x0019_f2d0,
            5
        ),
        (
            oc1130_fake_anim_update,
            OC1130_PREV_ANIM_UPDATE,
            ee::s10::OVERRIDE_003123C0,
            ee::s10::f_003123c0__generated,
            0x0031_23c0,
            6
        ),
        (
            oc1130_fake_anim_events,
            OC1130_PREV_ANIM_EVENTS,
            ee::s10::OVERRIDE_00312490,
            ee::s10::f_00312490__generated,
            0x0031_2490,
            7
        ),
        (
            oc1130_fake_emitter_update,
            OC1130_PREV_EMITTER_UPDATE,
            ee::s09::OVERRIDE_002F1A08,
            ee::s09::f_002f1a08__generated,
            0x002f_1a08,
            8
        ),
        (
            oc1130_fake_bolt_update,
            OC1130_PREV_BOLT_UPDATE,
            ee::s09::OVERRIDE_002ECF78,
            ee::s09::f_002ecf78__generated,
            0x002e_cf78,
            9
        ),
        (
            oc1130_fake_sif_set_dma,
            OC1130_PREV_SIF_SET_DMA,
            ee::s13::OVERRIDE_003C43C0,
            ee::s13::f_003c43c0__generated,
            0x003c_43c0,
            10
        ),
        (
            oc1130_fake_sif_send_cmd,
            OC1130_PREV_SIF_SEND_CMD,
            ee::s15::OVERRIDE_004261B0,
            ee::s15::f_004261b0__generated,
            0x0042_61b0,
            11
        ),
        (
            oc1130_fake_isif_send_cmd,
            OC1130_PREV_ISIF_SEND_CMD,
            ee::s15::OVERRIDE_004261F0,
            ee::s15::f_004261f0__generated,
            0x0042_61f0,
            12
        ),
    );

    /// Gate of this module's callee fakes: they answer only while this word
    /// holds `OC1131_MAGIC` (otherwise the bodies they replaced run).
    pub(crate) const OC1131_CTRL: u32 = DATA_m3 + 0x0079_0000;

    pub(crate) const OC1131_MAGIC: u32 = 0x1131_c0de;

    /// The entry count `SND_ReadBigEndian`'s fake returns.
    pub(crate) const OC1131_COUNT: u32 = OC1131_CTRL + 8;

    pub(crate) fn oc1131_gated(c: &mut Cpu) -> bool {
        c.bus.read32(OC1131_CTRL) == OC1131_MAGIC
    }

    /// A callee fake that logs the call and returns (gate on), or runs the
    /// body it replaced (gate off).
    macro_rules! oc1131_fake {
        ($name:ident, $target:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if !oc1131_gated(c) {
                    return fakes::fall_back(c, fakes::prev_cell($name), $generated);
                }
                fakes::fake_call(c, $target);
            }
        };
    }
    #[allow(unused_imports)]
    pub(crate) use oc1131_fake;

    oc1131_fake!(oc1131_fake_new, 0x0031_7e30, ee::s10::f_00317e30__generated);

    oc1131_fake!(
        oc1131_fake_set_state,
        0x001a_39d8,
        ee::s03::f_001a39d8__generated
    );

    oc1131_fake!(
        oc1131_fake_async_load,
        0x003d_f748,
        ee::s14::f_003df748__generated
    );

    oc1131_fake!(
        oc1131_fake_file_load,
        0x003e_1bb8,
        ee::s14::f_003e1bb8__generated
    );

    oc1131_fake!(
        oc1131_fake_mem_free,
        0x003b_5e98,
        ee::s13::f_003b5e98__generated
    );

    oc1131_fake!(
        oc1131_fake_memset,
        0x0041_6210,
        ee::s15::f_00416210__generated
    );

    /// SND_SifDmaKick: a transfer leaves the queue (count -= 2).
    pub(crate) fn oc1131_fake_kick(c: &mut Cpu) {
        if !oc1131_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1131_fake_kick),
                ee::s13::f_003c45e8__generated,
            );
        }
        fakes::fake_call(c, 0x003c_45e8);
        let n = c.bus.read8(SND_DMA_STATE + SND_DMA_QUEUED);
        c.bus
            .write8(SND_DMA_STATE + SND_DMA_QUEUED, n.wrapping_sub(2));
    }

    /// SND_SifDmaQueue: the chunk joins the queue (count += 1).
    pub(crate) fn oc1131_fake_queue(c: &mut Cpu) {
        if !oc1131_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1131_fake_queue),
                ee::s13::f_003c4668__generated,
            );
        }
        fakes::fake_call(c, 0x003c_4668);
        let n = c.bus.read8(SND_DMA_STATE + SND_DMA_QUEUED);
        c.bus
            .write8(SND_DMA_STATE + SND_DMA_QUEUED, n.wrapping_add(1));
    }

    /// SND_ReadBigEndian: returns the count the test put in `OC1131_COUNT`.
    pub(crate) fn oc1131_fake_read_be(c: &mut Cpu) {
        if !oc1131_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1131_fake_read_be),
                ee::s13::f_003c72f8__generated,
            );
        }
        let count = c.bus.read32(OC1131_COUNT);
        fakes::fake_call(c, 0x003c_72f8);
        c.g[V0][0] = sx(count);
    }

    pub(crate) fn oc1131_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc1131_fake_new,
            fakes::prev_cell(oc1131_fake_new),
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001A39D8),
            oc1131_fake_set_state,
            fakes::prev_cell(oc1131_fake_set_state),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF748),
            oc1131_fake_async_load,
            fakes::prev_cell(oc1131_fake_async_load),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E1BB8),
            oc1131_fake_file_load,
            fakes::prev_cell(oc1131_fake_file_load),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B5E98),
            oc1131_fake_mem_free,
            fakes::prev_cell(oc1131_fake_mem_free),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00416210),
            oc1131_fake_memset,
            fakes::prev_cell(oc1131_fake_memset),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003C45E8),
            oc1131_fake_kick,
            fakes::prev_cell(oc1131_fake_kick),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003C4668),
            oc1131_fake_queue,
            fakes::prev_cell(oc1131_fake_queue),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003C72F8),
            oc1131_fake_read_be,
            fakes::prev_cell(oc1131_fake_read_be),
        );
    }

    crate::difftest::events::driven!(oc1132_gen_set_lowpass, ee::s13::f_003b8978__generated);

    pub(crate) use crate::game::fe::splashmanager::tests::OC1142_CTRL;
    pub(crate) use crate::game::fe::splashmanager::tests::OC1142_MAGIC;

    // ---- gated callee fakes (own gate word and mailboxes in machine RAM) --

    /// Gated fakes of the direct callees: with the gate on they log the
    /// call like `fakes::fake_call`, else they run the generated body.
    macro_rules! oc1142_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1142_CTRL) != OC1142_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc1142_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc1142_fakes! {
        (oc1142_fake_init_drop, OC1142_PREV_INIT_DROP, ee::s09::OVERRIDE_002F2598, ee::s09::f_002f2598__generated, 0x002f_2598),
        (oc1142_fake_init_crystal, OC1142_PREV_INIT_CRYSTAL, ee::s09::OVERRIDE_002F2D70, ee::s09::f_002f2d70__generated, 0x002f_2d70),
        (oc1142_fake_set_fx, OC1142_PREV_SET_FX, ee::s13::OVERRIDE_003B82B8, ee::s13::f_003b82b8__generated, 0x003b_82b8),
        (oc1142_fake_free_pan, OC1142_PREV_FREE_PAN, ee::s13::OVERRIDE_003BC530, ee::s13::f_003bc530__generated, 0x003b_c530),
        (oc1142_fake_stop_all, OC1142_PREV_STOP_ALL, ee::s13::OVERRIDE_003B8A38, ee::s13::f_003b8a38__generated, 0x003b_8a38),
        (oc1142_fake_iop_shutdown, OC1142_PREV_IOP_SHUTDOWN, ee::s13::OVERRIDE_003C2268, ee::s13::f_003c2268__generated, 0x003c_2268),
        (oc1142_fake_lock, OC1142_PREV_LOCK, ee::s13::OVERRIDE_003B58A0, ee::s13::f_003b58a0__generated, 0x003b_58a0),
        (oc1142_fake_mem_free, OC1142_PREV_MEM_FREE, ee::s13::OVERRIDE_003B5E98, ee::s13::f_003b5e98__generated, 0x003b_5e98),
        (oc1142_fake_unlock, OC1142_PREV_UNLOCK, ee::s13::OVERRIDE_003B58D8, ee::s13::f_003b58d8__generated, 0x003b_58d8),
        (oc1142_fake_mutex_delete, OC1142_PREV_MUTEX_DELETE, ee::s13::OVERRIDE_003C3358, ee::s13::f_003c3358__generated, 0x003c_3358),
        (oc1142_fake_free_percent, OC1142_PREV_FREE_PERCENT, ee::s13::OVERRIDE_003C6240, ee::s13::f_003c6240__generated, 0x003c_6240),
        (oc1142_fake_latency_zero, OC1142_PREV_LATENCY_ZERO, ee::s13::OVERRIDE_003C51E0, ee::s13::f_003c51e0__generated, 0x003c_51e0),
    }

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }

    /// Gated fakes of the callees (hooked once per process; with the gate off
    /// they run the body they replaced, through the chain in `prev`).
    macro_rules! oc1585_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1585_CTRL) != OC1585_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*
        };
    }

    oc1585_fakes! {}
}
