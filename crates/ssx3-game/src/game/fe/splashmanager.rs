//! `src/fe/splashmanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Splash manager.

// ---------------------------------------------------------------------------
// Tick rate helpers for the lens particles.

/// `cSplashManager` fields used by the update.
mod splash {}

/// Direct callees of the splash manager update.
mod callee {}

// ----------------------------------------------------- cSplashManager_Render

pub(crate) mod oc230_splash {}

// ---------------------------------------------------------------------------
// cSplashManager_AddSplashAllViews (0x2f4118)
