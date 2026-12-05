//! `src/animation/rideranimbase.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
pub(crate) use crate::game::visualfx::boardwakefx::p;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// AnimSequence trigger lists (0x0031_38xx / 0x0031_39xx / 0x0031_35xx).

/// Trigger-chain node layout (stride 0x10 in practice; only the first four
/// words are used by the firing helpers).
pub(crate) mod trigger {}

// ---------------------------------------------------------------- AnimSequence

/// Direct-call targets of the animation functions (shard s10).
pub(crate) mod anim_callee {}

/// `AnimSequence` layout used here (tracks of 0x1c bytes from +0).
pub(crate) mod seq {}

/// `AnimDataBase_EvalChanCurves` entry points and jump tables.
pub(crate) mod eval {}

// ---------------------------------------------------------------------------
// Callees reached through the generated function table, and fixed addresses.

#[allow(dead_code)]
pub(crate) mod callee {}

pub(crate) const OPERATOR_NEW_NAMED2_ADDR: u32 = 0x0031_7e30;

// ---------------------------------------------------------------------------
// AnimController.

// ---------------------------------------------------------------------------
// AnimController_DispatchEndEvents (0x312490).

/// `sw v` to `a + off`.
#[inline(always)]
pub(crate) fn sw(c: &mut Cpu, a: u32, off: u32, v: u64) {
    Addr(p(a, off)).sw(c, v);
}

// ---------------------------------------------------------------------------
// `AnimController_PlayAnimDirect` (0x003129e0).
//
// `void AnimController::PlayAnimDirect(AnimController* self, AnimTable* table,
//  int anim, AnimSeqList* seq, float speed, int flags)`: resolve the table
// entry, look up its bank, play the animation and record the sequence.

pub fn anim_controller_play_anim_direct(c: &mut Cpu) {
    guest(c, |c| {
        'b_312a38: {
            c.cycles += 19;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S1][0] = c.g[A1][0];
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[S2][0] = c.g[A0][0];
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[S4][0] = c.g[A2][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.mov_s(20, 12);
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[RA][0] = sx(0x00312a18);
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x003115c8, 0x00312a18)?;
            c.mtc1(0, 0);
            c.c_lt_s(20, 0);
            let t = !c.fcc();
            c.g[S3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
            if t {
                break 'b_312a38;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x00312a34);
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x003115c8, 0x00312a34)?;
                c.lwc1(20, (c.g[V0][0] as u32).wrapping_add(0x10));
                break 'b_312a38;
            }
        }
        c.cycles += 25;
        c.g[V0][0] = 0x490000;
        c.g[S0][0] = sx((c.g[S3][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x27f8));
        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x50));
        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A1][0] = sx((c.g[S3][0] as u32) << 3);
        c.g[T1][0] = c.lw(c.g[V0][0] as u32);
        c.g[A2][0] = c.g[S1][0];
        c.g[A3][0] = c.g[S4][0];
        c.mov_s(12, 20);
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
        c.g[RA][0] = sx(0x00312a70);
        c.g[T0][0] = 0x1;
        call_ptr(c, 0x00311f00, 0x00312a70)?;
        c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[S0][0] as u32));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sw(c.g[S0][0] as u32, c.g[V0][0]);
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// AnimDataBase_DecodeChanCache (0x3130a8)

// ---------------------------------------------------------------------------
// AnimController_TransformRoots (0x311bf0)

// ---------------------------------------------------------------------------
// AnimController_SampleAnimPose (0x312660)

// ---------------------------------------------------------------------------
// AnimController_PlayAnimImpl (0x311f00)

#[cfg(test)]
pub(crate) mod tests {
    /// Gate and mailbox words of the fakes below (one gate word per test,
    /// each in the machine's own RAM, beyond the fakes' call log).
    pub(crate) const OC1495_MAGIC: u32 = 0x1495_0001;
}
