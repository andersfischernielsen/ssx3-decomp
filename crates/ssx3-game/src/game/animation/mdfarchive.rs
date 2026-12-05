//! `src/animation/mdfarchive.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Animation maps.

// ---------------------------------------------------------------------------
// Animation.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------- comparators

    // ------------------------------------------------------------------
    // Animation maps and camera triggers.

    // ------------------------------------------------------------ Animation.
}
