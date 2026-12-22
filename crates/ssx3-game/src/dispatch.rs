//! Small forwarding functions. All of them are typed functions in the area crates
//! now: `ssx3-game-ai`, `ssx3-game-camera`, `ssx3-game-render` and `ssx3-game-sys`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
