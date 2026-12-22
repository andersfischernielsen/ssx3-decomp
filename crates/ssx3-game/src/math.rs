//! Maths, random numbers and the C library's float helpers: now in the `util`, `bx`, `camera`,
//! `seg`, `sound`, `main` and `sys` crates.
//!
//! The typed functions replaced all of these bodies. The empty table is what `overrides()` still
//! names.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
