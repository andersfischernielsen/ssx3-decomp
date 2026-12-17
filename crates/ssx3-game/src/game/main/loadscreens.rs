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

    use crate::difftest::fakes;

    use crate::difftest::Rng;
    use std::sync::atomic::AtomicUsize;

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).
    pub(crate) const FX_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const FX_MAGIC: u32 = 0x4f43_3736;

    pub(crate) const FX_SELF: u32 = DATA + 0x21_0000;

    pub(crate) const FX_GRMAN: u32 = DATA + 0x23_0000;

    pub(crate) const FX_GRVT: u32 = DATA + 0x24_0000;

    pub(crate) const FX_WORLD: u32 = DATA + 0x25_0000;

    pub(crate) const FX_OBJ: u32 = DATA + 0x26_0000;

    pub(crate) const FX_IFACE: u32 = DATA + 0x28_0000;

    pub(crate) const FX_IFVT: u32 = DATA + 0x29_0000;

    /// Per-callee forced results: one word per fake, at `FX_FORCE + (addr & 0xffffc)`.
    pub(crate) const FX_FORCE: u32 = DATA + 0x30_0000;

    /// The mailbox word of the fake for `addr`.
    pub(crate) fn oc736_mail(addr: u32) -> u32 {
        FX_FORCE + (addr & 0xf_fffc)
    }

    /// Make the fake for `addr` return `v` in `v0` (any value; `v` is stored +3).
    pub(crate) fn oc736_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc736_mail(addr), v.wrapping_add(3));
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc736_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc736_mail(addr), 1);
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox (0 = the fake's pointer) unless it unwound.
    pub(crate) fn oc736_fake_call(c: &mut Cpu, addr: u32) {
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc736_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = match mail {
                1 => 0,
                2 => a0,
                m => (m - 3) as u64,
            };
        }
    }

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
            pub(crate) fn oc736_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc736_fakes!(
        (
            oc736_fake_144c48,
            OC736_PREV_144C48,
            ee::s01::OVERRIDE_00144C48,
            ee::s01::f_00144c48__generated,
            0x0014_4c48
        ),
        (
            oc736_fake_14dc80,
            OC736_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc736_fake_14dd58,
            OC736_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc736_fake_144aa8,
            OC736_PREV_144AA8,
            ee::s01::OVERRIDE_00144AA8,
            ee::s01::f_00144aa8__generated,
            0x0014_4aa8
        ),
        (
            oc736_fake_144b20,
            OC736_PREV_144B20,
            ee::s01::OVERRIDE_00144B20,
            ee::s01::f_00144b20__generated,
            0x0014_4b20
        ),
        (
            oc736_fake_144df0,
            OC736_PREV_144DF0,
            ee::s01::OVERRIDE_00144DF0,
            ee::s01::f_00144df0__generated,
            0x0014_4df0
        ),
        (
            oc736_fake_145108,
            OC736_PREV_145108,
            ee::s01::OVERRIDE_00145108,
            ee::s01::f_00145108__generated,
            0x0014_5108
        ),
        (
            oc736_fake_1451e8,
            OC736_PREV_1451E8,
            ee::s01::OVERRIDE_001451E8,
            ee::s01::f_001451e8__generated,
            0x0014_51e8
        ),
        (
            oc736_fake_1472c8,
            OC736_PREV_1472C8,
            ee::s01::OVERRIDE_001472C8,
            ee::s01::f_001472c8__generated,
            0x0014_72c8
        ),
        (
            oc736_fake_147448,
            OC736_PREV_147448,
            ee::s01::OVERRIDE_00147448,
            ee::s01::f_00147448__generated,
            0x0014_7448
        ),
        (
            oc736_fake_147618,
            OC736_PREV_147618,
            ee::s01::OVERRIDE_00147618,
            ee::s01::f_00147618__generated,
            0x0014_7618
        ),
        (
            oc736_fake_179fc8,
            OC736_PREV_179FC8,
            ee::s02::OVERRIDE_00179FC8,
            ee::s02::f_00179fc8__generated,
            0x0017_9fc8
        ),
        (
            oc736_fake_17a028,
            OC736_PREV_17A028,
            ee::s02::OVERRIDE_0017A028,
            ee::s02::f_0017a028__generated,
            0x0017_a028
        ),
        (
            oc736_fake_17d008,
            OC736_PREV_17D008,
            ee::s02::OVERRIDE_0017D008,
            ee::s02::f_0017d008__generated,
            0x0017_d008
        ),
        (
            oc736_fake_3e6448,
            OC736_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
        (
            oc736_fake_3e1908,
            OC736_PREV_3E1908,
            ee::s14::OVERRIDE_003E1908,
            ee::s14::f_003e1908__generated,
            0x003e_1908
        ),
        (
            oc736_fake_4166f4,
            OC736_PREV_4166F4,
            ee::s15::OVERRIDE_004166F4,
            ee::s15::f_004166f4__generated,
            0x0041_66f4
        ),
        (
            oc736_fake_41aa88,
            OC736_PREV_41AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041_aa88
        ),
        (
            oc736_fake_4165a8,
            OC736_PREV_4165A8,
            ee::s15::OVERRIDE_004165A8,
            ee::s15::f_004165a8__generated,
            0x0041_65a8
        ),
        (
            oc736_fake_3182d8,
            OC736_PREV_3182D8,
            ee::s10::OVERRIDE_003182D8,
            ee::s10::f_003182d8__generated,
            0x0031_82d8
        ),
        (
            oc736_fake_3186d0,
            OC736_PREV_3186D0,
            ee::s10::OVERRIDE_003186D0,
            ee::s10::f_003186d0__generated,
            0x0031_86d0
        ),
        (
            oc736_fake_318260,
            OC736_PREV_318260,
            ee::s10::OVERRIDE_00318260,
            ee::s10::f_00318260__generated,
            0x0031_8260
        ),
        (
            oc736_fake_318630,
            OC736_PREV_318630,
            ee::s10::OVERRIDE_00318630,
            ee::s10::f_00318630__generated,
            0x0031_8630
        ),
        (
            oc736_fake_3168b0,
            OC736_PREV_3168B0,
            ee::s10::OVERRIDE_003168B0,
            ee::s10::f_003168b0__generated,
            0x0031_68b0
        ),
        (
            oc736_fake_3168e8,
            OC736_PREV_3168E8,
            ee::s10::OVERRIDE_003168E8,
            ee::s10::f_003168e8__generated,
            0x0031_68e8
        ),
        (
            oc736_fake_317e30,
            OC736_PREV_317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc736_fake_317e98,
            OC736_PREV_317E98,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            oc736_fake_311a50,
            OC736_PREV_311A50,
            ee::s10::OVERRIDE_00311A50,
            ee::s10::f_00311a50__generated,
            0x0031_1a50
        ),
        (
            oc736_fake_3128e8,
            OC736_PREV_3128E8,
            ee::s10::OVERRIDE_003128E8,
            ee::s10::f_003128e8__generated,
            0x0031_28e8
        ),
        (
            oc736_fake_31be50,
            OC736_PREV_31BE50,
            ee::s10::OVERRIDE_0031BE50,
            ee::s10::f_0031be50__generated,
            0x0031_be50
        ),
        (
            oc736_fake_3a6948,
            OC736_PREV_3A6948,
            ee::s13::OVERRIDE_003A6948,
            ee::s13::f_003a6948__generated,
            0x003a_6948
        ),
        (
            oc736_fake_3b3578,
            OC736_PREV_3B3578,
            ee::s13::OVERRIDE_003B3578,
            ee::s13::f_003b3578__generated,
            0x003b_3578
        ),
        (
            oc736_fake_28b180,
            OC736_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc736_fake_2b3eb0,
            OC736_PREV_2B3EB0,
            ee::s08::OVERRIDE_002B3EB0,
            ee::s08::f_002b3eb0__generated,
            0x002b_3eb0
        ),
        (
            oc736_fake_2a77f8,
            OC736_PREV_2A77F8,
            ee::s08::OVERRIDE_002A77F8,
            ee::s08::f_002a77f8__generated,
            0x002a_77f8
        ),
        (
            oc736_fake_2a7c68,
            OC736_PREV_2A7C68,
            ee::s08::OVERRIDE_002A7C68,
            ee::s08::f_002a7c68__generated,
            0x002a_7c68
        ),
        (
            oc736_fake_2a7a20,
            OC736_PREV_2A7A20,
            ee::s08::OVERRIDE_002A7A20,
            ee::s08::f_002a7a20__generated,
            0x002a_7a20
        ),
        (
            oc736_fake_2a7f90,
            OC736_PREV_2A7F90,
            ee::s08::OVERRIDE_002A7F90,
            ee::s08::f_002a7f90__generated,
            0x002a_7f90
        ),
        (
            oc736_fake_2a7ff8,
            OC736_PREV_2A7FF8,
            ee::s08::OVERRIDE_002A7FF8,
            ee::s08::f_002a7ff8__generated,
            0x002a_7ff8
        ),
        (
            oc736_fake_2b3ee8,
            OC736_PREV_2B3EE8,
            ee::s08::OVERRIDE_002B3EE8,
            ee::s08::f_002b3ee8__generated,
            0x002b_3ee8
        ),
        (
            oc736_fake_2a7890,
            OC736_PREV_2A7890,
            ee::s08::OVERRIDE_002A7890,
            ee::s08::f_002a7890__generated,
            0x002a_7890
        ),
        (
            oc736_fake_19e538,
            OC736_PREV_19E538,
            ee::s03::OVERRIDE_0019E538,
            ee::s03::f_0019e538__generated,
            0x0019_e538
        ),
        (
            oc736_fake_19f3e8,
            OC736_PREV_19F3E8,
            ee::s03::OVERRIDE_0019F3E8,
            ee::s03::f_0019f3e8__generated,
            0x0019_f3e8
        ),
        (
            oc736_fake_19f548,
            OC736_PREV_19F548,
            ee::s03::OVERRIDE_0019F548,
            ee::s03::f_0019f548__generated,
            0x0019_f548
        ),
        (
            oc736_fake_1a0548,
            OC736_PREV_1A0548,
            ee::s03::OVERRIDE_001A0548,
            ee::s03::f_001a0548__generated,
            0x001a_0548
        ),
    );

    /// Machine state shared by the four tests: scrambled registers, fake
    /// hooks, the fakes' gate, stack junk below `sp` (half of its words are 0,
    /// so frame slots the callees fill later read as both set and clear), the
    /// world at `gp-0x848`, and the graphics manager (`gp-0x854`) with a vtable
    /// whose methods are fake calls.
    pub(crate) fn oc736_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(FX_CTRL, FX_MAGIC);
        for i in 1..=0x300u32 {
            let w = if r.next_u32() % 2 == 0 {
                0
            } else {
                r.next_u32()
            };
            c.bus.write32(crate::difftest::SP - 4 * i, w);
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x848), FX_WORLD);
        c.bus.write32(FX_WORLD + 0x7c, FX_OBJ);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), FX_GRMAN);
        c.bus.write32(FX_GRMAN + 0x10d8, FX_GRVT);
        // Every method slot the tests reach: {delta, fake address}.
        for off in [0x170u32, 0x190] {
            c.bus.write16(FX_GRVT + off, 0x10 * (seed % 3) as u16);
            c.bus.write32(FX_GRVT + off + 4, fakes::FAKE + 0x10);
        }
        // The back-end interface the ctor calls virtual methods of.
        c.bus.write32(FX_IFACE + 0xc, FX_IFVT);
        c.bus.write16(FX_IFVT + 8, 0x20);
        c.bus.write32(FX_IFVT + 0xc, fakes::FAKE + 0x20);
        oc736_force(c, 0x0014_dd58, FX_IFACE);
        r
    }

    /// The scan of `InitWorldList`: whether the file check (`0x3a6948`, the
    /// result of `CheckWorldFiles`) succeeds and `IsTrackSelectable` accepts.
    pub(crate) fn oc736_world_scan(c: &mut Cpu, seed: u32) {
        if seed % 3 == 0 {
            oc736_force_zero(c, 0x003a_6948);
        }
        if (seed / 3) % 2 == 0 {
            oc736_force_zero(c, 0x0017_9fc8);
        }
        c.bus.write32(0x004a_1290, 0x0044_0000 + 0x10 * seed);
    }
}
