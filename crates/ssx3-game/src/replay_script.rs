//! Replay, scripts and game module: now in the `replay`, `wscript` and `main` crates.
//!
//! The typed functions replaced all of these bodies. The empty table is what `overrides()` still
//! names.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
