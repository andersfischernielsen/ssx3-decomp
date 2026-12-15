//! `src/camera/cameraalgorithms.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use ssx3_ee_rt::funcs::GuestFn;


/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// `GameCamera_ResetAll` (0x0015db58).
//
// `void GameCamera_ResetAll()`: reset the chase camera state of both camera
// slots of the race manager.

#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// ---------------------------------------------------------------------------
// `GameCamera_ResetAllChaseAlgorithms` (0x15dae0), `cCamera_snapChaseControllers`.
//
// `void GameCamera_ResetAllChaseAlgorithms()`: snap the chase controllers of
// the race manager's two camera slots. Slot 0 always gets its algorithm's
// snap call; slot 1 only when the rider count is at least 2.
#[cfg(test)]
pub(crate) mod tests {




    // -----------------------------------------------------------------------
}
