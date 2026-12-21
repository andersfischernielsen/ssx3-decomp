//! `src/ai/motion/wipeoutmotion.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Rider wipeout.

pub(crate) mod wipeout_pose {}

// ---------------------------------------------------------------------------
// RiderWipeoutState_CastGroundRay (0x138960, wipeoutmotion.cpp)

// ---------------------------------------------------------------------------
// RiderWipeoutState_PostUpdateAir (0x137860)

// ---------------------------------------------------------------------------
// RiderWipeoutState_UpdateAir.

// ---------------------------------------------------------------------------
// RiderWipeoutState_Enter (0x136c40)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// RiderWipeoutState_SetVelocity (0x136de0)

// ---------------------------------------------------------------------------
// RiderWipeoutState_UpdateGround (0x137d18, wipeoutmotion.cpp)

// ---------------------------------------------------------------------------
// RiderWipeoutState_PostUpdateRootPose (0x137138)

// ---------------------------------------------------------------------------
// RiderWipeoutState_PostUpdateGround (0x138640)

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------ rider wipeout

    // ------------------------------------------- RiderWipeoutState_PostUpdateAir

    // --------------------------------------- RiderWipeoutState_SetVelocity

    // ------------------------------------------- shared gated fakes

    // ------------------------------------------- RiderWipeoutState_PostUpdateRootPose

    // ------------------------------------------- RiderWipeoutState_PostUpdateGround
}
