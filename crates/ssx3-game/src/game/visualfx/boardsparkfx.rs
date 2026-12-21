//! `src/visualfx/boardsparkfx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Board spark rendering.

/// `sSpark`: board spark particles.
pub(crate) mod spark {}

// ---------------------------------------------------------------------------
// Board wake strip rendering.

/// The renderer object (`cGfx`) at gp-0x854.
pub(crate) mod gfx {}

// ---------------------------------------------------------------------------
// `cBoardSparkFX_dtor` (0x2da8e8) and `cBoardWakeFX_dtor` (0x2dcda0).

#[cfg(test)]
pub(crate) mod tests {}
