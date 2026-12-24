//! `src/object/spline3d.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Same-shard direct callees used above.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Spline modifier.

// ---------------------------------------------------------------------------
// Spline paths.

// ---------------------------------------------------------------------------
// SplineModifier_GetPathLength (0x3454e8).

#[cfg(test)]
pub(crate) mod tests {

    use ssx3_ee as ee;

    // ------------------------------------------------------ spline modifier

    use crate::difftest::events::driven;

    // -- SplineModifier_GetPathLength ---------------------------------------

    driven!(oc337_gen_path_length, ee::s11::f_003454e8__generated);
}
