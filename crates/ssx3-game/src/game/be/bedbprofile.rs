//! `src/be/bedbprofile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct-call targets (dossier callees, found by address in `generated/ee`).
pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const SHP_NORMALIZE_BPP: Callee = Callee {
        addr: 0x003b_2528,
        f: ee::s13::SHP_NormalizeBpp,
    };

    pub const SHP_CALC_IMAGE_SIZE: Callee = Callee {
        addr: 0x003b_2558,
        f: ee::s13::SHP_CalcImageSize,
    };

    pub const SHP_PALETTE_ENTRIES_FOR_BPP: Callee = Callee {
        addr: 0x003b_2688,
        f: ee::s13::SHP_PaletteEntriesForBpp,
    };
}

// ---------------------------------------------------------------------------
// BE_TestCharProfileFlag (bedbprofile.cpp).

/// `cBELibrary_locationDB`: 100-byte event records, the medal category at +0x54.
#[allow(dead_code)]
pub(crate) const OC631_LOCATION_DB: u32 = 0x0043_d950;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A strict differential run: every GPR (including caller-saved scratch),
    /// every FPR and LO/HI must match. Call sites are visible to the fake
    /// callees, so scratch registers matter even where `check` would ignore
    /// them.
    pub(crate) fn strict(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seeds {
            let r = crate::difftest::compare(generated, hand, &|c| setup(c, seed));
            assert!(r.hard.is_empty(), "seed {seed} hard: {:#?}", r.hard);
            assert!(r.soft.is_empty(), "seed {seed} soft: {:#?}", r.soft);
            assert!(r.lohi.is_empty(), "seed {seed} lohi: {:#?}", r.lohi);
        }
    }

    // --------------------------------------------------- profile flags
}
