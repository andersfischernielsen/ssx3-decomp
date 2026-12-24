//! `src/be/beintecon.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// BE rewards.

// ---------------------------------------------------------------------------
// BE character profile.

// ---------------------------------------------------------------------------
// BE_SetCharProfileBoltEquipped (0x151c90)

// ----------------------------------------------- BE_ApplyBoltDependencies

// ---------------------------------------------------------------------------
// BE_InitCharProfileBoltMap (0x151a88)

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------------
    // BE rewards / missions.

    // ---------------------------------------------------------- BE profile

    // ------------------------------------------ BE_ApplyBoltDependencies

    // ----------------------------------------------------------------------
    // BE_InitCharProfileBoltMap
}
