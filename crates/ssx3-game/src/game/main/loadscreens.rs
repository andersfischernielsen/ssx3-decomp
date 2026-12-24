//! `src/main/loadscreens.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;
    use crate::difftest::fresh;
    use crate::difftest::run_generated;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::SP;

    pub(crate) const SELF: u32 = DATA + 0x2_0000;

    pub(crate) const APP: u32 = DATA + 0x3_0000;

    pub(crate) const BINDING: u32 = DATA + 0x1000;

    pub(crate) const MAP: u32 = DATA + 0x2000;

    /// The menu (`SelectedItem` at `+0x8c1c`, `CurrentBack` at `+0x8c30`),
    /// the app's input binding (a map whose VM stops at once, with value
    /// 0..3 so the bool and the direction vary) and the menu items.
    pub(crate) fn setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0xb4e0, 0);
        c.bus.write32(GAME_GP - 0x848, APP);
        c.bus.write32(APP + 0xb0, BINDING);
        c.bus.write32(BINDING, 0);
        c.bus.write32(BINDING + 4, MAP);
        crate::game::camera::camera::tests::input_map(c, MAP);
        let value = [0.0f32, 1.0, 2.0, 3.0][(seed / 15 % 4) as usize];
        c.bus.write32(SP - 0xb0 - 0x10 - 0x1d0 + 8, value.to_bits());
        for i in 0..0x400u32 {
            c.bus.write32(SELF + 0x8000 + 4 * i, r.next_u32() & 0xf);
        }
        c.bus.write32(SELF + 0x8c1c, seed % 15);
        c.bus
            .write32(SELF + 0x8c30, if seed % 3 == 0 { 0 } else { u32::MAX });
        c.g[A0][0] = SELF as u64;
        c.pc = 0x0017_b4e0;
    }

    #[test]
    fn debug_menu_update_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = fresh();
            setup(&mut c, seed);
            let b = c.cycles;
            run_generated(&mut c, ee::s02::f_0017b4e0__generated);
            seen.insert(c.cycles - b);
        }
        // The input prologue and the arms that make few calls; the call-heavy
        // arms (race setup) need the whole back end.
        assert!(seen.len() >= 5, "paths: {} {seen:?}", seen.len());
    }

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).

    macro_rules! oc736_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(FX_CTRL) != FX_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc736_fake_call(c, $addr);
                }
            )*
        };
    }

    oc736_fakes!();
}
