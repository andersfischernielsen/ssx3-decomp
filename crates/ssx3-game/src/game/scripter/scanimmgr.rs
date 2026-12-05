//! `src/scripter/scanimmgr.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Script tables.

// ---------------------------------------------------------------------------
// Script animation banks.

// ---------------------------------------------------------------------------
// Script animation banks.

// ---------------------------------------------------------------------------
// Script animation bank manager.

#[cfg(test)]
pub(crate) mod tests {

    // --------------------------------------------------------------- script
}
