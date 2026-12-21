//! `src/be/beintreward.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {

    // Camera / reward front end (shard 1..4).
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Front-end rewards.

// ---------------------------------------------------------------------------
// Callees.

// ---------------------------------------------------------------------------
// Rewards file.

// ---------------------------------------------------------------------------
// Reward entries and counts.

// ---------------------------------------------------------------------------
// Reward index arithmetic.
//
// The reward arrays are addressed as `0x4a6ca8 + a*0x9b50 + b*0xf88`; a second
// index adds `+ k*0x9b50`. `TestReward`/`SetReward` then index a bit array at
// that base + a per-type offset.

// ---------------------------------------------------------------------------
// Rewards file: destructor.

// ---------------------------------------------------------------------------
// BE int rewards / camera.

// ---------------------------------------------------------------------------
// BE reward / score wrappers (rider index -> profile + character).

// ---------------------------------------------------------------------------
// Back-end rewards and bolt (grind-rail) lookups.

// ---------------------------------------------------------------------------
// BE reward goals.

// ---------------------------------------------------------------------------
// BE profile/stat helpers.

// ---------------------------------------------------------------------------
// Reward thresholds.

// ---------------------------------------------------------------------------
// BE rewards.

// ---------------------------------------------------------------------------
// BE medals.

/// `gMedalsInfo[3][4][5]`: 2-byte `{event, location}` entries, the
/// location stride 2, the row stride 0xa and the table stride 0x28.
#[allow(dead_code)]
pub(crate) const BE_MEDALS_INFO: u32 = 0x0045_aad8;

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------------
    // 0x158960 BERewardInt_GetEventRecordValue.

    // -----------------------------------------------------------------------
    // Rewards, bolts.

    // --------------------------------------------------------- memory card
}
