//! `src/ui/uianimation.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI animation

// ---------------------------------------------------------------------------
// `UIAnim_EvalChannel` (0x3971c8): evaluate one animation channel at frame
// `t`: find the key interval containing it and interpolate; 0 outside.

/// `next_event` while [`off_the_clock`] holds events: never in the game; in
/// tests the cycle budget, so a blend that runs away still fails there.
#[cfg(not(test))]
#[cfg(test)]
const HELD: u64 = u64::MAX;

thread_local! {
    /// Animations whose channels were last set to in-between values, and the
    /// frame they were blended from.
    static BLENDED: std::cell::RefCell<std::collections::HashMap<u32, u32>> = Default::default();
}

#[cfg(test)]
pub(crate) mod tests {}
