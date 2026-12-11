//! `src/ai/airpredictor.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
// ---------------------------------------------------------------------------
// Air predictor and algorithm lists.

// ---------------------------------------------------------------------------
// AirPredictor_Step (0x001139a0)
// ---------------------------------------------------------------------------
#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------- air predictor / algorithm lists
}
