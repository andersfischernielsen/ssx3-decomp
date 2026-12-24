//! `src/bx/appman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------- app / exec man

// ---------------------------------------------------------------------------
// App and strings (s10).

// ------------------------------------------------ PS2ExecMan_InvokeCallback

// ---------------------------------------------------------------------------
// 0x00317328 App_InvokeExecCallback

// ---------------------------------------------------------------------------
// App_VSyncCallback (0x317500, appman.cpp)

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------------
    // App and strings.

    // ------------------------------------------------ PS2ExecMan_InvokeCallback

    // -- 0x00317328 App_InvokeExecCallback -------------------------------------
}
