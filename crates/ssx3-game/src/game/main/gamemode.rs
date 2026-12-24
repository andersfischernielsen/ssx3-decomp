//! `src/main/gamemode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    // s00

    // s01

    // s03

    // s07

    // s08

    // s09

    // s10

    // s12

    // s13
    pub const UI_LIST_NODE_IS_SENTINEL: Callee = Callee {
        addr: 0x0039_7718,
        f: ee::s13::f_00397718,
    };

    // Cross-shard calls the generator wrote as `call_indirect`.
}

// ---------------------------------------------------------------------------
// GM save/load handlers: `save`/`load` are virtual methods on the handler
// object at `this`; each handler forwards its own state block.

// ---------------------------------------------------------------------------
// Helpers.

// ---------------------------------------------------------------------------
// `GMHandler_Start` (0x238c80): reset the game-mode singleton's fields, clear
// its two 0x28-byte arrays and dispatch its entry vtable function.

// ---------------------------------------------------------------------------
// Game-mode resets and deadlines (tick rate).
//
// The game-mode manager (`gp-0x480`) keeps a deadline at +0x78 that the
// handlers' `v06` callbacks compare with the AI update counter (world ->
// +0x84 -> +0xc -> +0x8, one step per game update): the resets set it to
// `seconds * 60` and `GMHandler0_v06` / `GMHandler9_v06` extend it by
// `seconds * 60`. The 60 is updates per second: at another game rate it is
// [`crate::tick::rate`] (60 at 60), so the deadline is the same wall time.

// Callees of the game-mode handlers (generated addresses).
