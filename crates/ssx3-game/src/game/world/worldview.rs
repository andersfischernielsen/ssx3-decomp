//! `src/world/worldview.cpp`: hand-written replacements (moved from the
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

// ---------------------------------------------------------------------------
// World streamer.

/// Streamer view records: 0x50 bytes each at `wc + 0x250`.
pub(crate) mod view {}

/// Streamer tree node fields.
pub(crate) mod node {}

// ---------------------------------------------------------------------------
// World cache streamer sections.

// ---------------------------------------------------------------------------
// cPS2ChunkResolve: the per-kind hash lookups.

// ---------------------------------------------------------------------------
// `cPS2ChunkResolve_v13` (0x3ac2a8): resolve a chunk instance through the
// two-level lookup tables, write the resolved pointers/flags into the
// instance and relocate its DMA chain. Returns 0 when the id has no
// resource, 1 when it does.

// ---------------------------------------------------------------------------
// Chunk resolver.

// ---------------------------------------------------------------------------
// cPS2ChunkResolve_v15 (0x00003aa608).

// ---------------------------------------------------------------------------
// cPS2ChunkResolve_v06 (0x00003aa438).

// ---------------------------------------------------------------------------
// cWorldCache_PointBoxDistance (0x3a9e50, worldview.cpp)

pub(crate) mod ccr_release {

    // gp - 0x84c
    // gp - 0x848
}

// ---------------------------------------------------------------------------
// cPS2ChunkResolve_Resolve (0x3aae68)

// message 2

// message 0

// message 3

// message 4

// message 5

// message 8

// message 12

// message 7

// message 6

// SpatialKey_FromAABB

// SpatialHash_Insert

// SSXAudioSystem_GetGameModule

// cWorldSound_OnSectionLoaded

// CameraTriggerMan_ReloadIf_Global

// cWorldPainterMan_SetFileData

// GameModule_CreateSectionScriptTable

// ScriptEngine_SetLocatorTable

// SSXAudioSystem_GetInstance

// SSXAudioSystem_LoadMemoryBank

// cBE_getBE

// BELibrary_GetInterface

// BEMissionInt_EmptyStub_47d8

// RaceProgress_SetPathData

// OcclusionMan_AddOccluder

// AI_SetTrackPathsBuffer

// EA_MemFree

// Avalanche_SetHistoryData

// ---------------------------------------------------------------------------
// cPS2ChunkResolve_PatchInstanceDmaChain (0x3ac508)

// ---------------------------------------------------------------------------
// cPS2ChunkResolve_PatchDmaChain (0x3ac048)

// --------------------------------------------------- cPS2ChunkResolve_v19

// ---------------------------------------------------------------------------
// cPS2ChunkResolve: relocating mesh DMA lists.
