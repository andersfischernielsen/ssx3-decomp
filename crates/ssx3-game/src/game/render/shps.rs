//! `src/render/shps.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use crate::call::guest;
use crate::call::Frame;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x003b_39b8, shps_find, "SHPS_Find")];

pub(crate) mod callee {

    pub(crate) use crate::game::world::wscriptcache::callee::SHPS_FIND_ENTRY_BY_NAME;
}

/// A shape sheet: the entry count at +8, then 8-byte entries from +0x10
/// (a 4-character name, then the image's offset from the sheet).
#[cfg(test)]
pub(crate) const SHPS_COUNT: u32 = 0x8;

#[cfg(test)]
pub(crate) const SHPS_ENTRIES: u32 = 0x10;

#[cfg(test)]
pub(crate) const SHPS_ENTRY_OFFSET: u32 = 0x4;

#[cfg(test)]
pub(crate) const SHPS_ENTRY_SIZE: u32 = 0x8;

/// `SHPHeader* SHPS_Find(SHPSheet* sheet, const char* name)` (0x3b39b8):
/// `SHPS_FindEntryByName`.
pub fn shps_find(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        callee::SHPS_FIND_ENTRY_BY_NAME.call(c, 0x003b_39c8)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use ssx3_ee as ee;

    use crate::difftest::check_paths;

    pub(crate) use crate::game::world::wscriptcache::tests::shp_unwind_seed;
    pub(crate) use crate::game::world::wscriptcache::tests::shp_unwind_setup;

    pub(crate) use crate::game::world::wscriptcache::tests::shps_find_call;

    /// `SHPS_FindEntryByName` plus 7: no entries 28; one "p" entry 61 / 62;
    /// one without a long name 85 / 86.
    #[test]
    fn shps_find_matches() {
        check_paths(
            ee::s13::f_003b39b8__generated,
            shps_find,
            302,
            &[28, 61, 62, 85, 86],
            &|c, seed| {
                // Seeds 300, 301: one entry without a long name, unwinding
                // at SHPS_GetEntryName, then at strcmp.
                let (seed, unwind) = shp_unwind_seed(seed, 300, &[5]);
                shps_find_call(c, seed, 0x003b_39b8);
                if let Some(k) = unwind {
                    shp_unwind_setup(c, k);
                }
            },
        );
    }

    use crate::difftest::events::driven;

    driven!(gen_shps_find_entry_by_name, ee::s13::f_003b3900__generated);
}
