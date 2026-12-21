//! `src/worldpainter/worldpainterqueryctor.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Cells.

/// `WorldObject` fields.
pub(crate) mod obj {}

// ---------------------------------------------------------------------------
// World painter.

// ---------------------------------------------------------------------------
// World painter query: the cell a key falls in.

// ---------------------------------------------------------------------------
// World painter query list.

#[cfg(test)]
pub(crate) mod tests {}
