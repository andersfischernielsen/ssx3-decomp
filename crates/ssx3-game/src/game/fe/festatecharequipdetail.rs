//! `src/fe/festatecharequipdetail.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Other constructors that clear their object.

// ---------------------------------------------------------------------------
// Bolt file cache and rider previews.

// ---------------------------------------------------------------------------
// Front-end screens.

// ---------------------------------------------------------------------------
// Character-equip item flags and bolt index nodes.

// ---------------------------------------------------------------------------
// cFEStateCharEquip_CategoryAllFlagged (0x000019b098).

// ---------------------------------------------------------------------------
// Rider/item preview: camera, stick input, item preview request (tick rate).

/// Fields of `cFEStateCharEquip` used by the preview.
mod equip_preview {}

pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Bolt file stream (front-end file manager).

// ---------------------------------------------------------------------------
// Front-end module: rider previews.

// ---------------------------------------------------------------------------
// Bolt file index manager.

// ---------------------------------------------------------------------------
// Riders, cameras, memory cards.

// ---------------------------------------------------------------------------
// FE lists.

// ---------------------------------------------------------------------------
// `BoltFile_CacheShutdown` (0x0019cf40).
//
// `void BoltFile_CacheShutdown(BoltFile* self)`: free every cached slot of
// every bolt file and drop the cache.

// ---------------------------------------------------------------------------
// Character-equip screen.

// ---------------------------------------------------------------------------
// Bolt cache.

// ---------------------------------------------------------------------------
// BoltFileIndexManager_FindNode (0x19c938)

// ---------------------------------------------------------------------------
// BoltFile_CacheUpdate (0x19d250)

// ---------------------------------------------------------------------------
// BoltFile_FreeSlot (0x19d4b8)

// Field offsets of the char-equip state (the `this` of these functions).

// ------------------------------------- cFEStateCharEquip_OnWidgetNotify

/// The jump table of the widget kinds (0..9) in the game image.
#[allow(dead_code)]
pub(crate) const OC1132_NOTIFY_TABLE: u32 = 0x0046_08b0;
