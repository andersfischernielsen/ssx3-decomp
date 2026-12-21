//! `src/be/beprepoststate.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// BEPreRace_GetInterface (0x1565c8)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SEEDS: u32 = 40;

    pub(crate) fn w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

// ---------------------------------------------------------------------------
// Pre/post-race visibility flags.
