//! `src/dirtysock/dnasauth.cpp`: hand-written replacements (moved from the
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

    use crate::difftest::DATA;

    use crate::difftest::elf_image;

    use crate::difftest::events::driven;

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;

    use crate::difftest::GAME_GP;
    use std::ptr::addr_of_mut;

    /// Gate word of this module's callee fakes (own address and magic in the
    /// machine's RAM, so other tests' machines run the real bodies). The
    /// results the fakes return sit after it: word `16 + 4 * index` holds
    /// `1 + value` (0 = leave the fakes' default).
    pub(crate) const OC1527_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC1527_MAGIC: u32 = 0x1527_f00d;

    /// The logged call; the result comes from the target's mailbox word.
    pub(crate) fn oc1527_fake(c: &mut Cpu, target: u32, idx: u32) {
        fakes::fake_call(c, target);
        let w = c.bus.read32(OC1527_CTRL + 0x10 + 4 * idx);
        if w != 0 {
            c.g[V0][0] = (w - 1) as u64;
        }
    }

    /// Forces the result of the callee with fake index `idx`.
    pub(crate) fn oc1527_result(c: &mut Cpu, idx: u32, value: u32) {
        c.bus.write32(OC1527_CTRL + 0x10 + 4 * idx, value + 1);
    }

    /// Hooked fakes, scrambled registers, the game image, the gate on.
    pub(crate) fn oc1527_machine(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        calls: u32,
    ) -> crate::difftest::Rng {
        oc1527_hook();
        let r = machine(c, seed, salt, calls);
        elf_image(c);
        c.bus.write32(OC1527_CTRL, OC1527_MAGIC);
        r
    }

    pub(crate) fn oc1527_fake_00256460(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_00256460),
                ee::s06::f_00256460__generated,
            );
        }
        oc1527_fake(c, 0x00256460, 0);
    }

    pub(crate) fn oc1527_fake_00256510(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_00256510),
                ee::s06::f_00256510__generated,
            );
        }
        oc1527_fake(c, 0x00256510, 1);
    }

    pub(crate) fn oc1527_fake_002565e0(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_002565e0),
                ee::s06::f_002565e0__generated,
            );
        }
        oc1527_fake(c, 0x002565e0, 2);
    }

    pub(crate) fn oc1527_fake_0040baa8(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040baa8),
                ee::s15::f_0040baa8__generated,
            );
        }
        oc1527_fake(c, 0x0040baa8, 3);
    }

    pub(crate) fn oc1527_fake_0040b9e8(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040b9e8),
                ee::s15::f_0040b9e8__generated,
            );
        }
        oc1527_fake(c, 0x0040b9e8, 4);
    }

    pub(crate) fn oc1527_fake_0040bb38(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040bb38),
                ee::s15::f_0040bb38__generated,
            );
        }
        oc1527_fake(c, 0x0040bb38, 5);
    }

    pub(crate) fn oc1527_fake_0040bc08(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040bc08),
                ee::s15::f_0040bc08__generated,
            );
        }
        oc1527_fake(c, 0x0040bc08, 6);
    }

    pub(crate) fn oc1527_fake_00402520(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_00402520),
                ee::s15::f_00402520__generated,
            );
        }
        oc1527_fake(c, 0x00402520, 7);
    }

    pub(crate) fn oc1527_fake_0040bfe0(c: &mut Cpu) {
        if c.bus.read32(OC1527_CTRL) != OC1527_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1527_fake_0040bfe0),
                ee::s15::f_0040bfe0__generated,
            );
        }
        oc1527_fake(c, 0x0040bfe0, 8);
    }

    /// Puts every fake in its override slot (once per process).
    pub(crate) fn oc1527_hook() {
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00256460),
            oc1527_fake_00256460,
            fakes::prev_cell(oc1527_fake_00256460),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00256510),
            oc1527_fake_00256510,
            fakes::prev_cell(oc1527_fake_00256510),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_002565E0),
            oc1527_fake_002565e0,
            fakes::prev_cell(oc1527_fake_002565e0),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040BAA8),
            oc1527_fake_0040baa8,
            fakes::prev_cell(oc1527_fake_0040baa8),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040B9E8),
            oc1527_fake_0040b9e8,
            fakes::prev_cell(oc1527_fake_0040b9e8),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040BB38),
            oc1527_fake_0040bb38,
            fakes::prev_cell(oc1527_fake_0040bb38),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040BC08),
            oc1527_fake_0040bc08,
            fakes::prev_cell(oc1527_fake_0040bc08),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00402520),
            oc1527_fake_00402520,
            fakes::prev_cell(oc1527_fake_00402520),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_0040BFE0),
            oc1527_fake_0040bfe0,
            fakes::prev_cell(oc1527_fake_0040bfe0),
        );
    }

    /// The paths of the state machine: the cycle totals differ per state.
    #[test]
    fn dnas_auth_update_fixture_covers_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..60 {
            let mut c = crate::difftest::fresh();
            let _ = oc1527_machine(&mut c, seed, 0x2563f8, 0);
            let obj = DATA + 0x1000;
            c.bus.write32(obj, seed % 9);
            c.g[A0][0] = obj as u64;
            c.pc = 0x0025_63f8;
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s06::f_002563f8__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 4,
            "fixture reaches too few paths: {}",
            seen.len()
        );
    }

    /// The world the constructor reads at the end.
    pub(crate) const OC1527_WORLD: u32 = DATA + 0x1800;

    /// Seeds the constructor fixture: `this` at DATA+0x1000, every callee's
    /// result chosen by mixed radices of the seed, resume starts for some seeds.
    pub(crate) fn oc1527_ctor_setup(c: &mut Cpu, seed: u32, calls: u32) {
        const RESUMES: [u32; 13] = [
            0x002c_74bc,
            0x002c_74c8,
            0x002c_74cc,
            0x002c_7500,
            0x002c_7508,
            0x002c_755c,
            0x002c_7560,
            0x002c_7578,
            0x002c_7590,
            0x002c_75b4,
            0x002c_75b8,
            0x002c_75c8,
            0x002c_768c,
        ];
        let mut r = oc1527_machine(c, seed, 0x2c7478, calls);
        let this = DATA + 0x1000;
        c.g[A0][0] = this as u64;
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC1527_WORLD);
        c.bus.write32(OC1527_WORLD + 0x18, r.next_u32());
        // 0x40baa8 (video flag), 0x40b9e8 (region 0..9), 0x40bb38 (language
        // 0..3), 0x40bc08 (aspect 0..2), 0x402520 (date query), 0x40bfe0.
        oc1527_result(c, 3, if seed % 3 == 0 { 0 } else { 5 });
        oc1527_result(c, 4, (seed / 3) % 10);
        oc1527_result(c, 5, (seed / 5) % 4);
        oc1527_result(c, 6, (seed / 7) % 3);
        oc1527_result(c, 7, (seed / 11) % 2);
        c.pc = 0x002c_7478;
        if seed % 7 == 6 {
            c.pc = RESUMES[(seed / 7) as usize % RESUMES.len()];
            c.g[S5][0] = this as u64;
            c.g[S0][0] = 1;
        }
    }

    /// The constructor fixture reaches many distinct paths.
    #[test]
    fn c_ps2_console_config_ctor_fixture_covers_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..400 {
            if seed % 7 == 6 {
                continue;
            }
            let mut c = crate::difftest::fresh();
            oc1527_ctor_setup(&mut c, seed, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s08::f_002c7478__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 12,
            "fixture reaches too few paths: {}",
            seen.len()
        );
    }

    // One gate word per fake, each in its own machine's RAM.

    driven!(dnas_run_generated, ee::s06::f_002560b0__generated);
}
