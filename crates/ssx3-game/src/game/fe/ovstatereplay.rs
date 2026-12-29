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
}
