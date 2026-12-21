//! `src/object/instancenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and field offsets.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Process nodes.

pub(crate) mod inode {}

// ---------------------------------------------------------------------------
// Instance_GetNodeMatrix

// ---------------------------------------------------------------------------
// WorldObj_dtor (0x34fbf0, instancenode.cpp)

// ---------------------------------------------------------------------------
// WorldObj_GetBoundBox (0x350570).

// ---------------------------------------------------------------------------
// WorldObj_RunKillScript (0x34fcc0).

// ---------------------------------------------------------------------------
// WorldObj_KillRestorable (0x34fd00).

// ---------------------------------------------------------------------------
// WorldObj_BuildMatrices (0x350288)

#[cfg(test)]
pub(crate) mod tests {

    // -- 0x00350570 WorldObj_GetBoundBox --------------------------------------
}
