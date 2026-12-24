//! `src/lib/pad.cpp`: hand-written gamepad (`libpad_*`, `scePad*`) replacements.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {}
