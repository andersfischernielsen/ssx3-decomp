//! `src/camera/cameraalgorithms.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

pub(crate) use crate::game::fe::feasyncfile::p;
use crate::guest::Addr;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `lh` of `a + off`.
#[inline(always)]
pub(crate) fn lh(c: &mut Cpu, a: u32, off: u32) -> u64 {
    Addr(p(a, off)).lh(c)
}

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
    use super::*;

    use crate::difftest::GAME_GP;

    /// `world` at `gp - 0x848`, camera manager at `world + 0x84`, rider table
    /// at `camera + 0x84`.
    pub(crate) fn world_chain(c: &mut Cpu, world: u32, cameras: u32, riders: u32) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(world + 0x84, cameras);
        c.bus.write32(cameras + 0x84, riders);
    }

    // -----------------------------------------------------------------------
}
