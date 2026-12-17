//! `src/worldpainter/worldpainterqueryctor.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Cells.

/// `WorldObject` fields.
pub(crate) mod obj {}

// ---------------------------------------------------------------------------
// World painter.

// ---------------------------------------------------------------------------
// World painter query: the cell a key falls in.

// ---------------------------------------------------------------------------
// World painter query list.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
    use std::sync::atomic::AtomicUsize;

    /// Gate of this module's callee fakes: the magic word at `OC809_CTRL`.
    pub(crate) const OC809_CTRL: u32 = DATA + 0xf_d000;

    pub(crate) const OC809_MAGIC: u32 = 0x8095_a7c1;

    /// `(address, v0)` pairs: the result of every fake call to `address`.
    pub(crate) const OC809_BY_ADDR: u32 = OC809_CTRL + 0x100;

    /// A gated fake call: logs and clobbers like `fakes::fake`, then forces
    /// `v0` from the result table (unless the call unwound).
    pub(crate) fn oc809_fake_body(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        if c.pc == ra {
            for k in 0..8 {
                let slot = OC809_BY_ADDR + 8 * k;
                if c.bus.read32(slot) == addr {
                    c.g[V0][0] = sx(c.bus.read32(slot + 4));
                }
            }
        }
    }

    /// Gated fakes of the callees (each `hook`ed once per process; with the
    /// gate off they run the body they replaced).
    macro_rules! oc809_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC809_CTRL) != OC809_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc809_fake_body(c, $addr)
                }
            )*
            pub(crate) fn oc809_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc809_fakes! {
        oc809_fake_0011b698, OC809_PREV_0011B698, 0x0011_b698, ee::s00::OVERRIDE_0011B698, ee::s00::f_0011b698__generated;
        oc809_fake_002daa78, OC809_PREV_002DAA78, 0x002d_aa78, ee::s09::OVERRIDE_002DAA78, ee::s09::f_002daa78__generated;
        oc809_fake_002db748, OC809_PREV_002DB748, 0x002d_b748, ee::s09::OVERRIDE_002DB748, ee::s09::f_002db748__generated;
        oc809_fake_002df3b0, OC809_PREV_002DF3B0, 0x002d_f3b0, ee::s09::OVERRIDE_002DF3B0, ee::s09::f_002df3b0__generated;
        oc809_fake_002df448, OC809_PREV_002DF448, 0x002d_f448, ee::s09::OVERRIDE_002DF448, ee::s09::f_002df448__generated;
        oc809_fake_002e26b8, OC809_PREV_002E26B8, 0x002e_26b8, ee::s09::OVERRIDE_002E26B8, ee::s09::f_002e26b8__generated;
        oc809_fake_002f7a68, OC809_PREV_002F7A68, 0x002f_7a68, ee::s09::OVERRIDE_002F7A68, ee::s09::f_002f7a68__generated;
        oc809_fake_0036cbf8, OC809_PREV_0036CBF8, 0x0036_cbf8, ee::s12::OVERRIDE_0036CBF8, ee::s12::f_0036cbf8__generated;
        oc809_fake_0036ccb8, OC809_PREV_0036CCB8, 0x0036_ccb8, ee::s12::OVERRIDE_0036CCB8, ee::s12::f_0036ccb8__generated;
        oc809_fake_0036ce00, OC809_PREV_0036CE00, 0x0036_ce00, ee::s12::OVERRIDE_0036CE00, ee::s12::f_0036ce00__generated;
        oc809_fake_0036ce28, OC809_PREV_0036CE28, 0x0036_ce28, ee::s12::OVERRIDE_0036CE28, ee::s12::f_0036ce28__generated;
        oc809_fake_0036d008, OC809_PREV_0036D008, 0x0036_d008, ee::s12::OVERRIDE_0036D008, ee::s12::f_0036d008__generated;
        oc809_fake_0036d3d8, OC809_PREV_0036D3D8, 0x0036_d3d8, ee::s12::OVERRIDE_0036D3D8, ee::s12::f_0036d3d8__generated;
        oc809_fake_003714b8, OC809_PREV_003714B8, 0x0037_14b8, ee::s12::OVERRIDE_003714B8, ee::s12::f_003714b8__generated;
        oc809_fake_00317d70, OC809_PREV_00317D70, 0x0031_7d70, ee::s10::OVERRIDE_00317D70, ee::s10::f_00317d70__generated;
        oc809_fake_00317e30, OC809_PREV_00317E30, 0x0031_7e30, ee::s10::OVERRIDE_00317E30, ee::s10::f_00317e30__generated;
        oc809_fake_00416210, OC809_PREV_00416210, 0x0041_6210, ee::s15::OVERRIDE_00416210, ee::s15::f_00416210__generated;
    }

    /// A scrambled machine with the fakes on, the object registers set and
    /// `pc` at the function's entry; unwinds at one of `calls` fake calls.
    pub(crate) fn oc809_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        oc809_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.pc = entry;
        c.bus.write32(OC809_CTRL, OC809_MAGIC);
        r
    }

    /// The set of total cycle costs the generated body takes over the seeds.
    pub(crate) fn oc809_paths(
        f: ssx3_ee_rt::funcs::GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> std::collections::BTreeSet<u64> {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            f(&mut c);
            seen.insert(c.cycles - before);
        }
        seen
    }

    /// The object under construction, away from the fakes' allocations
    /// (`DATA..DATA+0x40000`) and the call log (`DATA+0x100000`).
    pub(crate) const OC809_THIS: u32 = DATA + 0x8_0000;
}
