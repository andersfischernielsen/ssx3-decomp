//! Work package E2: `SSXAudioSystem` and the bank monitors. All of it is native in
//! `ssx3_game_sound::{audio_update, bank_instance, bank_timers, board_loops}`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
