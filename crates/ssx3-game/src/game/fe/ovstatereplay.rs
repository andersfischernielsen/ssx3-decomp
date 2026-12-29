//! `src/fe/ovstatereplay.cpp`: the jump-table fragments of the old replay overlay unit, and the
//! one stub every fragment entry of the game crate points at.
//!
//! A fragment (`lbl_*`, `*_tail*`) is a case label or a shared tail of a switch inside another
//! function, not a function of its own (`docs/porting/fragments.tsv`). Every one of them is
//! unreachable now: its owner is installed typed and handles the jump-table arm itself, or
//! (0x372144..0x372188) nothing in the image reaches it (`crates/ssx3-game-fe/src/festates_7.rs`).
//! Their entries stay in the override tables while `overrides.txt` and the generated code still
//! list the addresses, and all point at `fragment_unreachable`, which halts.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name). Every entry is a fragment.
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0017_fe2c, fragment_unreachable, "lbl_0017FE2C"),
    (0x0017_fe4c, fragment_unreachable, "lbl_0017FE4C"),
    (0x0017_fe54, fragment_unreachable, "lbl_0017FE54"),
    (0x0017_fe5c, fragment_unreachable, "lbl_0017FE5C"),
    (0x0017_fe64, fragment_unreachable, "lbl_0017FE64"),
    (0x001f_f780, fragment_unreachable, "lbl_001FF780"),
    (0x001f_f790, fragment_unreachable, "lbl_001FF790"),
    (0x001f_f798, fragment_unreachable, "lbl_001FF798"),
    (0x001f_f7a8, fragment_unreachable, "lbl_001FF7A8"),
    (0x0037_2144, fragment_unreachable, "lbl_00372144"),
    (0x0037_2154, fragment_unreachable, "lbl_00372154"),
    (0x0037_2178, fragment_unreachable, "lbl_00372178"),
    (0x0037_2188, fragment_unreachable, "lbl_00372188"),
    (0x003a_019c, fragment_unreachable, "lbl_003A019C"),
    (0x003a_01a4, fragment_unreachable, "lbl_003A01A4"),
    (0x003a_01ac, fragment_unreachable, "lbl_003A01AC"),
    (0x003a_01bc, fragment_unreachable, "lbl_003A01BC"),
    (0x003a_01cc, fragment_unreachable, "lbl_003A01CC"),
    (0x003a_01dc, fragment_unreachable, "lbl_003A01DC"),
    (0x003a_01ec, fragment_unreachable, "lbl_003A01EC"),
    (0x003a_01fc, fragment_unreachable, "lbl_003A01FC"),
    (0x003a_0228, fragment_unreachable, "lbl_003A0228"),
    (0x003a_0238, fragment_unreachable, "lbl_003A0238"),
    (0x003a_0248, fragment_unreachable, "lbl_003A0248"),
    (0x003a_0258, fragment_unreachable, "lbl_003A0258"),
    (0x003a_0268, fragment_unreachable, "lbl_003A0268"),
    (0x003a_0270, fragment_unreachable, "lbl_003A0270"),
    (0x003a_3898, fragment_unreachable, "lbl_003A3898"),
    (0x003a_38a8, fragment_unreachable, "lbl_003A38A8"),
    (0x003a_38b8, fragment_unreachable, "lbl_003A38B8"),
    (0x003a_38c8, fragment_unreachable, "lbl_003A38C8"),
    (0x003a_38dc, fragment_unreachable, "lbl_003A38DC"),
    (0x003a_38f0, fragment_unreachable, "lbl_003A38F0"),
    (0x003a_3904, fragment_unreachable, "lbl_003A3904"),
    (0x003a_3938, fragment_unreachable, "lbl_003A3938"),
    (0x003a_3940, fragment_unreachable, "lbl_003A3940"),
    (0x003a_3948, fragment_unreachable, "lbl_003A3948"),
    (0x003a_3958, fragment_unreachable, "lbl_003A3958"),
    (0x003a_3968, fragment_unreachable, "lbl_003A3968"),
    (0x003a_3994, fragment_unreachable, "lbl_003A3994"),
    (0x003a_39a4, fragment_unreachable, "lbl_003A39A4"),
    (0x003a_39b4, fragment_unreachable, "lbl_003A39B4"),
    (0x003a_39c4, fragment_unreachable, "lbl_003A39C4"),
    (0x003a_39d4, fragment_unreachable, "lbl_003A39D4"),
    (0x003a_39e0, fragment_unreachable, "lbl_003A39E0"),
    (0x0042_1ed4, fragment_unreachable, "lbl_00421ED4"),
    (0x0042_1ef4, fragment_unreachable, "lbl_00421EF4"),
];

