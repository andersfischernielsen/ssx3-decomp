//! `src/seg/seg_1dcd10.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_c168,
        desc_key4_sort_compare,
        "desc_key4_sort_compare",
    ),
    (
        0x002d_c7b0,
        c_ps2_fog_particle_man_draw_particles,
        "FogParticleMan_DrawParticles",
    ),
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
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

    /// The seeds take several distinct paths (disabled, unset, with and
    /// without the parameter reset, unwinds).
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

    /// Both stream calls of the particle draw are reached (and some unwind).
    #[test]
    fn c_ps2_fog_particle_man_draw_particles_matches() {
        fakes::check_reaching(
            ee::s09::f_002dc7b0__generated,
            c_ps2_fog_particle_man_draw_particles,
            120,
            &[0x002d_c85c, 0x002d_caa0],
            &|c, seed| oc1483_particles_setup(c, seed),
        );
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

    /// Gate words and the magic that opens them (unique fixture addresses).
    pub(crate) const OC1574_MAGIC: u32 = 0x1574_0001;

    #[test]
    fn desc_key4_sort_compare_matches() {
        check(
            ee::s09::f_002dc168__generated,
            desc_key4_sort_compare,
            200,
            &|c, seed| {
                machine(c, seed, 0x2dc1, 0);
                let (a, b) = (DATA + 0x100, DATA + 0x200);
                c.bus.write32(a + 4, seed % 3);
                c.bus.write32(b + 4, (seed / 3) % 3);
                c.g[A0][0] = a as u64;
                c.g[A1][0] = b as u64;
                c.pc = 0x002d_c168;
            },
        );
    }
}

