//! `src/object/effectlink.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Modifier lists.

// ---------------------------------------------------------------------------
// ParticleModifier_Update.

// ---------------------------------------------------------------------------
// ParticleModifier_Render.

// ---------------------------------------------------------------------------
// Effects / modifiers.

// ---------------------------------------------------------------------------
// Flex bridges.

pub(crate) mod particle_mod {}

// ---------------------------------------------------------------------------
// DynamicParticleModifier_Render (0x346070)

// ---------------------------------------------------------------------------
// DynamicParticleModifier_TransformPoints (0x345ef8)

// -------------------------------------------------------- HaloModifier_Render

// ---------------------------------------------------------------------------
// ParticleModifier_Save (0x345bf0).

// ---------------------------------------------------------------------------
// ParticleModifier_BaseSave.

pub(crate) mod particle_modifier_ctor_callee {}

// ---------------------------------------------------------------------------
// DynamicParticleModifier_ctor (0x345c90).

// ---------------------------------------------------------------------------
// HaloModifier_ctor (0x346120).

// ---------------------------------------------------------------------------
// ModifierList_PushBack (0x345720).

// gp-relative graphics manager and its world pointer.

// Callees, as the generated bodies reach them.
