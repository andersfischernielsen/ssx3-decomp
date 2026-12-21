//! `src/render/ps2lightman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Light manager

// ---------------------------------------------------------------------------
// Light manager / UI lists.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------ light / UI lists
}
