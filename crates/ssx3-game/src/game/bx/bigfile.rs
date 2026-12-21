//! `src/bx/bigfile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::guest;

use crate::call::Frame;

#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_2740,
        big_file_get_footer_version,
        "BigFile_GetFooterVersion",
    ),
    (
        0x003e_2d00,
        big_file_get_entry_offset,
        "BigFile_GetEntryOffset",
    ),
    (
        0x003e_2d30,
        big_file_get_entry_offset_2,
        "BigFile_GetEntryOffset_2",
    ),
    (
        0x003e_2d60,
        big_file_get_entry_data_by_index,
        "BigFile_GetEntryDataByIndex",
    ),
    (
        0x003e_2da8,
        big_file_get_entry_data_by_index_2,
        "BigFile_GetEntryDataByIndex_2",
    ),
];

// ---------------------------------------------------------------------------
// BigFile_GetHeaderSize (0x3e2580)

// ---------------------------------------------------------------------------
// BigFile_GetFooter (0x3e2610)

pub(crate) mod callee {

    pub(crate) use crate::game::lib::eafile::callee::BIG_FILE_FIND_ENTRY;

    pub(crate) use crate::game::lib::eafile::callee::BIG_FILE_GET_FOOTER;

    pub(crate) use crate::game::lib::eafile::callee::EA_FILE_BIG_FIND_ENTRY;
}

/// `u32 BigFile_GetFooterVersion(...)` (0x3e2740): reads the footer
/// version word through BigFile_GetFooter.
pub fn big_file_get_footer_version(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x20);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x003e_2758);
        c.sw(c.g[SP][0] as u32, 0);
        callee::BIG_FILE_GET_FOOTER.call(c, 0x003e_2758)?;
        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 BigFile_GetEntryOffset(path, name)` (0x3e2d00): finds an entry
/// and reports the offset word it wrote to the out slot.
pub fn big_file_get_entry_offset(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 4;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        let missing = c.g[A1][0] == 0;
        c.sw(c.g[SP][0] as u32, 0);
        if !missing {
            c.cycles += 4;
            c.g[A2][0] = 0;
            c.g[A3][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x003e_2d20);
            c.g[T0][0] = 0;
            callee::BIG_FILE_FIND_ENTRY.call(c, 0x003e_2d20)?;
        }
        c.cycles += 4;
        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 BigFile_GetEntryOffset_2(path, name)` (0x3e2d30): same via the
/// EAFile entry point.
pub fn big_file_get_entry_offset_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 4;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        let missing = c.g[A1][0] == 0;
        c.sw(c.g[SP][0] as u32, 0);
        if !missing {
            c.cycles += 4;
            c.g[A2][0] = 0;
            c.g[A3][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x003e_2d50);
            c.g[T0][0] = 0;
            callee::EA_FILE_BIG_FIND_ENTRY.call(c, 0x003e_2d50)?;
        }
        c.cycles += 4;
        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 BigFile_GetEntryDataByIndex(...)` (0x3e2d60): finds an entry by
/// index and returns base plus the stored offset.
pub fn big_file_get_entry_data_by_index(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x30);
        c.g[A2][0] = c.g[A1][0];
        frame.save(c, S0, 0x20);
        c.g[A1][0] = 0;
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        c.g[A3][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x003e_2d84);
        c.g[T0][0] = 0;
        callee::BIG_FILE_FIND_ENTRY.call(c, 0x003e_2d84)?;
        let found = c.g[V0][0] != 0;
        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
        if found {
            c.cycles += 1;
            c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 BigFile_GetEntryDataByIndex_2(...)` (0x3e2da8): same via the
