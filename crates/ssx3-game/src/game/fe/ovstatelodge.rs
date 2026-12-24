//! `src/fe/ovstatelodge.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// `cFEStatePeakRoom_OnWidgetNotify` (0x001d3e08).
//
// `int cFEStatePeakRoom::OnWidgetNotify(cFEState* self, UIWidget* item,
//  int key, int id)`: keys 8 and 9 report "handled with 0x100"; key 6 routes
// the selection into the lodge screen and reports 0x10/0x101 by whether the
// comparison succeeded; everything else reports 0x101.

// ---------------------------------------------------------------------------
// cFEStatePeakRoom::OnWidgetAction (0x1d3c80, 388 bytes)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStatePeakRoom::UpdateHelpText (0x1d3ec8, 184 bytes)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateTrophyRoom (0x1d4268 .. 0x1d4a20)
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {}
