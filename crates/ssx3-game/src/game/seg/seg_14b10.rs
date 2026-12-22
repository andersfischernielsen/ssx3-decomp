//! `src/seg/seg_14b10.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// AI manager: race-state selection.

// ---------------------------------------------------------------------------
// Trick_BuildName (0x116950, seg_14B10.cpp `gGenTrickName`)

#[cfg(test)]
pub(crate) mod tests {}
