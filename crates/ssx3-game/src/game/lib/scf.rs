//! `src/lib/scf.cpp`: hand-written system configuration (`libscf_*`, `sceScf*`) replacements.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
