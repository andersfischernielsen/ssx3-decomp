//! `src/render/irradiance.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Render / FE.

// ---------------------------------------------------------------------------
// Irradiance_Load (0x0038acd0).
//

#[cfg(test)]
pub(crate) mod tests {}
