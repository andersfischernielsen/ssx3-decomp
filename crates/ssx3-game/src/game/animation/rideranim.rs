//! `src/animation/rideranim.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[allow(unused_imports)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
#[allow(unused_imports)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Direct-call targets (the generated bodies, which dispatch through their own
// override slot when one exists).

// ---------------------------------------------------------------------------
// Rider animation sequencing.

// ---------------------------------------------------------------------------
// Rider animation object.

// ---------------------------------------------------------------------------
// RiderAnim_v03: the rider animation sequencer's per-sequence-end step. The
// sequence-end kind (0..10) selects one of ten handlers through a `.rodata`
// table, then the handler's return value is stored into the rider's animation
// slot array.

// ---------------------------------------------------------------------------
// Direct-call targets (the generated bodies, which dispatch through their own
// override slot when one exists).

// ------------------------------------------------ RiderAnim_UpdateSeqType02

// ------------------------------------------------------- RiderAnim_BlendSeq4

// ---------------------------------------------------------------------------
// Rider animation events.

// ------------------------------------------------ RiderAnim_UpdateSeqType00

// ---------------------------------------------------------------------------
// RiderAnim_BlendSeq2 (0x103cc8)

// ---------------------------------------------------------------------------
// RiderAnim_UpdateSeqType01 (0x104940)

// ---------------------------------------------------------------------------
// RiderAnim_v04 (seg_1218.cpp).

// ---------------------------------------------------------------------------
// RiderAnim_UpdateSeqType07 (0x104358)

// ---------------------------------------------------------------------------
// RiderAnim_PlaySeqThenLoop (0x103ff8)

// ---------------------------------------------------------------------------
// RiderAnim_SaveState (0x104d68)

// ---------------------------------------------------------------------------
// AnimController_ReplaceSequence (0x312b18)

// ---------------------------------------------------------------------------
// RiderAnim_SeqEndType02 (0x104a60)

// ---------------------------------------------------------------------------
// RiderAnim sequence-end handlers (0x104b48, 0x104c18)

// ---------------------------------------------------------------------------
// RiderAnim_SeqEndType00 (0x104ca0)

// ---------------------------------------------------- RiderAnim_SeqEndType03

// ---------------------------------------------------------------------------
// Callees shared by the sequence updaters (reached through the function
// table, as the generated bodies do).

// ---------------------------------------------------------------------------
// RiderAnim_ScrubSeq (0x103be0)

// ---------------------------------------------------------------------------
// RiderAnim_UpdateSeqType0B (0x1043f8)

// ---------------------------------------------------------------------------
// RiderAnim_UpdateSeqType08 (0x1045d8)

// ---------------------------------------------------------------------------
// RiderAnim_UpdateSeqType0E (0x104728)

// ---------------------------------------------------------------------------
// RiderAnim_UpdateSeqType0D (0x1047f0)

// ---------------------------------------------------------------------------
// RiderAnim_SeqEndType01/07/08 (0x104a40, 0x104b98, 0x104bb8)

// ---------------------------------------------------------------------------
// RiderAnim_SeqEndType09 (0x104bd8)

// ---------------------------------------------------------------------------
// RiderAnim_SeqEndType06 (0x104c38)

// ---------------------------------------------------------------------------
// RiderAnim sequence-end handler 0A, event sound, LoadState
// (0x104c80, 0x104cc8, 0x104de0; src/seg/seg_1218.cpp)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    // -------------------------------------------------------------- RiderAnim

    // ------------------------------------------------ RiderAnim_UpdateSeqType02

    // ------------------------------------------------------- RiderAnim_BlendSeq4

    // ------------------------------------------------ RiderAnim_UpdateSeqType00

    // ------------------------------------------------------- rider anim

    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;

    /// Magic word that turns the gated test fakes on. It lives in each test
    /// machine's own RAM (`DATA + 0xf0000`, below the fakes' call log), so the
    /// rest of the suite reaches the fakes' chained-to bodies instead.
    pub(crate) const CTRL: u32 = DATA + 0x0f_0000;

    pub(crate) const MAGIC: u32 = 0x4f43_3332;

    /// The bodies the slots held before a test fake was installed.
    pub(crate) static PREV: [AtomicUsize; 16] = [const { AtomicUsize::new(0) }; 16];

    /// Replace a generated slot with `fake` (once), remembering what it held.
    pub(crate) fn install(slot: *mut fn(&mut Cpu), fake: fn(&mut Cpu), idx: usize) {
        crate::difftest::fakes::hook(slot, fake, &PREV[idx]);
    }

    /// Run the body a slot held before our fake (if any).
    pub(crate) fn chain(c: &mut Cpu, idx: usize, mine: fn(&mut Cpu)) {
        let p = PREV[idx].load(Ordering::Relaxed);
        if p != 0 && p != mine as usize {
            let f: GuestFn = unsafe { std::mem::transmute(p) };
            f(c);
        }
    }

    pub(crate) fn active(c: &mut Cpu) -> bool {
        c.bus.read32(CTRL) == MAGIC
    }

    /// Return to the caller after `cycles`, with `v0`/`v1` clobbered.
    pub(crate) fn fake_ret(c: &mut Cpu, cycles: u64) {
        c.g[V0][0] = c.bus.read32(CTRL + 8) as u64;
        c.g[V1][0] = c.bus.read32(CTRL + 0xc) as u64;
        c.cycles += cycles;
        let ra = c.g[RA][0] as u32;
        c.pc = ra;
    }

    // -- slot 0: RiderAnim_ClearFlagsAndPlayAnim (0x312bd0) ------------------

    // -------------------------------------------------- RiderAnim_SeqEndType00
}
