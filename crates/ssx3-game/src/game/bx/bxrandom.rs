//! `src/bx/bxrandom.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Rand_NextMain (0x3177f0)

// ---------------------------------------------------------------------------
// Rand_NextGame (0x317810)

// ---------------------------------------------------------------------------
// Rand_SaveGameState (0x3178e0)

// ---------------------------------------------------------------------------
// Rand_FloatRange (0x317830)

/// `Rand_NextGame` (0x317810).
pub const OC331_RAND_NEXT_GAME: Callee = Callee {
    addr: 0x0031_7810,
    f: ee::s10::Rand_NextGame,
};

// ---------------------------------------------------------------------------
// Rand_SeedMain (0x3177c8)

// ---------------------------------------------------------------------------
// Rand_FloatSpread (0x317890)

// ---------------------------------------------------------------------------
// Rand_RestoreGameState (0x317908)

// ---------------------------------------------------------------------------
// Rand_GetDefaultState (0x317930)

#[cfg(test)]
pub(crate) mod tests {}
