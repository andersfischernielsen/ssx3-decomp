//! Work package A5, sound and files: native in
//! `ssx3_game_sys::{snd_lookup, snd_handles, snd_memory, ea_stream_file}`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
