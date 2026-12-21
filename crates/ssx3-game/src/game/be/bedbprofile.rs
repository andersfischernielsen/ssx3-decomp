//! `src/be/bedbprofile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct-call targets (dossier callees, found by address in `generated/ee`).
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// BE_TestCharProfileFlag (bedbprofile.cpp).

/// `cBELibrary_locationDB`: 100-byte event records, the medal category at +0x54.
#[allow(dead_code)]
pub(crate) const OC631_LOCATION_DB: u32 = 0x0043_d950;

#[cfg(test)]
pub(crate) mod tests {

    // --------------------------------------------------- profile flags
}
