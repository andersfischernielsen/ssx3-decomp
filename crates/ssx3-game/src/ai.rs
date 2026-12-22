//! AI, back-end interfaces and race logic: ported to the typed crates
//! `ssx3-game-ai` and `ssx3-game-be`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
