//! `src/sound/streamsys.cpp`: the replacements are typed functions in `ssx3-game-sound`
//! now. Two old tests of other units, and the fakes they need, are left here.

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    use std::sync::atomic::AtomicUsize;

    /// The fakes' gate word and the fixture objects, clear of the fakes' call
    /// log (`DATA + 0x10_0000`) and pointer range (`DATA .. DATA + 0x4_0000`).
    pub(crate) const OC775_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC775_MAGIC: u32 = 0x4f43_3737 + 5;

    pub(crate) const OC775_OBJ: u32 = DATA + 0x30_0000;

    /// Gated fakes for the callees that have an override slot.
    macro_rules! oc775_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC775_CTRL) != OC775_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            fn oc775_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc775_fakes!(
        (
            oc775_fake_002aa7f0,
            OC775_PREV_002AA7F0,
            ee::s08::OVERRIDE_002AA7F0,
            ee::s08::f_002aa7f0__generated,
            0x002a_a7f0
        ),
        (
            oc775_fake_002ade88,
            OC775_PREV_002ADE88,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88
        ),
        (
            oc775_fake_00317e30,
            OC775_PREV_00317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc775_fake_003b5a28,
            OC775_PREV_003B5A28,
            ee::s13::OVERRIDE_003B5A28,
            ee::s13::f_003b5a28__generated,
            0x003b_5a28
        ),
        (
            oc775_fake_002948a0,
            OC775_PREV_002948A0,
            ee::s07::OVERRIDE_002948A0,
            ee::s07::f_002948a0__generated,
            0x0029_48a0
        ),
        (
            oc775_fake_002a4590,
            OC775_PREV_002A4590,
            ee::s08::OVERRIDE_002A4590,
            ee::s08::f_002a4590__generated,
            0x002a_4590
        ),
        (
            oc775_fake_00287968,
            OC775_PREV_00287968,
            ee::s07::OVERRIDE_00287968,
            ee::s07::f_00287968__generated,
            0x0028_7968
        ),
        (
            oc775_fake_002b0e60,
            OC775_PREV_002B0E60,
            ee::s08::OVERRIDE_002B0E60,
            ee::s08::f_002b0e60__generated,
            0x002b_0e60
        ),
        (
            oc775_fake_00317530,
            OC775_PREV_00317530,
            ee::s10::OVERRIDE_00317530,
            ee::s10::f_00317530__generated,
            0x0031_7530
        ),
        (
            oc775_fake_00317550,
            OC775_PREV_00317550,
            ee::s10::OVERRIDE_00317550,
            ee::s10::f_00317550__generated,
            0x0031_7550
        ),
        (
            oc775_fake_0014dc80,
            OC775_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc775_fake_0014dd58,
            OC775_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc775_fake_0014bd78,
            OC775_PREV_0014BD78,
            ee::s01::OVERRIDE_0014BD78,
            ee::s01::f_0014bd78__generated,
            0x0014_bd78
        ),
        (
            oc775_fake_0014af10,
            OC775_PREV_0014AF10,
            ee::s01::OVERRIDE_0014AF10,
            ee::s01::f_0014af10__generated,
            0x0014_af10
        ),
        (
            oc775_fake_00397c40,
            OC775_PREV_00397C40,
            ee::s13::OVERRIDE_00397C40,
            ee::s13::f_00397c40__generated,
            0x0039_7c40
        ),
        (
            oc775_fake_001a2b00,
            OC775_PREV_001A2B00,
            ee::s03::OVERRIDE_001A2B00,
            ee::s03::f_001a2b00__generated,
            0x001a_2b00
        ),
        (
            oc775_fake_0019ce68,
            OC775_PREV_0019CE68,
            ee::s03::OVERRIDE_0019CE68,
            ee::s03::f_0019ce68__generated,
            0x0019_ce68
        ),
        (
            oc775_fake_001a0498,
            OC775_PREV_001A0498,
            ee::s03::OVERRIDE_001A0498,
            ee::s03::f_001a0498__generated,
            0x001a_0498
        ),
        (
            oc775_fake_00317d70,
            OC775_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc775_fake_001a0720,
            OC775_PREV_001A0720,
            ee::s03::OVERRIDE_001A0720,
            ee::s03::f_001a0720__generated,
            0x001a_0720
        ),
        (
            oc775_fake_001a2e20,
            OC775_PREV_001A2E20,
            ee::s03::OVERRIDE_001A2E20,
            ee::s03::f_001a2e20__generated,
            0x001a_2e20
        ),
        (
            oc775_fake_0028b180,
            OC775_PREV_0028B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc775_fake_003de670,
            OC775_PREV_003DE670,
            ee::s14::OVERRIDE_003DE670,
            ee::s14::f_003de670__generated,
            0x003d_e670
        ),
        (
            oc775_fake_00391708,
            OC775_PREV_00391708,
            ee::s12::OVERRIDE_00391708,
            ee::s12::f_00391708__generated,
            0x0039_1708
        ),
    );

    /// `Font_ctor` (already hand-written in `lightman`): default UV transforms
    /// and colours into a random font object, then `Font_Load` (a gated
    /// fake, unwinding on some seeds).
    #[test]
    fn font_ctor_matches() {
        oc775_install_fakes();
        check(
            ee::s12::f_003915e8__generated,
            crate::game::render::lightman::font_ctor,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x775d, 1);
                c.bus.write32(OC775_CTRL, OC775_MAGIC);
                for w in 0..0x20u32 {
                    c.bus.write32(OC775_OBJ + 4 * w, r.next_u32());
                }
                c.g[A0][0] = sx(OC775_OBJ);
                c.g[A1][0] = sx(DATA + 0x20_0000);
                c.g[A2][0] = (seed % 3) as u64;
            },
        );
    }

    /// Gate word of this test's callee fakes (in the machine's own RAM).
    const FL_CTRL: u32 = DATA + 0x38_0000;

    const FL_MAGIC: u32 = 0x0815_f1a0;

    /// Every callee of the function under test; all are faked (the real
    /// chains reach the disc loader and the state constructors, which run
    /// away on test data).
    const FL_ADDRS: [u32; 17] = [
        0x0031_7530,
        0x0031_7550,
        0x0014_dc80,
        0x0014_dd58,
        0x0014_bd78,
        0x0014_af10,
        0x0039_7c40,
        0x001a_2b00,
        0x0019_ce68,
        0x001a_0498,
        0x0031_7d70,
        0x001a_0720,
        0x001a_2e20,
        0x0038_acd0,
        0x0028_b180,
        0x0028_5fb0,
        0x002c_6e98,
    ];

    fn fl_idx(addr: u32) -> u32 {
        FL_ADDRS
            .iter()
            .position(|&a| a == addr)
            .expect("fake address") as u32
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns a
    /// small number (the allocator, constructors and library lookups keep
    /// the fake's pointer), or 0 for the calls the fixture's per-callee mask
    /// picks (bit n = nth call of that callee: a failed allocation, a
    /// missing object).
    fn fl_fake_call(c: &mut Cpu, addr: u32) {
        let i = fl_idx(addr);
        let (mask, count) = (FL_CTRL + 0x100 + 4 * i, FL_CTRL + 0x300 + 4 * i);
        let n = c.bus.read32(count);
        c.bus.write32(count, n.wrapping_add(1));
        let zm = c.bus.read32(mask);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let zero = n < 32 && zm >> n & 1 != 0;
        if zero {
            c.g[V0][0] = 0;
        } else if !matches!(
            addr,
            0x0014_dc80 | 0x0014_dd58 | 0x0031_7d70 | 0x0028_b180 | 0x001a_0720 | 0x001a_2e20
        ) {
            c.g[V0][0] >>= 4;
            c.g[V0][0] &= 3;
        }
    }

    macro_rules! fl_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(FL_CTRL) != FL_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fl_fake_call(c, $addr);
                }
            )*
            fn fl_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    fl_fakes!(
        (
            fl_fk_00317530,
            FL_PREV_00317530,
            ee::s10::OVERRIDE_00317530,
            ee::s10::f_00317530__generated,
            0x0031_7530
        ),
        (
            fl_fk_00317550,
            FL_PREV_00317550,
            ee::s10::OVERRIDE_00317550,
            ee::s10::f_00317550__generated,
            0x0031_7550
        ),
        (
            fl_fk_0014dc80,
            FL_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fl_fk_0014dd58,
            FL_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fl_fk_0014bd78,
            FL_PREV_0014BD78,
            ee::s01::OVERRIDE_0014BD78,
            ee::s01::f_0014bd78__generated,
            0x0014_bd78
        ),
        (
            fl_fk_0014af10,
            FL_PREV_0014AF10,
            ee::s01::OVERRIDE_0014AF10,
            ee::s01::f_0014af10__generated,
            0x0014_af10
        ),
        (
            fl_fk_00397c40,
            FL_PREV_00397C40,
            ee::s13::OVERRIDE_00397C40,
            ee::s13::f_00397c40__generated,
            0x0039_7c40
        ),
        (
            fl_fk_001a2b00,
            FL_PREV_001A2B00,
            ee::s03::OVERRIDE_001A2B00,
            ee::s03::f_001a2b00__generated,
            0x001a_2b00
        ),
        (
            fl_fk_0019ce68,
            FL_PREV_0019CE68,
            ee::s03::OVERRIDE_0019CE68,
            ee::s03::f_0019ce68__generated,
            0x0019_ce68
        ),
        (
            fl_fk_001a0498,
            FL_PREV_001A0498,
            ee::s03::OVERRIDE_001A0498,
            ee::s03::f_001a0498__generated,
            0x001a_0498
        ),
        (
            fl_fk_00317d70,
            FL_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fl_fk_001a0720,
            FL_PREV_001A0720,
            ee::s03::OVERRIDE_001A0720,
            ee::s03::f_001a0720__generated,
            0x001a_0720
        ),
        (
            fl_fk_001a2e20,
            FL_PREV_001A2E20,
            ee::s03::OVERRIDE_001A2E20,
            ee::s03::f_001a2e20__generated,
            0x001a_2e20
        ),
        (
            fl_fk_0038acd0,
            FL_PREV_0038ACD0,
            ee::s12::OVERRIDE_0038ACD0,
            ee::s12::f_0038acd0__generated,
            0x0038_acd0
        ),
        (
            fl_fk_0028b180,
            FL_PREV_0028B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            fl_fk_00285fb0,
            FL_PREV_00285FB0,
            ee::s07::OVERRIDE_00285FB0,
            ee::s07::f_00285fb0__generated,
            0x0028_5fb0
        ),
        (
            fl_fk_002c6e98,
            FL_PREV_002C6E98,
            ee::s08::OVERRIDE_002C6E98,
            ee::s08::f_002c6e98__generated,
            0x002c_6e98
        ),
    );

    /// Arm the fakes and give each callee a random call mask (none, all, or
    /// random bits, by seed and callee).
    fn fl_arm(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fl_install_fakes();
        c.bus.write32(FL_CTRL, FL_MAGIC);
        for i in 0..FL_ADDRS.len() as u32 {
            let z = match (seed / 5 + i) % 5 {
                0 | 1 => 0,
                2 => u32::MAX,
                _ => r.next_u32(),
            };
            c.bus.write32(FL_CTRL + 0x100 + 4 * i, z);
        }
    }

    /// The fixture of `FEModule_Load`: the module object with a valid UI
    /// object at `+0xc`, the progress object (`gp+0x2a74`), the engine
    /// (`gp-0x854`) and the world (`gp-0x848`) with fake-method vtables, and
    /// the locale object (`world+0x8c`) whose language byte and loaded-table
    /// slots vary by seed (the real, unslotted `FELocale_LoadFETables` runs
    /// on it; its allocation and string table load are faked).
    fn fl_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) {
        let mut r = machine(c, seed, salt, calls);
        crate::difftest::elf_image(c);
        fl_arm(c, &mut r, seed);
        let g = |off: u32| GAME_GP - off;
        let this = DATA + 0x30_0000;
        fill(c, &mut r, this, 0x40);
        let ui = DATA + 0x30_1000;
        fill(c, &mut r, ui, 0x20);
        c.bus.write32(this + 0xc, ui);
        c.bus.write32(GAME_GP + 0x2a74, DATA + 0x30_2000);
        let (engine, evt) = (DATA + 0x30_4000, DATA + 0x30_5000);
        c.bus.write32(g(0x854), engine);
        c.bus.write32(engine + 0x10d8, evt);
        c.bus.write16(evt + 0x160, (r.next_u32() & 0x70) as u16);
        c.bus.write32(evt + 0x164, FAKE);
        let (world, locale, cam, cam_vt) = (
            DATA + 0x31_0000,
            DATA + 0x32_0000,
            DATA + 0x31_1000,
            DATA + 0x31_2000,
        );
        c.bus.write32(g(0x848), world);
        c.bus.write32(world + 0x8c, locale);
        c.bus.write32(world + 0x88, r.next_u32());
        c.bus.write32(world + 0x7c, cam);
        c.bus.write32(cam + 0xa0, cam_vt);
        c.bus.write16(cam_vt + 0x18, 0);
        c.bus.write32(cam_vt + 0x1c, FAKE);
        for i in 0..8 {
            c.bus.write32(
                locale + 8 + 4 * i,
                if (seed / 5 + i) % 3 == 0 {
                    DATA + 0x32_1000
                } else {
                    0
                },
            );
        }
        c.bus
            .write8(locale + 1, [0u8, 1, 2, 3, 4, 9][(seed % 6) as usize]);
        c.g[A0][0] = sx(this);
        c.pc = 0x001a_1ec0;
    }

    /// Several distinct paths (cycle totals) are taken over the seeds.
    #[test]
    fn fe_module_load_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = crate::difftest::fresh();
            fl_fixture(&mut c, seed, 0x1a1ec0, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s03::f_001a1ec0__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 5, "only {} paths: {seen:?}", seen.len());
    }

    // ---------- Stream coverage for the ported libs ----------
    // Our stream tests, renamed with `_live` (live-fixture stream), run
    // against main's bodies. Keepers pin paths or assert properties
    // main's tests do not cover.

    use crate::difftest::events::driven;

    driven!(pause_live_gen, ee::s08::f_002aac98__generated);

    driven!(resume_live_gen, ee::s08::f_002aad08__generated);
}
