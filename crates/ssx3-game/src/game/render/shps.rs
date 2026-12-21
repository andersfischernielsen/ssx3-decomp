//! `src/render/shps.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {

    use ssx3_ee as ee;

    use crate::difftest::events::driven;

    driven!(gen_shps_find_entry_by_name, ee::s13::f_003b3900__generated);
}
