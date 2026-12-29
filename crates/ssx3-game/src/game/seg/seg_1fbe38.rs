//! `src/seg/seg_1fbe38.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// WorldObjFactory_DeadNode (0x2fc2c0)

// ---------------------------------------------------------------------------
// 0x002fae38 WorldObjFactory_AttachModifier

// ---------------------------------------------------------------------------
// WorldObjFactory_Hide (0x2ffb50)

// ---------------------------------------------------------------------------
// WScriptFn_ObjectExists (0x303130)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x003061b0 WScriptFn_GetProgressFlagBit

// ---------------------------------------------------------------------------
// 0x003012f0 WScriptFn_MissionCommand

// ---------------------------------------------------------------------------
// 0x002fcff0 WorldObjFactory_MeshAnim

// ---------------------------------------------------------------------------
// World object factory.

// ---------------------------------------------------------------------------
// WScriptFn_AddHaloModifier (0x3057c0)

// ---------------------------------------------------------------------------
// WScriptFn_AddRailModifier (0x2ff1c8)

// ---------------------------------------------------------------------------
// WorldObjFactory_ParticleNode (0x2fd420, worldobjfactory.cpp)

// ---------------------------------------------------------------------------
// WScriptFn_GetObjectSlot30 (0x301680)

// ---------------------------------------------------------------------------
// WScriptFn_CreateFlag (0x002fc9c8)

// ---------------------------------------------------------------------------
// Small register-relative accessors (`lw off(reg)` and friends). They read the
// base register themselves, so the call never borrows `c` twice.

// ---------------------------------------------------------------------------
// WScriptFn_EventTypeMatches (0x303df8)

// ---------------------------------------------------------------------------
// WScriptFn_MultiParticleControl (0x306cb0) and WScriptFn_AddMagnetModifier
// (0x305478): the same world-script argument decoding.

// ---------------------------------------------------------------------------
// Shared pieces of the WScriptFn_* argument decoders.

// ---------------------------------------------------------------------------
// WScriptFn_RandRange.

// ---------------------------------------------------------------------------
// WScriptFn_StopObjectLoop.

// ---------------------------------------------------------------------------
// WScriptFn_AddParentModifierRev.

// ---------------------------------------------------------------------------
// Shared tail of the two factories below (same shape as the counter-style
// factories, but each has its own constants and constructor call).

// ---------------------------------------------------------------------------
// 0x002fc5d8 WorldObjFactory_DeadFade

// ---------------------------------------------------------------------------
// 0x002fcdc8 WorldObjFactory_FlexBridge
