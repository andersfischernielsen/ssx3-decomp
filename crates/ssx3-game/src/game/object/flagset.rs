//! `src/object/flagset.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (address + the generated shard function, which dispatches through
// its override slot). Entries for calls that the generator emitted as
// `call_indirect` are kept for reference next to the `call_ptr` sites.

#[allow(dead_code)]
pub(crate) mod callee {}

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {}

/// `sAmCtx` (`D_004A289C`) used by `Rider_RenderModel`, and the world
/// pointer (`gp-0x848`) whose `+0x84 -> +0x84 -> +0x14` is the active rider.
#[allow(dead_code)]
pub(crate) mod globals {}

/// `cFlagManager` fields.
pub(crate) mod flag_manager {}

// ---------------------------------------------------------------------------
// Fence.

// ---------------------------------------------------------------------------
// Anim object node intersection matrix.

// ---------------------------------------------------------------------------
// Animation object: bone matrices.

// ---------------------------------------------------------------------------
// cFlagManager_GroupRender (0x34b9b0).

// ---------------------------------------------------------------------------
// Fences and riders.

// ---------------------------------------------------------------------------
// Flag manager.

// ---------------------------------------------------------------------------
// Fences.

// ---------------------------------------------------------------------------
// `cFlagManager_GroupLoad` (0x34c378): let the stream create the group's mesh
// data, fill each group item from the stream, then build the mesh for the
// first item.

// ---------------------------------------------------------------------------
// 0x0034d778 Fence_Render
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFlagManager_GroupComputeVerts (0x0034bca0)

// byte; with +1 also a u16 "animated" test

// byte: 1 = flip the columns

// byte: freeze the first row

// ---------------------------------------------------- cFlagManager_Update

// ---------------------------------------------------------------------------
// cFlagManager_Render (flagset.cpp).

// ---------------------------------------------------------------------------
// cFlagManager_GroupSave (0x34c2e0).

// ---------------------------------------------------------------------------
// AnimObject_BaseDtor (0x34dba8).

// ---------------------------------------------------------------------------
// AnimObject_BaseCtor (0x34d9b0)

// ---------------------------------------------------------------------------
// cFlagManager_GroupFreeMesh (0x34b7b8)

/// The flag manager pointer (`gp+0x2a90`).
pub const FLAG_MANAGER_GLOBAL: u32 = 0x2a90;

/// The group's mesh handle (`self+0x60`).
pub const FLAG_MANAGER_GROUP_MESH: u32 = 0x60;

/// The group's memory block (`self+0x74`).
pub const FLAG_MANAGER_GROUP_MEM: u32 = 0x74;

/// `EA_MemFree` (0x317e98).
pub const FLAG_MANAGER_MEM_FREE: u32 = 0x0031_7e98;
