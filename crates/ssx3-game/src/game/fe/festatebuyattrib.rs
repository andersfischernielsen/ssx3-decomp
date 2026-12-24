//! `src/fe/festatebuyattrib.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (same-shard direct calls; cross-shard ones stay `call_ptr`s).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI widget event handlers.

// ---------------------------------------------------------------------------
// `cFEStateBuyAttrib_OnWidgetCreated` (0x001f4910).
//
// `int cFEStateBuyAttrib::OnWidgetCreated(self, UIWidget* w)`: install the
// created widget into the state's slots by its id.

// ---------------------------------------------------------------------------
// Buy attributes screen.

// Format strings and callees of the buy-attrib screens (the generated bodies'
// addresses): sprintf 0x417828, StrHash 0x317670, UIScreen_FindObject 0x39d860,
// UIText_SetAsciiString 0x3a0c50, int to string 0x198af0.

// Offsets of the 0x54-byte riders-best record copied to `sp + 0x70`.
