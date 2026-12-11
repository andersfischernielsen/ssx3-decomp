//! `src/fe/festatetransition.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {

    // --------------------------------------------------- state transition
}
