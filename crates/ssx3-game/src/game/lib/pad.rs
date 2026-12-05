//! `src/lib/pad.cpp`: hand-written gamepad (`libpad_*`, `scePad*`) replacements.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {}

/// Direct-call target: sceSifCallRpc (0x00426d18).

/// Direct-call target: memset (0x00416210).

/// Direct-call target: scePrintf (0x00425c60).

/// Native resume of `sce_pad_get_slot_max` (converted from the `entries` body): any entry
/// other than 0x004006d8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]

/// Native resume of `sce_pad_info_mode` (converted from the `entries` body): any entry
/// other than 0x003fffa0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
#[cfg(test)]
pub(crate) mod tests {}
