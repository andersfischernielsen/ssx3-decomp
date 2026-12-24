//! `src/be/beprepoststate.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// BEPreRace_GetInterface (0x1565c8)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // ------------------------------------------------------- race flow flags
}

// ---------------------------------------------------------------------------
// Register and memory helpers.

// ---------------------------------------------------------------------------
// Pre/post-race visibility flags.