/// `cPS2FogParticleMan_DrawParticles` (0x002dc7b0): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn c_ps2_fog_particle_man_draw_particles(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_2dc7f8: {
            c.cycles += 18;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xe0));
            c.g[V1][0] = 0x5;
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[S2][0] = 0u64;
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S6][0] = c.g[A0][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
            if c.g[V1][0] == 0u64 {
                break 'b_2dc7f8;
            } else {
                break 'b_2dc7f8;
            }
        }
        'b_2dcb50: {
            c.cycles += 11;
            c.g[S1][0] = c.lw(c.g[S6][0] as u32);
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10));
            c.g[S3][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a90));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
            c.div(0, 2, 3);
            c.g[V0][0] = c.lo[0];
            let t = (c.g[S1][0] as i64) <= 0;
            c.g[S7][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            if t {
                break 'b_2dcb50;
            } else {
                c.cycles += 5;
                c.g[V0][0] = 0x530000;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.g[FP][0] = sx((c.g[V0][0] as u32).wrapping_add(0x7ac0));
                'l_2dc838: loop {
                    'b_2dc8a4: {
                        'b_2dc890: {
                            c.cycles += 16;
                            c.g[S0][0] = c.g[S7][0];
                            c.g[S5][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x5a00));
                            c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S0][0] as i64)) as u64;
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
                            if c.g[V0][0] != 0 {
                                c.g[S0][0] = c.g[S1][0];
                            }
                            c.g[A1][0] = c.g[S5][0];
                            c.g[A2][0] = 0xffffffffffffffff;
                            c.g[RA][0] = sx(0x002dc85c);
                            c.g[A3][0] = 0u64;
                            call_ptr(c, 0x0038f460, 0x002dc85c)?;
                            c.g[T1][0] = c.g[V0][0];
                            c.sw(c.g[SP][0] as u32, 0u64);
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x4), 0u64);
                            c.g[V0][0] = c.g[S0][0] & 0x1;
                            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
                            let t = c.g[V0][0] != 0u64;
                            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x14));
                            if t {
                                break 'b_2dc890;
                            } else {
                                c.cycles += 6;
                                c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                                c.g[T4][0] = 0u64;
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                                let t = true;
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3));
                                if t {
                                    break 'b_2dc8a4;
                                } else {
                                    break 'b_2dc890;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                        c.g[T4][0] = 0x1;
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                        break 'b_2dc8a4;
                    }
                    'b_2dca80: {
                        c.cycles += 32;
                        c.g[A0][0] = 0x50000000;
                        c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                        c.g[A0][0] = c.g[V0][0] | c.g[A0][0];
                        c.g[V1][0] = c.g[S0][0] | 0x8000;
                        c.g[V0][0] = 0x10000000;
                        c.g[A2][0] = 0xa800;
                        c.g[A2][0] = c.g[A2][0] << 47;
                        c.g[A1][0] = c.g[A1][0] | c.g[V0][0];
                        c.g[A2][0] = c.g[V1][0] | c.g[A2][0];
                        c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[S0][0] as u32));
                        c.g[A0][0] = c.g[A0][0] << 32;
                        c.g[V1][0] = 0x14000000;
                        c.g[V1][0] = c.g[V1][0] << 32;
                        c.g[V1][0] = c.g[V1][0] | 0x8001;
                        c.g[A3][0] = 0x56;
                        c.g[T0][0] = 0x50000;
                        c.g[T0][0] = c.g[T0][0] | 0x2512;
                        c.sd(c.g[T1][0] as u32, c.g[A1][0]);
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x18), c.g[A0][0]);
                        c.g[S4][0] = c.g[V0][0];
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x20), c.g[V1][0]);
                        c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x30), c.g[A3][0]);
                        c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x40), c.g[A2][0]);
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x48), c.g[T0][0]);
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x8), 0u64);
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x10), 0u64);
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x28), 0u64);
                        c.sd((c.g[T1][0] as u32).wrapping_add(0x38), 0u64);
                        let t = c.g[V0][0] == 0u64;
                        c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x50));
                        if t {
                            break 'b_2dca80;
                        } else {
                            c.cycles += 5;
                            c.g[V0][0] = sx((c.g[S2][0] as u32) << 3);
                            c.g[T2][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S2][0] as u32));
                            c.g[T0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[FP][0] as u32));
                            c.g[T3][0] = 0x30;
                            'l_2dc938: loop {
                                c.cycles += 82;
                                c.g[A1][0] = c.lw(c.g[T0][0] as u32);
                                c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_sub(0x1));
                                c.lwc1(0, c.g[SP][0] as u32);
                                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x8));
                                c.mult(0, 5, 5, 11);
                                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
                                c.g[A1][0] =
                                    sx((c.g[S6][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                c.lwc1(4, (c.g[A1][0] as u32).wrapping_add(0xc));
                                c.mul_s(0, 0, 4);
                                c.mul_s(1, 1, 4);
                                c.mfc1(2, 4);
                                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                                c.mfc1(4, 1);
                                c.g[A3][0] = c.g[V0][0];
                                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                c.g[A3][0] = c.g[A3][0] << 32;
                                c.g[V0][0] = c.g[A0][0] << 32;
                                c.g[V0][0] = c.g[V1][0] | c.g[V0][0];
                                c.sd(c.g[T1][0] as u32, c.g[V0][0]);
                                c.lwc1(0, (c.g[A1][0] as u32).wrapping_add(0x28));
                                c.lwc1(3, (c.g[A1][0] as u32).wrapping_add(0x24));
                                c.lwc1(2, (c.g[A1][0] as u32).wrapping_add(0x2c));
                                c.cvt_w_s(1, 0);
                                c.mfc1(2, 1);
                                c.lwc1(1, (c.g[A1][0] as u32).wrapping_add(0x20));
                                c.cvt_w_s(0, 3);
                                c.mfc1(6, 0);
                                c.cvt_w_s(0, 2);
                                c.mfc1(3, 0);
                                c.cvt_w_s(0, 1);
                                c.mfc1(4, 0);
                                c.g[V0][0] = c.g[V0][0] << 8;
                                c.g[V0][0] = c.g[A2][0] | c.g[V0][0];
                                c.g[V1][0] = c.g[V1][0] << 16;
                                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                c.g[A0][0] = c.g[A0][0] << 24;
                                c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                                c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                                c.sd((c.g[T1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                c.lwc1(0, (c.g[A1][0] as u32).wrapping_add(0x8));
                                c.lwc1(2, (c.g[A1][0] as u32).wrapping_add(0x4));
                                c.lwc1(1, c.g[A1][0] as u32);
                                c.mul_s(0, 0, 4);
                                c.cvt_w_s(3, 2);
                                c.mfc1(2, 3);
                                c.cvt_w_s(2, 1);
                                c.mfc1(4, 2);
                                c.cvt_w_s(1, 0);
                                c.mfc1(3, 1);
                                c.g[V0][0] = c.g[V0][0] << 16;
                                c.g[V0][0] = c.g[A0][0] | c.g[V0][0];
                                c.g[V1][0] = c.g[V1][0] << 32;
                                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                c.sd((c.g[T1][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                                c.mul_s(1, 1, 4);
                                c.mul_s(0, 0, 4);
                                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x24));
                                c.mfc1(4, 0);
                                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                                c.g[V0][0] = c.g[A0][0] << 32;
                                c.g[V0][0] = c.g[V1][0] | c.g[V0][0];
                                c.sd((c.g[T1][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                                c.lwc1(0, (c.g[A1][0] as u32).wrapping_add(0x18));
                                c.lwc1(2, (c.g[A1][0] as u32).wrapping_add(0x14));
                                c.lwc1(1, (c.g[A1][0] as u32).wrapping_add(0x10));
                                c.mul_s(0, 0, 4);
                                c.cvt_w_s(3, 2);
                                c.mfc1(2, 3);
                                c.cvt_w_s(2, 1);
                                c.mfc1(4, 2);
                                c.cvt_w_s(1, 0);
                                c.mfc1(3, 1);
                                c.g[V0][0] = c.g[V0][0] << 16;
                                c.g[V0][0] = c.g[A0][0] | c.g[V0][0];
                                c.g[V1][0] = c.g[V1][0] << 32;
                                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                c.sd((c.g[T1][0] as u32).wrapping_add(0x20), c.g[V0][0]);
                                let t = c.g[T2][0] != 0u64;
                                c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x28));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x002dc938);
                                    }
                                    continue 'l_2dc938;
                                } else {
                                    break 'b_2dca80;
                                }
                            }
                        }
                    }
                    'b_2dca94: {
                        c.cycles += 2;
                        let t = c.g[T4][0] == 0u64;
                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
                        if t {
                            break 'b_2dca94;
                        } else {
                            c.cycles += 3;
                            c.sd(c.g[T1][0] as u32, 0u64);
                            c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
                            break 'b_2dca94;
                        }
                    }
                    'b_2dcb3c: {
                        c.cycles += 9;
                        c.g[A1][0] = c.g[T1][0];
                        c.g[RA][0] = sx(0x002dcaa0);
                        c.g[A2][0] = 0x4;
                        call_ptr(c, 0x0038f668, 0x002dcaa0)?;
                        c.g[A3][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x18f0));
                        c.g[T1][0] = c.g[V0][0];
                        c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                        c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
                        let t = c.g[V0][0] == 0u64;
                        c.g[T0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0xe84));
                        if t {
                            break 'b_2dcb3c;
                        } else {
                            c.cycles += 33;
                            c.g[A1][0] = 0x60000;
                            c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                            c.g[A1][0] = c.g[A1][0] | 0x8000;
                            c.g[V1][0] = 0xffffffffffffffe0;
                            c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                            c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                            c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                            c.g[V1][0] = 0x30000000;
                            c.g[V0][0] = c.g[V0][0] & 0x1f;
                            c.g[A2][0] = c.g[A2][0] | c.g[V1][0];
                            c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
                            c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                            c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                            c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                            c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                            c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                            c.ldl(3, (c.g[T0][0] as u32).wrapping_add(0x7));
                            c.ldr(3, c.g[T0][0] as u32);
                            c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0xf));
                            c.ldr(5, (c.g[T0][0] as u32).wrapping_add(0x8));
                            c.g[A2][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                            c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                            c.sdr(3, c.g[V0][0] as u32);
                            c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0xf));
                            c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x8));
                            c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                            c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[S5][0]);
                            c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                            c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), 0u64);
                            c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                            break 'b_2dcb3c;
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(0x10));
                    c.g[S1][0] = c.g[S0][0];
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
                    let t = (c.g[S1][0] as i64) > 0;
                    c.g[S2][0] = c.g[S4][0];
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x002dc838);
                        }
                        continue 'l_2dc838;
                    } else {
                        break 'b_2dcb50;
                    }
                }
            }
        }
        c.cycles += 13;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xd0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
        c.pc = t;
        return Ok(());
    });
}

/// The comparator of the descending key sort (0x2dc168): compares the word at
/// +4 of `a0` and `a1`; `1` when `a < b`, `0` when equal, `-1` otherwise.
pub fn desc_key4_sort_compare(c: &mut Cpu) {
    c.cycles += 5;
    c.g[A0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x4)).lw(c);
    c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x4)).lw(c);
    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V1][0] as i64)) as u64;
    let less = c.g[V0][0] != 0;
    c.g[V1][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
    if less {
        c.cycles += 2;
        c.g[V0][0] = 0x1;
    } else {
        c.cycles += 3;
        c.g[V0][0] = u64::MAX;
        if c.g[V1][0] == 0 {
            c.g[V0][0] = 0u64;
        }
    }
    ret(c);
}
