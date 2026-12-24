//! `src/object/movenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// AvaSplineModifier.

// ---------------------------------------------------------------------------
// AvaSplineModifier.

// ---------------------------------------------------------------------------
// Modifier objects.

// ---------------------------------------------------------------------------
// Objects.

// ---------------------------------------------------------------------------
// Move nodes.

// ---------------------------------------------------------------------------
// Particle_Update.

// ---------------------------------------------------------------------------
// Modifier nodes.

// ---------------------------------------------------------------------------
// ModObj_v23.

// ---------------------------------------------------------------------------
// Move-node modifiers (object/movenode.cpp).

// ---------------------------------------------------------------------------
// Object modifiers (movenode.cpp).

// ---------------------------------------------------------------------------
// Parent (transform) modifiers and particle sections.

// ---------------------------------------------------------------------------
// `MultiParticleMan_Load` (0x357d28): clear the manager, then for four stream
// entries read a `(delta, fn)` pair; when the entry reports "present",
// allocate and construct the particle there, otherwise store null.

// ---------------------------------------------------------------------------
// Modifier objects.

pub(crate) mod mod_obj {}

// --------------------------------------------------- MultiParticleMan_EmitAll

// ---------------------------------------------------------------- ModObj_v25

// ---------------------------------------------------------------------------
// MultiParticleMan_Update (0x357bf8)

// ---------------------------------------------------------------------------
// ModObj_v38 (0x356a28)

// ---------------------------------------------------------------------------
// Object_Save

// ---------------------------------------------------------------------------
// ModObj_v49 (0x3567e0)

pub(crate) mod object_f {}

// ---------------------------------------------------------------------------
// Particle_Save (0x3579a8)

// ---------------------------------------------------------------------------
// ModObj_dtor (0x3553c0)

pub(crate) mod take_over_callee {}

// ---------------------------------------------------------------------------
// ModObj_SetUVScrollModifier (0x355550)

// ---------------------------------------------------------------------------
// ModObj_AddUVScrollModifier (0x355b90)

// ---------------------------------------------------------------------------
// MultiParticle_Save (0x358380)

// ---------------------------------------------------------------------------
// MultiParticleMan_Save (0x357ca8)

// ---------------------------------------------------------------------------
// PositionModifier_Save (0x357000)

// ---------------------------------------------------------------------------
// ModObj_LinkParticleModifier (0x355658)

// ---------------------------------------------------------------------------
// 0x003578a8 Particle_ctor_2

// ---------------------------------------------------------------------------
// ModObj_AddParticleModifier (0x355cb0)

// ---------------------------------------------------------------------------
// ModObj_AddDynamicParticleModifier (0x355d10)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x003554b0 ModObj_SetTransformModifier

// ---------------------------------------------------------------------------
// ModObj_v48 (0x356780)

/// The move node's modifier block pointer (`self+0x1c`).
pub const MODOBJ_V48_BLOCK: u32 = 0x1c;

/// The move node's instance node (bound box source, `self+0x18`).
pub const MODOBJ_V48_INSTANCE: u32 = 0x18;

/// `WorldObj_GetBoundBox` (0x350570).
pub const WORLD_OBJ_GET_BOUND_BOX: Callee = Callee {
    addr: 0x0035_0570,
    f: ee::s11::WorldObj_GetBoundBox,
};

/// `ModifierBlock_SetTransformBounds` (0x352bc0).
pub const MODIFIER_BLOCK_SET_TRANSFORM_BOUNDS: Callee = Callee {
    addr: 0x0035_2bc0,
    f: ee::s11::ModifierBlock_SetTransformBounds,
};

/// `ModifierBlock_SetTransformRadius` (0x352c38).
pub const MODIFIER_BLOCK_SET_TRANSFORM_RADIUS: Callee = Callee {
    addr: 0x0035_2c38,
    f: ee::s11::ModifierBlock_SetTransformRadius,
};

// ------------------------------------------------- ModObj_AddRailModifier

// ------------------------------------------------- ModObj_AddHaloModifier

// ---------------------------------------------------------------------------
// ParentModifier_UpdateTransform (0x357108)

// ---------------------------------------------------------------------------
// ModObj_v05 (0x356608)

// ---------------------------------------------------------------------------
// MagnetModifier_v21 (0x357538)

// Ported but not registered (no bounded differential fixture; see each doc):
// 0x00325f48 InputPreproc_Run (input_preproc_run), 0x002355c0
// GameStateReset_Enter (game_state_reset_enter), 0x00233048
// cGameLoadScreen_LoadPictures (c_game_load_screen_load_pictures), 0x0022d6c8
// SectionMan_OnEventTrigger (section_man_on_event_trigger), 0x00226900
// SSXApp_Init (ssx_app_init).
