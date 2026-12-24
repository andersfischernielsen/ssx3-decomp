//! `src/object/deadfadenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Intra-shard callees the generator called directly (its `jal` aliases).

pub(crate) mod callee {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Derived-class constructors: base constructor, then the class vtable.

// ---------------------------------------------------------------------------
// Hide_Save (0x350f40).

// ---------------------------------------------------------------------------
// RestoreNode_Save (0x351010).

// ---------------------------------------------------------------------------
// RestoreNode_ctor (0x350f60)

// Callees (direct calls go through the readable alias, which dispatches
// through the callee's override slot).

// ---------------------------------------------------------------------------
// DeadFade_Render (0x350cb8)
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {

    // ---------------------------------------------- node constructors

    // -- RestoreNode_ctor -------------------------------------------------
}
