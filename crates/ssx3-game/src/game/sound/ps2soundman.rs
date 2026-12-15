//! `src/sound/ps2soundman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).









use ssx3_ee_rt::funcs::GuestFn;


/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    
    
    
];

/// Direct calls through the generated function (which dispatches into the
/// replacement when one is installed).
pub(crate) mod callee {}



#[cfg(test)]
pub(crate) mod tests {













}

// ---------------------------------------------------------------------------
// SndPlayParams_SetRadiusVanish (0x2a9988)





