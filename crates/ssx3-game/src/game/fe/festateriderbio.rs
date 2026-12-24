//! `src/fe/festateriderbio.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct calls through the generated function (which dispatches into the
/// replacement when one is installed).
pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// cFEStateRiderDetail_OnActivate.

// ---------------------------------------------------------------------------
// SndPlayParams_dtor.

#[cfg(test)]
pub(crate) mod tests {}
