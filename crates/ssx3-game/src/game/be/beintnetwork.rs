//! `src/be/beintnetwork.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const IRRADIANCE_REF_GET_ENTRY: Callee = Callee {
        addr: 0x002e_e010,
        f: ee::s09::IrradianceRef_GetEntry,
    };

    pub const WORLD_PAINTER_GET_IRRADIANCE_NAME0: Callee = Callee {
        addr: 0x002e_f0e8,
        f: ee::s09::WorldPainter_GetIrradianceName0,
    };

    pub const WORLD_PAINTER_GET_IRRADIANCE_NAME1: Callee = Callee {
        addr: 0x002e_f140,
        f: ee::s09::WorldPainter_GetIrradianceName1,
    };

    pub const PATH_QUERY_EVENTS: Callee = Callee {
        addr: 0x0026_aa80,
        f: ee::s07::Path_QueryEvents,
    };
}

// D_0045A280

/// `cBENetworkInterface` fields the singleton constructor initialises.
pub(crate) mod network_interface {}

// ---------------------------------------------------------------------------
// Front-end character/economy helpers.

// ---------------------------------------------------------------------------
// Rider names.

// ---------------------------------------------------------------------------
// BE singletons.

// -0.0333333f

// D_0045AD38

// ---------------------------------------------------------------------------
// Char database.

// ---------------------------------------------------------------------------
// Front end.

// ---------------------------------------------------------------------------
// Option-block copies (a struct assignment of a fixed size).

// ---------------------------------------------------------------------------
// Online (BE) system.

// ---------------------------------------------------------------------------
// BE character database backup.

// ---------------------------------------------------------------------------
// `BEOptionInt_SwapPlayerFlags` (0x14eb08): exchange the two network player
// slots' flag words and ids (a hand-unrolled 6-word swap).

/// `ldl rt, a+7; ldr rt, a`: one unaligned 8-byte load, merged into `rt`
/// (the pre-existing bits of `rt` matter, as in the original).
#[inline(always)]
pub(crate) fn ldl(c: &mut Cpu, rt: usize, a: u32) {
    c.ldl(rt, a.wrapping_add(7));
    c.ldr(rt, a);
}

/// `sdl rt, a+7; sdr rt, a`: one unaligned 8-byte store.
#[inline(always)]
pub(crate) fn sdl(c: &mut Cpu, rt: usize, a: u32) {
    c.sdl(rt, a.wrapping_add(7));
    c.sdr(rt, a);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // ------------------------------------------------- char database singleton

    /// NUL-terminated `s` at `addr`.
    pub(crate) fn put_str(c: &mut Cpu, addr: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
        c.bus.write8(addr + s.len() as u32, 0);
    }

    // ------------------------------------------------------------ front end

    // ------------------------------------------------------- option blocks

    // -------------------------------------------------------------- BE_2 data
}
