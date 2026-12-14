//! `src/fe/festateselectmp.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the generated name of each address, so a later hand-written
// replacement of a callee is reached through its override slot too).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// FE widget messages.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------- FE screen select.
}
