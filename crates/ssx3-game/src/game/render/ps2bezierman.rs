//! `src/render/ps2bezierman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the generated aliases, so a replaced callee is reached too).

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------------
    // 0x38aeb0 PS2BezierMan_dtor.
}
