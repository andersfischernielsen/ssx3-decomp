//! `src/lib/deci2` SCE debug-library wrappers.
//!
//! Kept as its own unit (rather than folded into `kernel.rs`, whose address
//! range surrounds it) because the nine calls form one family sharing a
//! single `Deci2Call` helper and one override table, distinct from the
//! kernel syscall stubs on either side.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {}
