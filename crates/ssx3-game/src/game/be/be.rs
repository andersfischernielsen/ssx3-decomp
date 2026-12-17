//! `src/be/be.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

pub(crate) use crate::game::camera::camera::gp;

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Collected-mission bit fields and the save round-trip.

// ---------------------------------------------------------------------------
// Completed-mission counts and save writing.

// ---------------------------------------------------------------------------
// Save-image sizes and singletons.

// ---------------------------------------------------------------------------
// BE library.

// ---------------------------------------------------------------------------
// BE library.

// ---------------------------------------------------------------------------
// BELibrary_SaveState (0x14df08)

#[cfg(test)]
pub(crate) mod tests {

    // -------------------------------------------------------- BE_2 library
}
