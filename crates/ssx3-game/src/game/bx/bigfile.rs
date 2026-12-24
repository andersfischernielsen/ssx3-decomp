//! `src/bx/bigfile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// BigFile_GetHeaderSize (0x3e2580)

// ---------------------------------------------------------------------------
// BigFile_GetFooter (0x3e2610)

pub(crate) mod callee {}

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

    use crate::difftest::events::driven;

    // -- 0x003e2580 BigFile_GetHeaderSize ------------------------------------

    // -- 0x003e2610 BigFile_GetFooter ----------------------------------------

    driven!(gen_big_file_find_entry, ee::s14::f_003e2ce0__generated);

    driven!(gen_big_file_get_entry_count, ee::s14::f_003e2ee0__generated);

    driven!(gen_big_file_get_entry_data, ee::s14::f_003e2df0__generated);

    driven!(gen_big_file_get_entry_name, ee::s14::f_003e2f70__generated);

    // Arm totals (cycles of the generated body) each fixture must reach.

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

    driven!(gen_big_file_ctor_2, ee::s10::f_003168b0__generated);

    driven!(gen_big_file_dtor, ee::s10::f_003168e8__generated);

    driven!(gen_big_file_unmount, ee::s10::f_00316930__generated);

    driven!(gen_big_file_mount, ee::s10::f_00316978__generated);
}
