//! `src/fe/fememcard.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// cFEStateMemCard_UpdateCardScan.

// ---------------------------------------------------------------------------
// Memory card front end.

#[cfg(test)]
pub(crate) mod tests {

    // -----------------------------------------------------------------------
    // 0x186f40 cFEStateMemCard_IsScanDoneWithCard.

    // ----------------------------------------------------------- mem card
}
