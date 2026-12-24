//! `src/be/beintscore.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (address + the generated shard function, which dispatches through
// its override slot). Entries for calls that the generator emitted as
// `call_indirect` are kept for reference next to the `call_ptr` sites.

#[allow(dead_code)]
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Front-end scores.

// ---------------------------------------------------------------------------
// Score singleton.

// ---------------------------------------------------------------------------
// BE scores.

// ---------------------------------------------------------------------------
// `BEScoreInt_GetEventBestPlace` (0x1558f8): return the event record's best
// place for a rider, or -1 when the profile is unavailable or out of range.
