//! `src/fe/ovtemplatepausemenu.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Memory helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Pause-menu template initialisers (five modes, same shape).

// ---------------------------------------------------------------------------
// Pause menu.

#[cfg(test)]
pub(crate) mod tests {

    // -------------------------------------------------------- pause-menu modes

    // ----------------------------------------------------------- pause menu

    // -- 0x001f8168 OVScreenPauseFreeride_Init -------------------------------

    // -- 0x001f8948 OVScreenPauseFreeride_OnWidgetAction ---------------------
}
