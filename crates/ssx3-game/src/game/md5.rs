//! `src/md5.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    driven!(upd_gen, ee::s10::f_0031d3a8__generated);

    driven!(muf_gen, ee::s10::f_0031d4d0__generated);

    use crate::difftest::events::driven;

    driven!(fin_carry_gen, ee::s10::f_0031d4d0__generated);

    driven!(fin_edge2_gen, ee::s10::f_0031d4d0__generated);
}
