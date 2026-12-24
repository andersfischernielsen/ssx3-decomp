//! `src/fe/festatetrophyroom.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Helpers.

// ---------------------------------------------------------------------------
// Front-end states and screens.

// ---------------------------------------------------------------------------
// `cFEStateRewardsRoom_OnWidgetAction` (0x001d4ea8).
//
// `int cFEStateRewardsRoom::OnWidgetAction(self, widget, action)`: route the
// rewards-room buttons.

// ---------------------------------------------------------------------------
// MemCardStateBase_Shutdown (0x00001d58b8).

// ---------------------------------------------------------------------------
// cFEStateRewardsRoom::OnWidgetCreated (0x1d4cd8, 460 bytes)
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A 32-bit word of test data.
    pub(crate) fn w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // ----------------------------------------------------- trophy room images

    // Fixture objects in DATA+0x200000 and up, clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return.

    // -----------------------------------------------------------------------
    // Kept tests for main's three save-flow drivers (`_r2`): the branch's
    // path-pin and unwind tests, pointed at main's bodies (all pass, so
    // main's ports match generated on these fixtures).

    // ---- cFEStateTrophyRoom_SetEventName ---------------------------------
}
