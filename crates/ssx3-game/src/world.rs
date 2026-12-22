//! World, sections and process lists.
//!
//! Its functions are typed Rust now: `process_passes` and `modifier_passes` in
//! `ssx3-game-object`, `render_passes` in `ssx3-game-main`, `world_update` in `ssx3-game-world`
//! and `fractal_noise` in `ssx3-game-util`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
