//! `src/fe/festatebonusmaterial.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Video player.

/// The front-end widget-notify results.
pub(crate) const WIDGET_IGNORED: u64 = 0x101;

pub(crate) const WIDGET_ACTIVATED: u64 = 0x100;

/// The two-key widget predicates (0x1F3CC8, 0x1F43D8, 0x1955B8): ids at or
/// above the second threshold are ignored (0x101); below the first threshold
/// also 0x101; in between answers 0x100.
pub(crate) fn widget_range_notify(c: &mut Cpu, low: u64) {
    c.cycles += 3;
    c.g[V1][0] = (c.g[A2][0] < 0xa) as u64;
    let above = c.g[V1][0] == 0;
    c.g[V0][0] = WIDGET_IGNORED;
    if !above {
        c.cycles += 4;
        c.g[A0][0] = (c.g[A2][0] < low) as u64;
        c.g[V1][0] = WIDGET_IGNORED;
        c.g[V0][0] = WIDGET_ACTIVATED;
        if c.g[A0][0] != 0 {
            c.g[V0][0] = c.g[V1][0];
        }
    }
    c.cycles += 2;
    abi::ret(c);
}

/// `UIState_ctor` (0x39e2a0), reached through the function table.
pub(crate) const FE_UI_STATE_CTOR: u32 = 0x0039_e2a0;

/// `UIState_dtor` (0x39e390), reached through the function table.
pub(crate) const FE_UI_STATE_DTOR: u32 = 0x0039_e390;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    use crate::difftest::RA as TEST_RA;

    use ssx3_ee as ee;

    // -------------------------------------------------------- video player

    /// Run a guest helper during setup; returns its `v0`.
    pub(crate) fn run(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = TEST_RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, TEST_RA as u32, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    /// `StrHash` (0x317670).
    pub(crate) fn str_hash(c: &mut Cpu, s: u32) -> u32 {
        run(c, 0x0031_7670, ee::s10::f_00317670, &[s as u64]) as u32
    }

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
