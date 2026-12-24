//! `src/main/gamestate.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    // Cross-shard calls the generator emitted as `call_indirect` (direct
    // `jal`s whose target lives in another shard).
}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Input sync.

// ---------------------------------------------------------------------------
// Game state / mode dispatch.

// ---------------------------------------------------------------------------
// Game state.

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gw(c: &Cpu, off: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Input sync.

// ---------------------------------------------------------------------------
// Input.

// ---------------------------------------------------------------------------
// GameStateRestartRace_SaveState (0x235f48)

// ---------------------------------------------------------------------------
// GameStateReset_SaveState (0x235990)

// ---------------------------------------------------------------------------
// GameState_*_SaveState wrappers (0x236fa8, 0x236ec8, 0x236d60, 0x236b70)

// ---------------------------------------------------------------------------
// GameState*_SaveState (0x236af8, 0x2361c8, 0x234eb8, 0x234de0, 0x233bd0,
// 0x233b90)
//
// Six identical gcc forwarding wrappers: a 0x10 frame holding `ra`, one call
// to the base `GameState_SaveState(self, serialiser)` and a plain return.
