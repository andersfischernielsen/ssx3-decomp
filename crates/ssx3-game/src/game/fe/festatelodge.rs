//! `src/fe/festatelodge.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// FE state: lodge rider detail.

#[cfg(test)]
pub(crate) mod tests {

    // UIScreen_FindObject (0x39d860)

    // getNumOwnedCheatChars (0x1577a0)

    // attribute level cost (0x150e50)

    // UIScreen_LookupValue (0x39c778)
}
