//! `src/be/beintnewrace.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the names the generated bodies call them by).

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// New race.

// ---------------------------------------------------------------------------
// New race tables.

// ---------------------------------------------------------------------------
// New-race / character / bolt / reward tables.

// ---------------------------------------------------------------------------
// New race.

// ---------------------------------------------------------------------------
// Races.

// ---------------------------------------------------------------------------
// Fixed addresses (the original materialises these with `lui`/`addiu` pairs).

// ---------------------------------------------------------------------------
// BE race/player/BAGT table getters.

// ---------------------------------------------------------------------------
// BENewRaceInt track lookups and BE_CopyProfile.

// ---------------------------------------------------------------------------
// `BENewRaceInt_GetEventRecordTarget` (0x1456a0): map a (row, mode) pair to a
// score/record table value; modes 6..11 are invalid (-1). Rows below 14 use
// the first table, others the second; modes 4/5 use the neighbouring entries
// and mode 4 the base value while 5 scales by 100.

// ---------------------------------------------------------------------------
// Front end: race event target.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------- race settings

    // -----------------------------------------------------------------------
    // 0x144df0 BENewRaceInt_SetEventType, 0x1451e8 BENewRaceInt_SetEvent.
}
