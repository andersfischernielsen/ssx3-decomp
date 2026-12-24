//! `src/fe/festateloadhint.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Game/load-state destructors: store the derived vtable and run UIState_dtor.

// ---------------------------------------------------------------------------
// Front-end widget handlers.

/// `a + o`, 32-bit.
#[inline(always)]
pub(crate) fn p_3(a: u32, o: u32) -> u32 {
    a.wrapping_add(o)
}

/// `sq reg, off(sp)`.
#[inline(always)]
pub(crate) fn sqsp(c: &mut Cpu, reg: usize, off: u32) {
    let a = (c.g[SP][0] as u32).wrapping_add(off);
    c.sq(reg, a);
}

/// `lq reg, off(sp)`.
#[inline(always)]
pub(crate) fn lqsp(c: &mut Cpu, reg: usize, off: u32) {
    let a = (c.g[SP][0] as u32).wrapping_add(off);
    c.lq(reg, a);
}

// ---------------------------------------------------------------------------
// cFELoadState_Init (0x0000245b80).

// ---------------------------------------------------------------------------
// cFEStateProgressiveVerifyPS2_Init (0x245f50).

// ---------------------------------------------------------------------------
// cGameLoadState_SetupQPWidget (0x2464e8)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFELoadState_SetupResultWidget (0x247ab0)
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {

    // ---------------------------------------------------------- load states

    // --------------------------------------------------------- game mode tables

    // Fixture objects, all in DATA+0x400000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).

    macro_rules! oc1007_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1007_CTRL) != OC1007_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1007_fake_call(c, $addr);
                }
            )*
        };
    }

    oc1007_fakes!();

    macro_rules! oc1008_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1008_CTRL) != OC1008_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1008_fake_call(c, $addr);
                }
            )*
        };
    }

    oc1008_fakes!();
}
