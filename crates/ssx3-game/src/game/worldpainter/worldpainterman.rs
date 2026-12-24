//! `src/worldpainter/worldpainterman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// World painter files.

pub(crate) mod rctx {}

// ---------------------------------------------------------------------------
// cWorldPainterMan_DebugDrawCurrent (0x2bb6e0)

// ---------------------------------------------------------------------------
// cWorldPainterMan_DebugDraw (0x2bb6b8)

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------ cWorldPainterMan_DebugDraw

    // cWorldPainterMan_AllocFiles: callees WPFile_dtor, WPFile_ctor, operator new, free.

    // cWorldPainterMan_SetFileData: callee WPFile_SetData.

    // cWorldPainterMan_dtor's callees: WPFile_dtor, the free and the delete.

    // cWorldPainterMan_Update's callee WPFile_PollLoad (the poll is faked).

    // cWorldPainterMan_LoadFile's callee WPFile_BeginLoad (faked).
}
