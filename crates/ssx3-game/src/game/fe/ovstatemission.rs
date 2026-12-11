//! `src/fe/ovstatemission.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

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
    use super::*;

    pub(crate) fn str_hash(c: &mut Cpu, addr: u32) -> u64 {
        const RET: u32 = 0x0012_3450;
        c.g[A0][0] = sx(addr);
        c.g[RA][0] = RET as u64;
        c.pc = 0x0031_7670;
        ssx3_ee_rt::funcs::call_indirect(c, 0x0031_7670);
        assert_eq!(c.pc, RET, "StrHash did not return");
        c.g[V0][0]
    }

    // --------------------------------------------------------------- sound

    // ------------------------------------------------------ front-end state

    // --------------------------------------------------------------- FE states
}
