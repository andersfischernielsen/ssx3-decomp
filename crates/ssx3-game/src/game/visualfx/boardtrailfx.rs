//! `src/visualfx/boardtrailfx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

pub(crate) use crate::game::visualfx::boardwakefx::gp;

use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// RiderBase_RenderPowerUpTrail.

/// `RiderBase` fields used by the power-up trail.
pub(crate) mod trail {}

/// Stack layout of the trail: four vertex arrays of 7 vertices (0x150
/// bytes) from sp+0, their counts at sp+0x540.., the colour at sp+0x550
/// (alpha, r, g, b).
pub(crate) mod trail_sp {}

// ---------------------------------------------------------------------------
// Rider power-up trail.

/// `RiderBase` trail state used by the update.
pub(crate) mod power_trail {}

/// `Rider` fields read here.
pub(crate) mod pt_rider {}

// ---------------------------------------------------------------------------
// Board-trail wake effect.

/// `cBoardTrailFX` (a wake tail attached to a rider) field offsets.
pub(crate) mod board_trail {}

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct `jal`s (one shard-local alias each).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Cut-scene transitions.

/// `sll` on a register value (`sx` of the 32-bit result, as the generator
/// writes it).
#[inline(always)]
pub(crate) fn shl32_2(v: u64, n: u32) -> u64 {
    sx((v as u32) << n)
}

/// 32-bit wrapping add of two register values.
#[inline(always)]
pub(crate) fn add32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

// ---------------------------------------------------------------------------
// Visual effects, memory manager, input, animation, render.

// ---------------------------------------------------------------------------
// Board trail FX.

// ---------------------------------------------------------------------------
// 0x002ebe20 TransitionEffect_ctorRandom2
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Register and address helpers.

// ---------------------------------------------------------------------------
// cBoardTrailFX_Update.

pub(crate) mod trail_emit {}

// ---------------------------------------------------------------------------
// cBoardTrailFX_RenderBatch (0x2ea538)

// ---------------------------------------------------------------------------
// cCutSceneTransitionMan_Update (0x2ea900)

pub(crate) mod transition_rect {}

// ---------------------------------------------------------------------------
// 0x002ec060 cCircle_TObj_Draw

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------- visual fx and memory

    // -- 0x001b7650 cFEStateNetAccountMem_ShowPopup ---------------------

    // -- 0x002ebe20 TransitionEffect_ctorRandom2 ------------------------

    // -- cCircle_TObj_Draw --------------------------------------------------
}
