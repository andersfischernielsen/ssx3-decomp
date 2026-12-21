//! `src/camera/cameracontroller.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Camera algorithms.

// ---------------------------------------------------------------------------
// Camera controller / algorithm constructors.

// ---------------------------------------------------------------------------
// Camera controllers.

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------------
    // Camera controller / algorithm constructors.

    // -----------------------------------------------------------------------
    // 0x15ce98 ManualCamController_ResetForRider.
}
