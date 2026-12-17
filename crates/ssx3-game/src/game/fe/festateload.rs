//! `src/fe/festateload.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the generated crate's readable aliases, which dispatch through
// their override slot exactly as the generated `jal`/`call_indirect` does).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const WSCRIPT_CACHE_SET_DATA: Callee = Callee {
        addr: 0x003a_cc50,
        f: ee::s13::tWScriptCache_SetData,
    };

    // Cross-shard calls the generator emitted as `call_indirect` (libc and
    // the frontend base states).
    pub const STRLEN_COPY: u32 = 0x0041_66f4;
    // strcpy (newlib)

    pub const EA_MEM_FREE: u32 = 0x0031_7e98;
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Forwards into another virtual method of `this`.

// ---------------------------------------------------------------------------
// Front-end state hooks.

// ---------------------------------------------------------------------------
// Helpers.

/// `a + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Widget actions.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    // ------------------------------------------------------------- front end

    /// Where test objects live (all within [`DATA`]).
    pub(crate) const OBJ: u32 = DATA;

    /// Zero `n` words from the object page, so no callee reads a stale value.
    pub(crate) fn clear(c: &mut Cpu, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    // -----------------------------------------------------------------------
    // 0x1867a8 cFEStateEventSelect_OnWidgetAction.
}
