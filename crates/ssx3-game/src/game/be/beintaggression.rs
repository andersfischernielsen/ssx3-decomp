//! `src/be/beintaggression.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// The aggression state machine of `BEAggressionInt_DecayAll`: given the
/// state `st` (v[0]), the level `lvl` (points / 5) and the points `pts` of one
/// aggression slot, returns `(cycles of the compiled compare chain, st, lvl,
/// pts)`. State 0 caps the level at 2 (10 points), 1 sends level >= 4 to state 3
/// (level 2, 10 points), 2 raises level 0 to 1 and caps level >= 4 at 3 (15
/// points), 3 turns level 0 into state 1 (level 3, 15 points) and caps level >= 5
/// at 4 (20 points); other states stay as they are. The cycle counts are the
/// generated block charges of the compiled if-chain.
#[cfg(test)]
pub(crate) fn be_aggression_step(st: i64, lvl: i64, pts: u64) -> (u64, i64, i64, u64) {
    match st {
        1 if lvl >= 4 => (11, 3, 2, 10),
        1 => (7, st, lvl, pts),
        0 if lvl < 3 => (10, st, lvl, pts),
        0 => (15, st, 2, 10),
        2 if lvl <= 0 => (13, st, 1, pts),
        2 if lvl < 4 => (12, st, lvl, pts),
        2 => (17, st, 3, 15),
        3 if lvl == 0 => (17, 1, 3, 15),
        3 if lvl < 5 => (14, st, lvl, pts),
        3 => (17, st, 4, 20),
        _ if st < 0 => (9, st, lvl, pts),
        _ => (11, st, lvl, pts),
    }
}

#[cfg(test)]
pub(crate) mod tests {}
