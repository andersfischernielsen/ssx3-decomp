//! Work package E1, the EA SND library core: native in
//! `ssx3_game_sys::{snd_handles, snd_memory}`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
