//! `src/ui/uithing.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI object user data / event thread

// ---------------------------------------------------------------------------
// UI text

// ---------------------------------------------------------------------------
// UI animation updates.

// ---------------------------------------------------------------------------
// UI text constructor.

// ---------------------------------------------------------------------------
// UI objects.

// ---------------------------------------------------------------------------
// `UIText_RefreshText` (0x003a0528).
//
// `void UIText::RefreshText(UIText* self)`: resolve the current string and
// either re-wrap it or pass it to the wide-string setter.

// ---------------------------------------------------------------------------
// UIObject_SetAnimParam (0x3a0048)

#[cfg(test)]
pub(crate) mod tests {

    // ---------------------------------------------------------- UIText ctor

    // ------------------------------------------------------------------ UI.
}