/// The body of every jump-table fragment entry (`docs/porting/fragments.tsv`): reaching one means
/// a typed owner left its jump table to the old code, or dead code ran. Halts with a message.
pub(crate) fn fragment_unreachable(c: &mut Cpu) {
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "jump-table fragment reached: its owner is typed (docs/porting/fragments.tsv)",
    );
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;
    use crate::difftest::elf_image;
    use crate::difftest::events::driven;
    use crate::difftest::fakes;

    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::*;

    use std::ptr::addr_of_mut;

    /// The 52 fragments of `docs/porting/fragments.tsv`.
    const FRAGMENTS: [u32; 52] = [
        0x0017_fe2c,
        0x0017_fe34,
        0x0017_fe3c,
        0x0017_fe44,
        0x0017_fe4c,
        0x0017_fe54,
        0x0017_fe5c,
        0x0017_fe64,
        0x001f_f780,
        0x001f_f790,
        0x001f_f798,
        0x001f_f7a8,
        0x0037_2144,
        0x0037_2154,
        0x0037_2178,
        0x0037_2188,
        0x003a_019c,
        0x003a_01a4,
        0x003a_01ac,
        0x003a_01bc,
        0x003a_01cc,
        0x003a_01dc,
        0x003a_01ec,
        0x003a_01fc,
        0x003a_0228,
        0x003a_0238,
        0x003a_0248,
        0x003a_0258,
        0x003a_0268,
        0x003a_0270,
        0x003a_0274,
        0x003a_3898,
        0x003a_38a8,
        0x003a_38b8,
        0x003a_38c8,
        0x003a_38dc,
        0x003a_38f0,
        0x003a_3904,
        0x003a_3938,
        0x003a_3940,
        0x003a_3948,
        0x003a_3958,
        0x003a_3968,
        0x003a_3994,
        0x003a_39a4,
        0x003a_39b4,
        0x003a_39c4,
        0x003a_39d4,
        0x003a_39dc,
        0x003a_39e0,
        0x0042_1ed4,
        0x0042_1ef4,
    ];

    /// Every fragment has exactly one entry in the four tables that held them, and each entry
    /// points at the halting stub.
    #[test]
    fn every_fragment_entry_halts() {
        let tables: [&[(u32, GuestFn, &str)]; 4] = [
            OVERRIDES,
            crate::game::fe::debugfe::OVERRIDES,
            crate::game::ui::uivector::OVERRIDES,
            crate::game::misc::OVERRIDES,
        ];
        let stub: GuestFn = fragment_unreachable;
        for addr in FRAGMENTS {
            let entries: Vec<_> = tables
                .iter()
                .flat_map(|t| t.iter())
                .filter(|(a, _, _)| *a == addr)
                .collect();
            assert_eq!(
                entries.len(),
                1,
                "fragment {addr:#010x}: {} entries",
                entries.len()
            );
            let (_, f, name) = entries[0];
            assert!(
                std::ptr::fn_addr_eq(*f, stub),
                "fragment {addr:#010x} ({name}) does not point at fragment_unreachable"
            );
        }
        let total: usize = tables.iter().map(|t| t.len()).sum();
        assert_eq!(
            total,
            FRAGMENTS.len(),
            "the tables hold entries that are not fragments"
        );
    }

    /// Gate word of this module's fakes (own address and magic in the machine's
    /// RAM: other tests' machines run the real bodies).
    pub(crate) const OC1526_CTRL: u32 = DATA + 0xf_0000;

    pub(crate) const OC1526_MAGIC: u32 = 0x1526_f00d;

    /// Fixture objects, clear of the allocator pools, the arena and the call log.
    pub(crate) const OC1526_BASE: u32 = DATA + 0x9_0000;

    macro_rules! oc1526_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1526_CTRL) != OC1526_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc1526_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc1526_fakes! {
        oc1526_fake_init_a, 0x0042_c300, ee::s15::OVERRIDE_0042C300, ee::s15::f_0042c300__generated;
        oc1526_fake_init_b, 0x0042_4020, ee::s15::OVERRIDE_00424020, ee::s15::f_00424020__generated;
        oc1526_fake_main, 0x0031_af80, ee::s10::OVERRIDE_0031AF80, ee::s10::f_0031af80__generated;
        oc1526_fake_exit, 0x0042_c6e8, ee::s15::OVERRIDE_0042C6E8, ee::s15::f_0042c6e8__generated;
        oc1526_fake_state_ctor, 0x0039_e2a0, ee::s13::OVERRIDE_0039E2A0, ee::s13::f_0039e2a0__generated;
        oc1526_fake_get_a, 0x001a_1cd0, ee::s03::OVERRIDE_001A1CD0, ee::s03::f_001a1cd0__generated;
        oc1526_fake_get_b, 0x0014_dc80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated;
        oc1526_fake_get_c, 0x0014_dd58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated;
        oc1526_fake_get_d, 0x0014_7488, ee::s01::OVERRIDE_00147488, ee::s01::f_00147488__generated;
        oc1526_fake_get_e, 0x0014_a130, ee::s01::OVERRIDE_0014A130, ee::s01::f_0014a130__generated;
        oc1526_fake_get_f, 0x0014_6d98, ee::s01::OVERRIDE_00146D98, ee::s01::f_00146d98__generated;
        oc1526_fake_get_g, 0x0015_0928, ee::s01::OVERRIDE_00150928, ee::s01::f_00150928__generated;
    }

    /// Fixture for the reward gallery constructor: the base constructor and every
    /// lookup are fakes with forced results (call 3 returns the looked-up object, call 6
    /// the category that picks the jump-table arm); `a3` and the byte argument vary.
    pub(crate) fn oc1526_ctor_setup(c: &mut Cpu, seed: u32, calls: u32) -> crate::difftest::Rng {
        oc1526_hook();
        let r = fakes::machine_rt(c, seed, 0x1526_c, calls);
        elf_image(c);
        c.bus.write32(OC1526_CTRL, OC1526_MAGIC);
        let h = fakes::mix(seed as u64 ^ 0x1526_0000);
        let b = OC1526_BASE;
        let (obj, vt, st) = (b + 0x1000, b + 0x2000, b + 0x3000);
        c.bus.write32(b + 0x10, st);
        c.bus.write32(obj + 0xc, vt);
        c.bus.write16(vt + 0x10, (((h >> 20) % 16) * 4) as u16);
        c.bus.write32(vt + 0x14, fakes::FAKE + 0x10);
        // Call 3 (the object lookup) returns `obj`.
        c.bus.write32(fakes::LOG_RESULTS + 4 * 3, obj);
        let s3_set = (h & 1) != 0;
        // With a3 set, call 6 returns the category: 0x11..0x15 pick a jump-table arm,
        // others fall through to the default.
        let cats = [0x11u32, 0x12, 0x13, 0x14, 0x15, 0x30, 0x10];
        c.bus.write32(
            fakes::LOG_RESULTS + 4 * 6,
            cats[((h >> 4) % cats.len() as u64) as usize],
        );
        c.g[A0][0] = b as u64;
        c.g[A2][0] = (h >> 8) & 0xff;
        c.g[A3][0] = if s3_set { 0x1234_5678 } else { 0 };
        c.g[T0][0] = (h >> 16) & 0xffff_ffff;
        c.pc = 0x001c_eea0;
        r
    }

    /// The seeds take many distinct paths (a3 set or not, each jump-table arm, the
    /// default, unwinds at different calls).
    #[test]
    fn c_fe_state_reward_gallery_ctor_path_count() {
        // It counts the old body's paths outside the harness: live only (a replay has none).
        if crate::difftest::vectors::replay() {
            return;
        }
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..64 {
            let mut c = crate::difftest::fresh();
            oc1526_ctor_setup(&mut c, seed, 11);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s04::f_001ceea0__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 6, "only {} distinct paths", seen.len());
    }

    driven!(oc1526_ctor_gen_driven, ee::s04::f_001ceea0__generated);
}
