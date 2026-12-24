//! `src/seg/seg_156860.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `cCommSystem` fields, its connection states and the DirtySock `NetConn`
/// calls it makes. The game's names for these are unknown.
mod comm_system {}

pub(crate) mod callee {}
