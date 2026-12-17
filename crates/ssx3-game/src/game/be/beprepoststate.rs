//! `src/be/beprepoststate.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// BEPreRace_GetInterface (0x1565c8)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) const SEEDS: u32 = 40;

    pub(crate) fn w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The BELibrary singleton (`gp - 0x1F04`) and a zeroed dummy object it
    /// points at: without it a library lookup tries to build the whole BE
    /// singleton graph (and allocate from a zeroed heap).
    pub(crate) fn belib(c: &mut Cpu) {
        w(c, GAME_GP - 0x1f04, DATA + 0x8000);
    }

    // ------------------------------------------------------- race flow flags
}

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `base + off` as an effective address (`addu` of the low 32 bits).
#[inline(always)]
pub(crate) fn ea(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}

/// A `gp`-relative global address.
#[inline(always)]
pub(crate) fn gp_rel(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Pre/post-race visibility flags.
