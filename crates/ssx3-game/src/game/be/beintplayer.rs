//! `src/be/beintplayer.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::guest::Addr;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Player slots. `BENewPlayerInt_GetSlot` (0x147798) computes
// `0x534fe0 + slot*28`; these functions inline that arithmetic.

// ---------------------------------------------------------------------------
// Singleton destructors: free the singleton and clear its gp slot.

// ---------------------------------------------------------------------------
// BECharInt attribute bytes. The character state is `char * 0x46` plus the
// character's record (0x530000 + 0x5538 + 8*char - char); each attribute is one
// byte at +index.

// ---------------------------------------------------------------------------
// Character resets and bulk attribute writes.

// ---------------------------------------------------------------------------
// New-player slots.

// ---------------------------------------------------------------------------
// New-player object.

// ---------------------------------------------------------------------------
// BE getters/setters.

// ---------------------------------------------------------------------------
// Front end and BE wrappers.

// ---------------------------------------------------------------------------
// Beast character controller.

#[inline(always)]
pub(crate) fn lh(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lh(c)
}

// ---------------------------------------------------------------------------
// `BENewPlayerInt_GetName` (0x147170): the player-name interface: if the
// fixed 28-byte name slot for `id` is empty, format the profile's name into it
// and copy it to ASCII; either way return the slot.

// ---------------------------------------------------------------------------
// New player defaults.

// ---------------------------------------------------------------------------
// BE new-player flags.

// ---------------------------------------------------------------------------
// BENewPlayerInt_IsSharingCharRecord (0x1477e8, beintnewrace.cpp).

// ------------------------------------------------- BECharInt_GetOverallRating

// ---------------------------------------------------------------------------
// BENewPlayerInt_GetAltCharacter (0x147410)

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------------
    // BE getters/setters.

    // ----------------------------------------------------------- front end

    // ------------------------------------------------------------------
    // Beast character controller.

    // ------------------------------------------------------------------
    // BENewPlayerInt_IsSharingCharRecord (0x1477e8).
}
