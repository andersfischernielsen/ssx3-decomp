//! `src/camera/trigger/triggeralgorithms.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Active camera trigger list (a linked list of 0x10-byte nodes: id at +0,
// next at +4, flags at +8/+0xc).

// ---------------------------------------------------------------------------
// Camera triggers.

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------------
    // 0x16c918 CameraTriggerMan_Reset.
}
