//! `src/object/multiparticle.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// AnimCombo_v52 (0x00359140).

/// `cAnimCombo` fields used here.
pub(crate) mod anim_combo {}

// ---------------------------------------------------------------------------
// Particles / modifiers.

// ---------------------------------------------------------------------------
// Animation objects.

// ---------------------------------------------------------------------------
// Rail manager.

// -------------------------------------------- MultiParticle_EmitAtInstances

// ---------------------------------------------------------------------------
// SplineModifier_ctor (0x359460)
// ---------------------------------------------------------------------------

// AnimSpeed2 (float)

// CurrTime2 (float)

// ToTime2 (float): the clamp

// AnimActive2 (byte)

// AnimComplete2 (byte)

// Stop (byte)

// AnimType: the object the step runs on

// Delay (int, frames to wait)

// CurrTime: the frame time

// FrameEnd (float)

// FrameStart (float)

// Flags (halfword)

#[cfg(test)]
pub(crate) mod tests {

    // gp - 0x4618: the 0.01 gain step

    // -----------------------------------------------------------------------
    // 0x359228 AnimDelta_ctor.

    // -------------------------------------------- MultiParticle_EmitAtInstances
}
