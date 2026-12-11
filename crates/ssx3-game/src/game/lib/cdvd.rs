//! `src/lib/cdvd.cpp`: hand-written CD/DVD (`libcdvd_*`, `sceCd*`) replacements.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
