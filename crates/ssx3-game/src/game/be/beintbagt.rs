//! `src/be/beintbagt.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// BAGT singleton.

// ---------------------------------------------------------------------------
// BAGT trick records: 20-byte records at `D_0045AEB8`.

// ---------------------------------------------------------------------------
// BE bag tricks.

// ---------------------------------------------------------------------------
// BEBAGTInt_GetUberTrickSlotValue (0x14fea8, beintbagt.cpp)

// ---------------------------------------------------------------------------
// BEBAGTInt_GetTrickAnim (0x150198)

// ---------------------------------------------------------------------------
// BEBAGTInt_GetTrickPoints / GetTrickPoints2 (0x150528 / 0x150540)

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------------
    // BAGT trick records.
}
