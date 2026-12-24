//! `src/ui/uiengine.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// UI font set

// ---------------------------------------------------------------------------
// UITextureSet_Find / UIIcon_SetTexture.

// ---------------------------------------------------------------------------
// UI objects.

// ---------------------------------------------------------------------------
// UI and streaming.

// ---------------------------------------------------------------------------
// Constructors.

// ---------------------------------------------------------------------------
// Lists and screens.

// ---------------------------------------------------------------------------
// Loops and worker threads.

// ---------------------------------------------------------------------------
// UI groups.

// ---------------------------------------------------------------------------
// `UIEngine_TextureSet_dtor` (0x00398078).
//
// `void UIEngine::TextureSet::~TextureSet(void* self, int flags)`: release
// every texture through the engine's virtual `textureRelease`, free the two
// arrays, and (flags & 1) delete the set itself.

// ---------------------------------------------------------------------------
// List box.

// ---------------------------------------------------------------------------
// UIIcon_Render (0x398a78)
// ---------------------------------------------------------------------------

/// The 3x3 base matrix the rotations start from (`D_004FF170`).
pub(crate) const UI_ICON_RENDER_BASE_MATRIX: u32 = 0x004f_f170;

// ---------------------------------------------------------------------------
// cUIGroup_Render (0x398868)

// ---------------------------------------------------------------------------
// UIListBox_Render (0x399f00)

// ---------------------------------------------------------------------------
// UIEngine_LoadTextures.

// ---------------------------------------------------------------------------
// UIListBox_ctor (0x399768)
