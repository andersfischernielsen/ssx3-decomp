//! `src/ui/uimenu.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI pair / texture manager.

// ---------------------------------------------------------------------------
// UI objects.

// ---------------------------------------------------------------------------
// `UIMenu_Render` (0x0039b6a0).
//
// `void UIMenu::Render(UIMenu* self, float x, float y)`: refresh the scroll
// range, then walk the item list, offsetting each item by the menu position
// and issuing its render call.

pub(crate) mod oc445_callee {}

// ---------------------------------------------------------------------------
// UIMenu_SetSelection.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------------
    // UI objects.

    // ------------------------------------------------------------------
    // UI render / texture manager.
}
