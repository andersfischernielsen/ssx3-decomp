//! `src/fe/ovstatemission.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).


use ssx3_ee_rt::funcs::GuestFn;


/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// FE state machine: multiplayer circuit screen creation.

#[cfg(test)]
pub(crate) mod tests {



    // --------------------------------------------------------------- sound

    // ------------------------------------------------------ front-end state

    // --------------------------------------------------------------- FE states
}
