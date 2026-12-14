//! `src/fe/festatelegal.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// FE state construction / locale tables.

#[cfg(test)]
pub(crate) mod tests {

    // ---------------------------------------------------------------- FE core

    // --------------------------------------------------- autosave popup timer
}
