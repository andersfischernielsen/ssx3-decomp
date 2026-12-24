//! `src/fe/ovtemplatedialog.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Formatting and the MPEG2 bit reader.

// ---------------------------------------------------------------------------
// Replay start.

pub(crate) mod game_ui {}

pub(crate) mod game_ui_callee {}

// ---------------------------------------------------------------------------
// GameUI_IsPauseMenuOpen (0x20cba0)

// ---------------------------------------------------------------------------
// GameUI_Update (0x20cfd0)

// ---------------------------------------------------------------- OVScreenReplayMenu_Init

// The front-end screens and states below derive from the UI state base:
// `UIState` constructor at 0x39e2a0 and destructor at 0x39e390, both reached
// through the function table (`call_ptr`). Their vtables sit in the game
// image at 0x47xxxx (the `+8` word of each object).

#[cfg(test)]
pub(crate) mod tests {

    // `EventSelect_HandleInput`: returns 0

    // ------------------------------------------- GameUI_Update

    // ------------------------------------------- GameUI_OpenScreenForState.
}
