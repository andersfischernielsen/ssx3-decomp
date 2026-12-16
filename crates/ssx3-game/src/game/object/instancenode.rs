//! `src/object/instancenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::guest::Addr;

use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and field offsets.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Process nodes.

pub(crate) mod inode {}

// ---------------------------------------------------------------------------
// Instance_GetNodeMatrix

// ---------------------------------------------------------------------------
// WorldObj_dtor (0x34fbf0, instancenode.cpp)

// ---------------------------------------------------------------------------
// WorldObj_GetBoundBox (0x350570).

// ---------------------------------------------------------------------------
// WorldObj_RunKillScript (0x34fcc0).

// ---------------------------------------------------------------------------
// WorldObj_KillRestorable (0x34fd00).

/// `this + off` read as a word (`lw`), for `cUIVector` code.
#[inline]
pub(crate) fn ui_vector_lw(c: &mut Cpu, this: u64, off: u32) -> u64 {
    Addr((this as u32).wrapping_add(off)).lw(c)
}

// ---------------------------------------------------------------------------
// WorldObj_BuildMatrices (0x350288)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // -- 0x00350570 WorldObj_GetBoundBox --------------------------------------

    use crate::difftest::Rng;

    /// Fill `words` floats at `addr` within +-`range`.
    pub(crate) fn oc383_floats(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32, range: f32) {
        for i in 0..words {
            let v = r.f32(range);
            c.bus.write32(addr + 4 * i, v);
        }
    }
}
