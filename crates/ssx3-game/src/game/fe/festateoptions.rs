//! `src/fe/festateoptions.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// cFEState constructors.

// ---------------------------------------------------------------------------
// Front-end state constructors.

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// Front-end option screens (fe/feoptions.cpp).

// ---------------------------------------------------------------------------
// Script engine teardown.

// ---------------------------------------------------------------------------
// `cFEStateOptionsController_Update` (0x18d058): update the screen, then tick
// down the two vibration timers; an expired timer clears its bit and tells
// the controller to stop vibrating that motor. The returned bits select the
// motors.

// ---------------------------------------------------------------------------
// Screen-object helpers.
//
// The front-end states look widgets up by hashed name and then call a method
// on the found object through its vtable (`lh vt+0x48` delta, `lw vt+0x4c`
// function).

// ---------------------------------------------------------------------------
// cFEStateOptionsDeviceSelect_v37 / cFEStateProfileLoad_v37.

// The bodies below keep the generated block structure (labelled blocks and the
// struct-copy loops, whose unaligned halves are never taken at the fixed
// config address 0x535610).
