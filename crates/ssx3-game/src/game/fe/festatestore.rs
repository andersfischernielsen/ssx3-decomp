//! `src/fe/festatestore.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// Front end.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // ---------------------------------------------------------- front end

    use crate::difftest::elf_image;

    use crate::difftest::fakes::LOG_COUNT;
    use crate::difftest::fakes::LOG_START;
    use crate::difftest::fakes::machine_rt;
    use crate::difftest::fill;
    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) const UBER_SELF: u32 = DATA + 0x1000;

    pub(crate) const UBER_ITEM: u32 = DATA + 0x3000;

    /// Fixture: `msg` cycles 0..=8 (0 and 8 are out of the jump table range),
    /// the shop state and the item are random words with the pointer fields
    /// (main menu, trick menu, parent) pointing at objects in the data area;
    /// even seeds make the item's parent the main menu.
    pub(crate) fn uber_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine_rt(c, seed, 0x1855_268, 12);
        elf_image(c);
        fill(c, &mut r, DATA, 0x2000);
        c.bus.write32(UBER_SELF + 0x4c, DATA + 0x5000);
        c.bus.write32(UBER_SELF + 0x50, DATA + 0x5800);
        let parent = match seed % 3 {
            0 => DATA + 0x5000,
            1 => DATA + 0x5800,
            _ => DATA + 0x6000,
        };
        c.bus.write32(UBER_ITEM + 0x40, parent);
        c.bus
            .write32(UBER_ITEM + 0x38, 0x0080_0000 + (seed % 5) * 0x10);
        c.g[A0][0] = sx(UBER_SELF);
        c.g[A1][0] = sx(UBER_ITEM);
        c.g[A2][0] = (seed % 9) as u64;
        c.pc = 0x0018_5268;
    }

    /// The fixture reaches several distinct call sequences.
    #[test]
    fn c_fe_state_uber_trick_on_widget_action_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..400u32 {
            let mut c = fresh();
            uber_setup(&mut c, seed);
            run_generated(&mut c, ee::s02::f_00185268__generated);
            let n = c.bus.read32(LOG_COUNT).min(64);
            let seq: Vec<u32> = (0..n)
                .map(|i| c.bus.read32(LOG_START + 0x220 * i))
                .collect();
            seen.insert(seq);
        }
        assert!(
            seen.len() >= 5,
            "only {} distinct call sequences",
            seen.len()
        );
    }
}
