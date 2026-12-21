//! `src/bx/seg_1ba100.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// World data relocation.

#[cfg(test)]
pub(crate) mod tests {}
