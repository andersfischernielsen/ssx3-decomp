//! `src/visualfx/attachedemitterfx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// AttachedEmitterFX_Update.

/// `AttachedEmitterFX` fields.
pub(crate) mod attached {}

/// `DynamicEmitter` fields the update reads: attachment point, "always
/// on", noise phase, descriptor.
pub(crate) mod emitter {}

pub(crate) mod attached_callee {}

// ---------------------------------------------------------------------------
// Attached emitter FX.

// ---------------------------------------------------------------------------
// AttachedEmitterFX type data / constructors.

// ---------------------------------------------------------------------------
// AttachedEmitterFX destructor.

pub(crate) mod attached_fx {}

#[cfg(test)]
pub(crate) mod tests {}
