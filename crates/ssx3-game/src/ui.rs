//! What the rest of the crate uses of the front-end UI. The code is in the typed crates: the HUD
//! elements and their edge in `ssx3-game-fe`, the state manager in `ssx3-game-ui`, the fonts in
//! `ssx3-game-render`, and the HUD messages in `ssx3-game-visualfx` and `ssx3-game-ai`.

use ssx3_ee_rt::funcs::GuestFn;

pub(crate) use ssx3_game_fe::hud_elements::{hud_slide_x, HUD_ORTHO_W};

/// Replacements in this package: none are left at register level.
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `UIState` fields.
pub(crate) mod ui_state {
    /// The state's id, a small number (2 the main menu, 0x13 event
    /// selection, 0x27 the lodge: `crate::menu_layout`).
    pub const ID: u32 = 0xc;
}

/// `UIState` virtual slots.
pub(crate) mod ui_state_vt {
    pub const VPTR: u32 = 0x8;
}
