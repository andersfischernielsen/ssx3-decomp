//! `src/main/sectionman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (address + the generated shard function, which dispatches through
// its override slot). Entries for calls that the generator emitted as
// `call_indirect` are kept for reference next to the `call_ptr` sites.

#[allow(dead_code)]
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Sections and game state.

// ---------------------------------------------------------------------------
// `SectionMan_QueueSection` (0x22e298): remove every node of `id` from the
// live list (dequeuing each) and append a fresh node for it at the end.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------------
    // Sections and game state.
}
