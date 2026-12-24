//! `src/fe/ovstatetrophy.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (address + the generated shard function, which dispatches through
// its override slot). Entries for calls that the generator emitted as
// `call_indirect` are kept for reference next to the `call_ptr` sites.

#[allow(dead_code)]
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Keyboard popup.

// ---------------------------------------------------------------------------
// Race progress and game state.

// ---------------------------------------------------------------------------
// `OVScreenReadPrivateMessage_Update` (0x210d20): run the overlay update; if
// the net object is idle, close its popups and set the message flag; when the
// screen has content, read the pending message into it.

// ---------------------------------------------------------------------------
// cKeyboardPopup_SetText (0x00001cb418).

// ---------------------------------------------------------------------------
// cOVStateHUD1P_UpdateRaceProgress (0x20ed20)

pub(crate) mod progress {}

// ---------------------------------------------------------------------------
// RaceProgress_ProjectRider.

// ---------------------------------------------------------------------------
// RaceProgress_UpdateRider.

// ---------------------------------------------------------------------------
// Race progress reset.

// ---------------------------------------------------------------------------
// Keyboard popup.

// ---------------------------------------------------------------------------
// HUD.

// ---------------------------------------------------------------- OVScreenTrophy_OnWidgetAction

// ---------------------------------------------------------------- OVScreenReadPrivateMessage_TransitionIn

// ---------------------------------------------------------------- OVScreenReadPrivateMessage_SetMessageText

// ---------------------------------------------------------------- OVScreenReadPrivateMessage_OnWidgetAction

// ---------------------------------------------------------------- OVScreenProfileSavePDA_ctor

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------------
    // Race progress / game state.

    // ---- cAngerFX_Render (0x2d5048) ----

    // ---------------------------------------- cOVStateHUD1P_UpdateRaceProgress

    // RaceProgress_ProjectRider ------------------------------------------

    // RaceProgress_UpdateRider -------------------------------------------

    // -------------------------------------------------------- lobby pages
}
