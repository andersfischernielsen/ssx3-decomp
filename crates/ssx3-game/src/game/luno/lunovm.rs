//! `src/luno/lunovm.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Luno table and crowd manager.

// ---------------------------------------------------------------------------
// Luno / movie / memory card managers.

// ---------------------------------------------------------------------------
// Luno VM.

// ---------------------------------------------------------------------------
// Luno table.

// ---------------------------------------------------------------------------
// LunoVM_Call (0x2224b8)

// ---------------------------------------------------------------------------
// cLunoTable_Assign (0x225068, lunovm.cpp)

// ---------------------------------------------------------------------------
// cLunoTable_Write (0x2257e0)

// ---------------------------------------------------------------------------
// cLunoTable_dtor (0x00224df0)

// ---------------------------------------------------------------------------
// LunoVMRegister_WritePtr (0x224c00, lunovm.cpp)

// ---------------------------------------------------------------------------
// LunoVM_Execute (0x2227d0): the Luno bytecode interpreter.
//
// A `cLunoVar` is 12 bytes: `{word0, word1, type}`. Types: 0 nil, 1 int,
// 2 float, 3 id (unsigned), 4 counted table reference (word0 = table, its
// refcount at +8), 5 an 8-byte pair (a function `{code, index}`). The VM's
// register file is `*vm` (`m_Regs`, allocated with a 16-byte count header).
// An instruction word is `op | A << 8 | B << 16 | C << 24`; jumps keep
// their target in the top 16 bits.
//
// Frame (0x140): the temporary `cLunoVar` at sp+0 (operator results are
// built there, then copied and released), the for-loop sum at sp+0x20,
// spills at sp+0x30..0x6c, and the locals: sp+0x70 the code, +0x74 the ops,
// +0x78 the op count, +0x7c the argument array (`cLunoArg`, 16 bytes:
// `{index, cLunoVar}`), +0x80 the argument depth.

// ---------------------------------------------------------------------------
// Shared tails.

// ---------------------------------------------------------------------------
// Control flow.

// ---------------------------------------------------------------------------
// Comparisons and logic.

// ---------------------------------------------------------------------------
// Moves and loads.

// ---------------------------------------------------------------------------
// Arithmetic.

// ---------------------------------------------------------------------------
// Tables.

// ---------------------------------------------------------------------------
// Arguments and C calls.

// ---------------------------------------------------------------------------
// The numeric for loop.

// ---------------------------------------------------------------------------
// cLunoTable_Set (0x225338)

// ---------------------------------------------------------------------------
// cLunoTable_Alloc.

#[cfg(test)]
pub(crate) mod tests {
    use ssx3_ee_rt::Cpu;

    // ------------------------------------------------ luno / movie / cards

    // ------------------------------------------------------------------
    // Luno VM.

    // ------------------------------------------------------------------ luno

    // (fakes imported above)

    // -- 0x00225be8 LunoVMRegister_Write ---------------------------------------

    // ------------------------------------------------------------ cLunoTable_Write

    // ----------------------------------------------------------------------
    // cLunoTable_Set

    // ------------------------------------------------------- cLunoTable_Alloc

    /// A 32-bit word of test data.
    pub(crate) fn oc428_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }
}
