//! `src/be/beintcharacter.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// BE_GetRiderCharDBWeight (0x14ef30)

// ---------------------------------------------------------------------------
// BE_GetRiderSizeScale (0x14efa8)

#[cfg(test)]
pub(crate) mod tests {}
