//! `src/camera/trigger/cameratriggerman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Return addresses of the four `GetView` bodies: the addresses their calls
/// come back to, relative to the function's entry.
pub(crate) mod ret {}

/// Fields of a line-bound object (the matrix source).
pub(crate) mod line_bound {}

// ---------------------------------------------------------------------------
// Camera triggers.

// ---------------------------------------------------------------------------
// Camera bound object.

// ---------------------------------------------------------------------------
// Line-bound endpoints.

// ---------------------------------------------------------------------------
// CameraTriggerMan_EmptyGlobalCall.

// ---------------------------------------------------------------------------
// Camera trigger stack and array element destructors.

// ---------------------------------------------------------------------------
// `CameraTriggerMan_PopTriggerStack` (0x0016d260).
//
// `int CameraTriggerMan::PopTriggerStack(TriggerStack* s, int key, int* changed,
//  int* out)`: remove `key` from the stack; report whether the top changed.

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// CameraTriggerMan_UpdateForRider.

// ---------------------------------------------------------------------------
// Camera trigger file reading.

#[cfg(test)]
pub(crate) mod tests {

    // CameraTriggerMan_ReadTriggerAction fixture: the three callees are gated
    // fakes; the action's type word decides the path.
}
