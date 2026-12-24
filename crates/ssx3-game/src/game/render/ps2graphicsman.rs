//! `src/render/ps2graphicsman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Texture manager.

// ---------------------------------------------------------------------------
// Texture manager

// ---------------------------------------------------------------------------
// PS2 graphics manager

// ---------------------------------------------------------------------------
// Textures and VRAM.

pub(crate) mod tex_load_info {}

pub(crate) mod tex_load_man {}

// ---------------------------------------------------------------------------
// TexMan_DestroyNBTexInfoArray (0x367230)

#[cfg(test)]
pub(crate) mod tests {

    use ssx3_ee as ee;

    // ------------------------------------------------------ destructors

    // -------------------------------------------------------------- allocators

    use crate::difftest::events::driven;

    driven!(gen_destroy_btexinfo, ee::s12::f_00367310__generated);
}
