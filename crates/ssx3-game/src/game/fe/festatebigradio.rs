//! `src/fe/festatebigradio.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI object alpha.

// ---------------------------------------------------------------------------
// FE state: bragging rights.

// ---------------------------------------------------------------------------
// Bragging rights screen.
