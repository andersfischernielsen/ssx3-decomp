//! `src/be/beintnetwork.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

// D_0045A280

/// `cBENetworkInterface` fields the singleton constructor initialises.
pub(crate) mod network_interface {}

// ---------------------------------------------------------------------------
// Front-end character/economy helpers.

// ---------------------------------------------------------------------------
// Rider names.

// ---------------------------------------------------------------------------
// BE singletons.

// -0.0333333f

// D_0045AD38

// ---------------------------------------------------------------------------
// Char database.

// ---------------------------------------------------------------------------
// Front end.

// ---------------------------------------------------------------------------
// Option-block copies (a struct assignment of a fixed size).

// ---------------------------------------------------------------------------
// Online (BE) system.

// ---------------------------------------------------------------------------
// BE character database backup.

// ---------------------------------------------------------------------------
// `BEOptionInt_SwapPlayerFlags` (0x14eb08): exchange the two network player
// slots' flag words and ids (a hand-unrolled 6-word swap).

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------- char database singleton

    // ------------------------------------------------------------ front end

    // ------------------------------------------------------- option blocks

    // -------------------------------------------------------------- BE_2 data
}
