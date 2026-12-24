//! `src/intersect/aifwddiff.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Forward-difference cache (continued).

// ---------------------------------------------------------------------------
// Assorted leaves and leaf loops.

// ---------------------------------------------------------------------------
// Spatial keys.

// ---------------------------------------------------------------------------
// Spatial keys.

// ---------------------------------------------------------------------------
// Spatial hash.

// ---------------------------------------------------------------------------
// RollerModifier_CopyMatrixBlock (0x0000327cc8).

// ---------------------------------------------------------------------------
// AIFwdDiffCache_Get (0x003279d0)
// ---------------------------------------------------------------------------

pub(crate) mod oc230_shm_callee {}

pub(crate) mod spatial_insert {}

// ---------------------------------------------------------------------------
// AIFwdDiffCache_BuildEntry (0x327c00) / AIFwdDiffCache_ResetEntries (0x327c68)

// ---------------------------------------------------------------------------
// SpatialHash_Insert (0x328c20, aifwddiff.cpp)

// ---------------------------------------------------------------------------
// cPS2ChunkResolve_ParseHeader (bxSphereTree_Load).
