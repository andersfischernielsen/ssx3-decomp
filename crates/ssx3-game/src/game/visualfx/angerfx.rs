//! `src/visualfx/angerfx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Anger FX.

/// `cAngerFX` fields.
pub(crate) mod anger {}

/// One rider's anger slot.
pub(crate) mod anger_slot {}

/// Rider fields used by the anger update.
pub(crate) mod anger_rider {}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Avalanche compression.

// ---------------------------------------------------------------------------
// Avalanche packing / fade.

#[cfg(test)]
pub(crate) mod tests {

    pub(crate) mod anger_2 {}
}
