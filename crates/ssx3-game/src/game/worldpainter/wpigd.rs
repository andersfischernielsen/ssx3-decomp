//! `src/worldpainter/wpigd.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// World-painter instance-data constructors.

// ---------------------------------------------------------------------------
// Weather.

pub(crate) mod weather_blend {}

pub(crate) mod sun_blend {}

pub(crate) mod screen_tint {}

// ---------------------------------------------------------------------------
// tWPIGD_Lighting_IsEqual (0x2bde30)

// ---------------------------------------------------------------------------
// World painter.

// ---------------------------------------------------------------------------
// tWPIGD_MusicTrigger_Blend (0x2bcc00)

// ---------------------------------------------------------------------------
// tWPIGD_Mix_Blend (0x2bccc8, seg_1BA100.cpp)

// ---------------------------------------------------------------------------
// tWPIGD_LightGlow_Blend (0x2bd068)

// ---------------------------------------------------------------------------
// tWPIGD_*_Blend (0x2bd2e8, 0x2bd518)

#[cfg(test)]
pub(crate) mod tests {

    // -- 0x002bd378 tWPIGD_Sun_Blend -----------------------------------------

    // ---- tWPIGD_Lighting_Blend (0x2bd5a8) ----

    // -- 0x002bd1b8 tWPIGD_ScreenTint_Blend -----------------------------------
}
