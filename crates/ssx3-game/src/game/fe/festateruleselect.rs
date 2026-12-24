//! `src/fe/festateruleselect.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Small leaves.

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// Widget actions.

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------------
    // 0x1926f0 cFEStateBraggingRights_InitPlayerRows.

    // -----------------------------------------------------------------------
    // 0x191c68 cFEStateRuleSelect_OnWidgetAction.
}
