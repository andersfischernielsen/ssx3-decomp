//! `src/ai/aianimeventmap.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;
use ssx3_ee as ee;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Direct-call targets.

pub(crate) const EA_MEM_ALLOC_NAMED: Callee = Callee {
    addr: 0x0031_7d70,
    f: ee::s10::EA_MemAllocNamed,
};

pub(crate) const BUILTIN_DELETE: Callee = Callee {
    addr: 0x0031_7e50,
    f: ee::s10::__builtin_delete,
};

// ---------------------------------------------------------------------------
// AI animation event map.

pub(crate) mod pick_anim {}

#[cfg(test)]
pub(crate) mod tests {

    use ssx3_ee_rt::Cpu;

    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::Rng;

    /// The allocator mutex (`gp`-relative globals); marked as held by "this
    /// thread" (fake `GetThreadId` result 0x42) so the real allocator entry
    /// points take their fast path.
    pub(crate) const MEM_MUTEX: u32 = 0x0053_8b00;

    pub(crate) fn alloc_setup(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(MEM_MUTEX + 4, 0x42);
        c.bus.write32(LOG_RESULTS, 0x42);
        c.bus.write32(MEM_MUTEX + 8, r.next_u32() % 4);
    }
}