/// EAFile entry point.
pub fn big_file_get_entry_data_by_index_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x30);
        c.g[A2][0] = c.g[A1][0];
        frame.save(c, S0, 0x20);
        c.g[A1][0] = 0;
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        c.g[A3][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x003e_2dcc);
        c.g[T0][0] = 0;
        callee::EA_FILE_BIG_FIND_ENTRY.call(c, 0x003e_2dcc)?;
        let found = c.g[V0][0] != 0;
        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
        if found {
            c.cycles += 1;
            c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// BigFile_ctor_2 (0x3168b0)

// ---------------------------------------------------------------------------
// BigFile_dtor (0x3168e8)

// ---------------------------------------------------------------------------
// BigFile_Unmount (0x316930)

// ---------------------------------------------------------------------------
// BigFile_Mount (0x316978)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::check_paths;

    use crate::difftest::events::driven;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    pub(crate) use crate::game::lib::eafile::tests::put_ascii;
    pub(crate) use crate::game::lib::eafile::tests::stream_block;
    pub(crate) use crate::game::lib::eafile::tests::zero_block;

    // -- 0x003e2580 BigFile_GetHeaderSize ------------------------------------

    // -- 0x003e2610 BigFile_GetFooter ----------------------------------------

    /// `EAFile_StrICmp`'s ctype table (upper-case letters flagged).
    const CTYPE: u32 = 0x0049_9c81;

    /// The entry names of the test archive (`put_big`).
    const NAMES: [&str; 4] = ["alpha", "Beta", "gamma", "d"];

    /// Where the lookup tests put the archive and the looked-up name.
    const BIG: u32 = DATA + 0x700;

    const NAME_AT: u32 = DATA + 0x400;

    /// Write `v` big-endian at `at` (any alignment).
    fn put_be(c: &mut Cpu, at: u32, v: u32, width: u32) {
        for i in 0..width {
            c.bus.write8(at + i, (v >> (8 * (width - 1 - i))) as u8);
        }
    }

    /// A BIG archive at `big` holding `NAMES` (entry `i` at offset
    /// `0x100 * (i + 1)`, size `0x10 + i`): kind 0 `BIGF` (4-byte fields,
    /// count at +8, header size at +0xc), kind 1 `C0FB` (3-byte fields, count
    /// at +4, header size - 4 at +2), anything else no archive (zeroed).
    fn put_big(c: &mut Cpu, big: u32, kind: u32) {
        for b in b'A'..=b'Z' {
            c.bus.write8(CTYPE + b as u32, 1);
        }
        zero_block(c, big, 0x40);
        let (start, width) = match kind {
            0 => (big + 0x10, 4),
            1 => (big + 6, 3),
            _ => return,
        };
        let mut at = start;
        for (i, name) in NAMES.iter().enumerate() {
            put_be(c, at, 0x100 * (i as u32 + 1), width);
            put_be(c, at + width, 0x10 + i as u32, width);
            put_ascii(c, at + 2 * width, name);
            at += 2 * width + name.len() as u32 + 1;
        }
        let header = at - big;
        if kind == 0 {
            put_ascii(c, big, "BIGF");
            put_be(c, big + 8, NAMES.len() as u32, 4);
            put_be(c, big + 0xc, header, 4);
        } else {
            c.bus.write8(big, 0xc0);
            c.bus.write8(big + 1, 0xfb);
            put_be(c, big + 2, header - 4, 2);
            put_be(c, big + 4, NAMES.len() as u32, 2);
        }
    }

    /// The name looked up for `digit`: an entry's (exact), another's in
    /// swapped case, a missing one, or null.
    fn lookup_name(c: &mut Cpu, digit: u32) -> u64 {
        let name = match digit % 4 {
            0 => NAMES[2].to_string(),
            1 => NAMES[1].to_ascii_uppercase(),
            2 => "zeta".to_string(),
            _ => return 0,
        };
        put_ascii(c, NAME_AT, &name);
        sx(NAME_AT)
    }

    driven!(gen_big_file_find_entry, ee::s14::f_003e2ce0__generated);

    driven!(gen_big_file_get_entry_count, ee::s14::f_003e2ee0__generated);

    /// Indexed lookups (in range or not) in a `BIGF`, `C0FB` or no archive.
    fn by_index_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = machine(c, seed, salt, 0);
        put_big(c, BIG, seed % 3);
        c.g[A0][0] = sx(BIG);
        c.g[A1][0] = (seed / 3 % 6) as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = sx(DATA + 0x500);
        c.pc = entry;
    }

    fn big_file_get_entry_data_by_index_2_setup(c: &mut Cpu, seed: u32) {
        by_index_setup(c, seed, 0x3e_2da8, 0x003e_2da8);
    }

    /// Same via the EAFile entry point.
    #[test]
    fn big_file_get_entry_data_by_index_2_matches() {
        check_paths(
            gen_big_file_get_entry_data_by_index_2,
            hand_big_file_get_entry_data_by_index_2,
            36,
            &PATHS_BY_INDEX_2,
            &big_file_get_entry_data_by_index_2_setup,
        );
    }

    fn big_file_get_entry_data_by_index_setup(c: &mut Cpu, seed: u32) {
        by_index_setup(c, seed, 0x3e_2d60, 0x003e_2d60);
    }

    /// Indexed lookups add the base to the stored offset; misses return 0.
    #[test]
    fn big_file_get_entry_data_by_index_matches() {
        check_paths(
            gen_big_file_get_entry_data_by_index,
            hand_big_file_get_entry_data_by_index,
            36,
            &PATHS_BY_INDEX,
            &big_file_get_entry_data_by_index_setup,
        );
    }

    driven!(gen_big_file_get_entry_data, ee::s14::f_003e2df0__generated);

    driven!(gen_big_file_get_entry_name, ee::s14::f_003e2f70__generated);

    /// Found, other-case, missing and null names; the offset word.
    fn offset_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let _r = machine(c, seed, salt, 0);
        put_big(c, BIG, seed % 3);
        c.g[A0][0] = sx(BIG);
        c.g[A1][0] = lookup_name(c, seed / 3);
        c.pc = entry;
    }

    fn big_file_get_entry_offset_2_setup(c: &mut Cpu, seed: u32) {
        offset_setup(c, seed, 0x3e_2d30, 0x003e_2d30);
    }

    /// Same via the EAFile entry point.
    #[test]
    fn big_file_get_entry_offset_2_matches() {
        check_paths(
            gen_big_file_get_entry_offset_2,
            hand_big_file_get_entry_offset_2,
            48,
            &PATHS_OFFSET_2,
            &big_file_get_entry_offset_2_setup,
        );
    }

    driven!(hand_big_file_get_entry_offset, big_file_get_entry_offset);

    fn big_file_get_entry_offset_setup(c: &mut Cpu, seed: u32) {
        offset_setup(c, seed, 0x3e_2d00, 0x003e_2d00);
    }

    #[test]
    fn big_file_get_entry_offset_matches() {
        check_paths(
            gen_big_file_get_entry_offset,
            hand_big_file_get_entry_offset,
            48,
            &PATHS_OFFSET,
            &big_file_get_entry_offset_setup,
        );
    }

    /// Reads the footer version word through the footer helper.
    #[test]
    fn big_file_get_footer_version_matches() {
        check(
            gen_big_file_get_footer_version,
            hand_big_file_get_footer_version,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_2740, 0);
                let block = DATA + 0x400;
                stream_block(c, block);
                c.bus
                    .write32(block + 8, [0u32, 0x38, 0x100][seed as usize % 3]);
                c.g[A0][0] = block as u64;
                c.pc = 0x003e_2740;
            },
        );
    }

    // Arm totals (cycles of the generated body) each fixture must reach.

    const PATHS_BY_INDEX_2: [u64; 4] = [264, 217, 483, 227];

    const PATHS_BY_INDEX: [u64; 4] = [271, 224, 490, 234];

    const PATHS_OFFSET_2: [u64; 6] = [552, 505, 459, 545, 8, 222];

    const PATHS_OFFSET: [u64; 6] = [559, 512, 466, 552, 8, 229];

    driven!(
        gen_big_file_get_entry_data_2,
        ee::s14::f_003e2e20__generated
    );

    driven!(
        gen_big_file_get_entry_data_by_index,
        ee::s14::f_003e2d60__generated
    );

    driven!(
        gen_big_file_get_entry_data_by_index_2,
        ee::s14::f_003e2da8__generated
    );

    driven!(
        gen_big_file_get_entry_data_list,
        ee::s14::f_003e2e50__generated
    );

    driven!(
        gen_big_file_get_entry_name_2,
        ee::s14::f_003e2fc8__generated
    );

    driven!(
        gen_big_file_get_entry_offset,
        ee::s14::f_003e2d00__generated
    );

    driven!(
        gen_big_file_get_entry_offset_2,
        ee::s14::f_003e2d30__generated
    );

    driven!(
        gen_big_file_get_footer_version,
        ee::s14::f_003e2740__generated
    );

    driven!(
        hand_big_file_get_entry_data_by_index,
        big_file_get_entry_data_by_index
    );

    driven!(
        hand_big_file_get_entry_data_by_index_2,
        big_file_get_entry_data_by_index_2
    );

    driven!(
        hand_big_file_get_entry_offset_2,
        big_file_get_entry_offset_2
    );

    driven!(
        hand_big_file_get_footer_version,
        big_file_get_footer_version
    );

    driven!(gen_big_file_ctor_2, ee::s10::f_003168b0__generated);

    driven!(gen_big_file_dtor, ee::s10::f_003168e8__generated);

    driven!(gen_big_file_unmount, ee::s10::f_00316930__generated);

    driven!(gen_big_file_mount, ee::s10::f_00316978__generated);
}
