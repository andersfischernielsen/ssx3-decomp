//! `src/fe/fememcardcallbacks.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (generated shard functions, reached through their override slots).

pub(crate) mod callee {}

pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Memory-card and front-end overlay states.

// ---------------------------------------------------------------------------
// The ports.

// ---------------------------------------------------------------------------
// `MemCardStateBase_SyncMenuSelection` (0x1d9258): look up the memory-card
// menu by name hash, choose the selected item (first selectable when there is
// no current item or it is disabled), apply it, and remember its index.

// ---------------------------------------------------------------------------
// Memory card / load screens.

// ---------------------------------------------------------------------------
// MemCardUI_TryNextSlot (0x00001d8160).

// ---------------------------------------------------------------------------
// The memory-card front end the callbacks drive.
//
// The card manager calls these when an operation finishes (`cFEMemCard_callback*`
// in the reference). Each one finds the active memory-card state through
// `gp - 0x10c8`, looks its texts up in the application's text database by the
// `StrHash` of a text id, and shows them through the state's virtual methods:
// the message popup (a `cFEPopupConfirm`) and its option texts.

// Text ids (the format strings take the card's or the slot's name).

// Message ids the callbacks store at [`MEMCARD_FE_MESSAGE`].

// cFEPopupConfirm: the option list at `+0xbc` (its count there, the first
// option's flag at `+0xbc + 0`, the selected option at `+0xbc + 0x98`), the
// option count at `+0xbf8`, the message text at `+0x360` and the three
// options' texts at `+0x9a0`, `+0xa68` and `+0xb30`; `+0x40` is its live UI
// object (a rebuild is due when set).

// ---------------------------------------------------------------------------
// The steps the callbacks are made of. None charges cycles: the callers charge
// them where the original does. Registers a step leaves are the original's;
// where the callbacks load a value into different scratch registers that are
// overwritten before anything reads them, the step uses one form.

// ---------------------------------------------------------------------------
// Replies to finished card operations.

// ---------------------------------------------------------------------------
// MemCardStateBase_Update

// ---------------------------------------------------------------------------
