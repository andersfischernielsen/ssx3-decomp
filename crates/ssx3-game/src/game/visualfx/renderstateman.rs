//! `src/visualfx/renderstateman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

pub(crate) use crate::game::visualfx::boardtrailfx::gp;

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `cAirStreamerFX` fields.
pub(crate) mod air {}

// ---------------------------------------------------------------------------
// Air streamer wake ribbon.

/// `cAirStreamerFX` (a wake ribbon attached to a rider) fields.
pub(crate) mod air_streamer {}

/// `sRSMObj`: the object an `sRSMEntry` points at, and its vtable.
pub(crate) mod rsm_obj {}

// ---------------------------------------------------------------------------
// PS2VisualEffectsMan_ApplyWorldPainter (0x2f00a0).

/// `gp` globals the world-painter copy reads (`D_0050xxxx` and friends).
pub(crate) mod painter {}

/// Callees and fixed addresses.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Visual effects.

// ---------------------------------------------------------------------------
// World-painter irradiance names.

// the world pointer (D_004A28A8)

// ---------------------------------------------------------------------------
// World painter.

// ---------------------------------------------------------------------------
// WorldPainter virtual getters.

// ---------------------------------------------------------------------------
// WorldPainter_SetIrradianceOverride.

// ---------------------------------------------------------------------------
// Destructors / save methods.

pub(crate) mod painter_views {}

// ---------------------------------------------------------------------------
// WorldPainter_GetWeather28 (0x2ef0a0), GetWeather90 (0x2ee930),
// GetWeather10 (0x2ee4c0)

// ---------------------------------------------------------------------------
// WorldPainter_GetSurface08 (0x2ef038)

// ---------------------------------------------------------------------------
// WorldPainter_GetLightGlow30 (0x2eef18), WorldPainter_GetWeather80 (0x2ee8a0)

// ---------------------------------------------------------------------------
// PS2AIVisualEffectsMan_Render (0x2f04e0)

#[cfg(test)]
pub(crate) mod tests {

    // ---------------------------------------------------------- world painter

    // ------------------------------------------------------------- fog getters

    // ---------------------------------------------- tint / screen-fill getters

    // -----------------------------------------------------------------------
    // WorldPainter_SetIrradianceOverride.

    // table_getter_setup is defined in this module

    // (fakes imported above)

    // ---------- PS2VisualEffectsMan_ctor ----------

    // ----- PS2VisualEffectsMan_dtor -------------------------------------
}
