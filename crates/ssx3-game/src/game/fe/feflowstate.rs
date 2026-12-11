//! `src/fe/feflowstate.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Front-end flow state.

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {}
