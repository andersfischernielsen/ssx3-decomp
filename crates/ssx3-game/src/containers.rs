//! The VRAM heap, memory, replay and script leaves: now in the `object`, `mem`, `sys`, `replay` and
//! `wscript` crates.
//!
//! The typed functions replaced all of these bodies. The empty table is what `overrides()` still
//! names.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
