//! `src/ai/dangerman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Danger manager.

/// `DangerMan` fields.
pub(crate) mod danger {}

// ---------------------------------------------------------------------------
// Danger manager (`cDangerMan`, all_in_one_ai.cpp).
//
// Layout: `+0` the AI/world, `+4` 64 danger sources of 0x1c bytes (`+8`
// state: 0 live, 1 timed, 2 free; `+0x18` object handle), `+0x704` live
// count, `+0x708`, `+0x70c` six rider slots of 12 bytes, `+0x754` a pool of
// 64 zone nodes of 0x10 bytes (`+0` handle, `+4` danger, `+8` references,
// `+0xc` next), `+0xb54` the free zone list, `+0xb58` the active zone list,
// `+0xb5c` the watched rider.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------ DangerMan_Update

    // ------------------------------------------------- DangerMan_AddDanger

    // ---------------------------------------------------- zones in use
}
