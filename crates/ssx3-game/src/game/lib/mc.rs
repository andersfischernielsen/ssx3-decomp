//! `src/lib/mc.cpp`: hand-written memory card (`libmc_*`, `sceMc*`) replacements.

#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {}

/// Memory-card RPC client block (all `sceMc*` share it); +0x24 is the
/// up word (0: every `sceMc*` returns -100).
#[cfg(test)]
pub(crate) const LIBMC_CLIENT: u32 = 0x0052_71c0;

#[cfg(test)]
pub(crate) mod tests {
    use super::ee;

    use crate::difftest::events::driven;

    driven!(gen_sce_mc_sync, ee::s15::f_0040a360__generated);

    driven!(sce_mc_write_gen_driven, ee::s15::f_0040a1a8__generated);
}
