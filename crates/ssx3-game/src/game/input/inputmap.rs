//! `src/input/inputmap.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[allow(unused_imports)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
#[allow(unused_imports)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// `sInputPad` button array starts at `+4`, stride 0x1c.
pub(crate) mod pad {}

// ---------------------------------------------------------------------------
// Input VM.

// ---------------------------------------------------------------------------
// Input map file

// ---------------------------------------------------------------------------
// Input parser.

// ---------------------------------------------------------------------------
// InputMap_CompileEntry (0x320e18)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn put_f32(c: &mut Cpu, a: u32, bits: u32) {
        c.bus.write32(a, bits);
    }

    // ------------------------------------------------------------------ input map

    // --------------------------------------------------------- input parser
}
