//! `src/lib/dev.cpp`: hand-written SCE device (`libdev_*`, `sceDev*`, `sceGs*`) replacements.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {}
