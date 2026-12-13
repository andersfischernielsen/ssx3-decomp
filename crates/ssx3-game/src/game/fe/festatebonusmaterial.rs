//! `src/fe/festatebonusmaterial.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;


/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Video player.


/// `UIState_dtor` (0x39e390), reached through the function table.
pub(crate) const FE_UI_STATE_DTOR: u32 = 0x0039_e390;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;



    // -------------------------------------------------------- video player



    /// A UI-state constructor or destructor: the base helpers are real ports
    /// (`UIState_ctor`, `UIState_dtor`), so the plain machine is enough.
    pub(crate) fn ui_state_case(generated: GuestFn, hand: GuestFn, entry: u32) {
        check(generated, hand, 200, &|c, seed| {
            machine(c, seed, entry as u64, 0);
            c.g[A0][0] = (DATA + 0x2000) as u64;
            c.pc = entry;
        });
    }

    /// `leaf` returning 0 (a real function with no callees).
    pub(crate) const OC851_ZERO_LEAF: u32 = 0x0014_06c0;
}
