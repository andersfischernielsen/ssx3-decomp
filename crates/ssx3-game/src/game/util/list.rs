//! `src/util/list.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Intra-shard callees the generator called by name (`jal`), plus the
// cross-shard ones it wrote as `call_indirect` (called with `call_ptr`).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI list

// ---------------------------------------------------------------------------
// UI (s13).

// ---------------------------------------------------------------------------
// UI lists and rails.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------------
    // UI.
}
