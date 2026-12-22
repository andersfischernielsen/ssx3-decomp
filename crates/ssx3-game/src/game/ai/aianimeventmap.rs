//! `src/ai/aianimeventmap.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Direct-call targets.

// ---------------------------------------------------------------------------
// AI animation event map.

pub(crate) mod pick_anim {}

#[cfg(test)]
pub(crate) mod tests {}
