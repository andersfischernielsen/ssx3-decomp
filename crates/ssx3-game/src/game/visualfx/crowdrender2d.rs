//! `src/visualfx/crowdrender2d.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// 2D crowd / fog particles.

// ---------------------------------------------------------------------------
// cCrowdAnim2D_StepFrame (0x2dba08)

#[cfg(test)]
pub(crate) mod tests {}
