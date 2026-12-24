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
