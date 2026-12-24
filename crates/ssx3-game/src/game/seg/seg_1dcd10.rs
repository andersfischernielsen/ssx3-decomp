//! `src/seg/seg_1dcd10.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

#[cfg(test)]
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use ssx3_ee as ee;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    #[allow(unused_imports)]
    use crate::game::fe::ovstatereplay::tests::oc1499_install_fakes;

    pub(crate) use crate::game::render::graphicsman::tests::oc1483_common;
    pub(crate) use crate::game::render::graphicsman::tests::oc1483_fog_setup;
    pub(crate) use crate::game::render::graphicsman::tests::oc1483_w;

    pub(crate) use crate::game::render::graphicsman::tests::OC1483_CTRL;
    pub(crate) use crate::game::render::graphicsman::tests::OC1483_GM;

    pub(crate) use crate::game::render::graphicsman::tests::OC1483_MAGIC;

    pub(crate) use crate::game::render::graphicsman::tests::OC1483_STREAM;
    pub(crate) use crate::game::render::particle::tests::oc1483_fill_f32;
    pub(crate) use crate::game::render::particle::tests::oc1483_v86_setup;

    use std::ptr::addr_of_mut;

    pub(crate) const OC1483_THIS: u32 = DATA + 0x9_0000;

    /// The particle index table the draw reads (a global in the game image).
    pub(crate) const OC1483_TABLE: u32 = 0x0053_7ac0;

    macro_rules! oc1483_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1483_CTRL) != OC1483_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                    oc1483_after(c, $addr);
                }
            )*
            /// Puts every fake in its override slot (once per process).
            pub(crate) fn oc1483_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    /// `VramHeap_Alloc` answers a small block number (the depth-fog code
    /// multiplies it by 0x1c to index a table).
    pub(crate) fn oc1483_after(c: &mut Cpu, target: u32) {
        if target == 0x0036_6ce0 {
            c.g[V0][0] = 1 + c.g[V1][0] % 3;
        }
    }

    oc1483_fakes! {
        oc1483_fake_0036aba0, 0x0036_aba0, ee::s12::OVERRIDE_0036ABA0, ee::s12::f_0036aba0__generated;
        oc1483_fake_0036a428, 0x0036_a428, ee::s12::OVERRIDE_0036A428, ee::s12::f_0036a428__generated;
        oc1483_fake_0038f460, 0x0038_f460, ee::s12::OVERRIDE_0038F460, ee::s12::f_0038f460__generated;
        oc1483_fake_00366ce0, 0x0036_6ce0, ee::s12::OVERRIDE_00366CE0, ee::s12::f_00366ce0__generated;
        oc1483_fake_0036aa60, 0x0036_aa60, ee::s12::OVERRIDE_0036AA60, ee::s12::f_0036aa60__generated;
        oc1483_fake_0038f668, 0x0038_f668, ee::s12::OVERRIDE_0038F668, ee::s12::f_0038f668__generated;
        oc1483_fake_0036ae20, 0x0036_ae20, ee::s12::OVERRIDE_0036AE20, ee::s12::f_0036ae20__generated;
        oc1483_fake_0036b158, 0x0036_b158, ee::s12::OVERRIDE_0036B158, ee::s12::f_0036b158__generated;
        oc1483_fake_003663d8, 0x0036_63d8, ee::s12::OVERRIDE_003663D8, ee::s12::f_003663d8__generated;
        oc1483_fake_00368138, 0x0036_8138, ee::s12::OVERRIDE_00368138, ee::s12::f_00368138__generated;
        oc1483_fake_0037d968, 0x0037_d968, ee::s12::OVERRIDE_0037D968, ee::s12::f_0037d968__generated;
    }

    #[test]
    fn ps2_graphics_man_render_depth_fog_paths() {
        use crate::difftest::{fresh, run_generated};
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..120 {
            let mut c = fresh();
            oc1483_fog_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s12::f_0036ac00__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 4, "only {} distinct paths", totals.len());
    }

    #[test]
    fn ps2_graphics_man_v86_paths() {
        use crate::difftest::{fresh, run_generated};
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..100 {
            let mut c = fresh();
            oc1483_v86_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s12::f_003816f0__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 3, "only {} distinct paths", totals.len());
    }

    /// `cPS2FogParticleMan_DrawParticles(this)`: draws `this[0]` fog particles
    /// in packets of at most `s7` sprites (the chunk size comes from the
    /// stream's free space divided by the graphics manager address, a quirk of
    /// the original); odd chunks add a terminating tag word.
    pub(crate) fn oc1483_particles_setup(c: &mut Cpu, seed: u32) {
        oc1483_hook();
        let mut r = fakes::machine(c, seed, 0x1483_0003, 16);
        oc1483_common(c, &mut r, seed);
        oc1483_w(c, GAME_GP + 0x2a90, OC1483_GM);
        // Free space word: about 2k..2k+1 chunks of the manager's address.
        let k = 1 + r.next_u32() % 4;
        oc1483_w(
            c,
            OC1483_STREAM + 0x10,
            OC1483_GM * k + r.next_u32() % OC1483_GM,
        );
        oc1483_w(c, OC1483_THIS, r.next_u32() % 31);
        oc1483_fill_f32(c, &mut r, OC1483_THIS + 0x10, 0x80, 50.0);
        for i in 0..40u32 {
            let idx = (r.next_u32() % 6) * 0x30;
            oc1483_w(c, OC1483_TABLE + 8 * i, idx);
        }
        c.g[A0][0] = OC1483_THIS as u64;
        c.pc = 0x002d_c7b0;
    }

    #[test]
    fn c_ps2_fog_particle_man_draw_particles_paths() {
        use crate::difftest::{fresh, run_generated};
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..120 {
            let mut c = fresh();
            oc1483_particles_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s09::f_002dc7b0__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 6, "only {} distinct paths", totals.len());
    }
}
