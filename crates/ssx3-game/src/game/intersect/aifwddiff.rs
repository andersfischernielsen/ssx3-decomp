//! `src/intersect/aifwddiff.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Forward-difference cache (continued).

// ---------------------------------------------------------------------------
// Assorted leaves and leaf loops.

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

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

/// `reg + off` (the low word of a GPR as a base address).
#[inline(always)]
pub(crate) fn oc230_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// `sx(a + b)` of two GPR low words.
#[inline(always)]
pub(crate) fn oc230_add(c: &Cpu, a: usize, b: usize) -> u64 {
    sx(r32(c, a).wrapping_add(r32(c, b)))
}

/// `sx(reg << n)`.
#[inline(always)]
pub(crate) fn oc230_sll(c: &Cpu, reg: usize, n: u32) -> u64 {
    sx(r32(c, reg) << n)
}

pub(crate) mod spatial_insert {}

// ---------------------------------------------------------------------------
// AIFwdDiffCache_BuildEntry (0x327c00) / AIFwdDiffCache_ResetEntries (0x327c68)

// ---------------------------------------------------------------------------
// SpatialHash_Insert (0x328c20, aifwddiff.cpp)

// ---------------------------------------------------------------------------
// cPS2ChunkResolve_ParseHeader (bxSphereTree_Load).

#[cfg(test)]
pub(crate) mod tests {

    // --------------------------------------------------- assorted leaves

    // ---- Collide_SphereVsBoxEdges (0x329590) ----

    // -- 0x00328660 SpatialHash_InsertAtKey ------------------------------------

    // ------------------------------------------- cPS2ChunkResolve_ParseHeader
}
