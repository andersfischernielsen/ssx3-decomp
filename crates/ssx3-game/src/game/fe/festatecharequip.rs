//! `src/fe/festatecharequip.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// `FEModule_BaseDtor` (0x1957d0): the front-end module base destructor:
// release the async file, the world graphics manager, the rider previews, the
// bolt cache and the FX loader, install the base vtables and free the module
// when `flags & 1`.

#[cfg(test)]
pub(crate) mod tests {}
