//! `src/fe/festateload.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the generated crate's readable aliases, which dispatch through
// their override slot exactly as the generated `jal`/`call_indirect` does).

pub(crate) mod callee {

    // Cross-shard calls the generator emitted as `call_indirect` (libc and
    // the frontend base states).

    // strcpy (newlib)
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Forwards into another virtual method of `this`.

// ---------------------------------------------------------------------------
// Front-end state hooks.

// ---------------------------------------------------------------------------
// Helpers.

// ---------------------------------------------------------------------------
// Widget actions.

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------- front end

    // -----------------------------------------------------------------------
    // 0x1867a8 cFEStateEventSelect_OnWidgetAction.
}
