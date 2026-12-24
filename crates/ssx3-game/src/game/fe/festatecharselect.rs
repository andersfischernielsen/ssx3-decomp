//! `src/fe/festatecharselect.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Frontend states.

// ---------------------------------------------------------------------------
// Front-end states: activate / refresh / shutdown hooks.

// ---------------------------------------------------------------------------
// FE state helpers.

/// `cFEStateCharSelect` preview fields driven by the sticks.
mod select_preview {}

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------
    // Frontend states.

    // ---------------------------------------------------- front-end states

    // ------------------------------------------------------------ stick input
}
