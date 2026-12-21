//! `src/ui/uilistbox.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI list box

// ---------------------------------------------------------------------------
// UI menu

// ---------------------------------------------------------------------------
// UI list box.

// ---------------------------------------------------------------------------
// UIListBox_SetItemText (0x000039a7f0).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // --------------------------------------------------------------- UI list

    // ------------------------------------------------------------------ UI

    /// Writes a pointer-sized word at `at`.
    pub(crate) fn put(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }
}
