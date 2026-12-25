//! `src/fe/debugfe.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::Frame;
use crate::call::call_ptr;
use crate::call::guest;

use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::funcs::call_indirect;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_fe34,
        feui_input_direction_tail_73,
        "FEUIInput_IsDirection_tail73",
    ),
    (
        0x0017_fe3c,
        feui_input_direction_tail_74,
        "FEUIInput_IsDirection_tail74",
    ),
    (
        0x0017_fe44,
        feui_input_direction_tail_75,
        "FEUIInput_IsDirection_tail75",
    ),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Lobby menu.

// ---------------------------------------------------------------------------
// Front-end input (fe/feuiinput.cpp).

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// Menus.

// ---------------------------------------------------------------------------
// Lobby menu.

// ---------------------------------------------------------------------------
// Front-end menus and screens.

// ---------------------------------------------------------------------------
// Front-end screens.

// ---------------------------------------------------------------------------
// Lobby.

// --------------------------------------------------- FEUIInput_PollUsbKeyboard

/// `void FEUIInput_dtor(FEUIInput *self, int flags)` (0x1dd530): resets the
/// vtable (0x46dba8) at `+8`; with `flags & 1` deletes `self`
/// (`__builtin_delete`, 0x317e50).
pub fn fe_ui_input_dtor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x47_0000;
        frame.save_ra(c, 0);
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0x2458));
        c.g[A1][0] &= 1;
        let keep = c.g[A1][0] == 0;
        Addr(r32(c, A0).wrapping_add(8)).sw(c, c.g[V0][0]);
        if !keep {
            c.cycles += 2;
            call_ptr(c, 0x0031_7e50, 0x001d_d554)?;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// Shared tail of the three `FEUIInput_IsDirection` labels (0x17fe34,
/// 0x17fe3c, 0x17fe44): each sets `a1` to its direction code and jumps to
/// the common exit at 0x17fe68 (a tail call, so no return address is set).
pub(crate) fn feui_input_direction_tail(c: &mut Cpu, direction: u64) {
    c.cycles += 2;
    c.g[A1][0] = direction;
    c.pc = 0x0017_fe68;
    call_indirect(c, 0x0017_fe68);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x73` (label 0x17fe34).
pub fn feui_input_direction_tail_73(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x73);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x74` (label 0x17fe3c).
pub fn feui_input_direction_tail_74(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x74);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x75` (label 0x17fe44).
pub fn feui_input_direction_tail_75(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x75);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x17fa60 DebugMenuModule_Enter.

    // ---------------------------------------------------------- lobby menu

    // ------------------------------------------------------------------
    // Front-end input.

    // ------------------------------------------------------------- keyboard

    // ------------------------------------------------------- menus / audio

    // ------------------------------------------------------------ lobby menu

    // ---------------------------------------------------------- lobby login

    // --------------------------------------------------------------- lobby

    /// Gated fakes for the callees of `DebugMenu_Render`: with the gate word
    /// written they log the call like `fakes::fake_call`; otherwise they run
    /// the body they replaced.
    macro_rules! oc816_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC816_CTRL) != OC816_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
        };
    }

    oc816_fakes!();

    // Fixture objects, in DATA+0x200000 and up (clear of the fakes' call log at
    // DATA+0x100000 and of the pointers the fakes return).

    // ---------------------------------------------------------- lobby login

    // --------------------------------------------------------------- lobby

    #[test]
    fn feui_input_direction_tail_73_matches() {
        fakes::covered(
            ee::s02::f_0017fe34__generated,
            feui_input_direction_tail_73,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe34, 1);
            },
        );
    }

    #[test]
    fn feui_input_direction_tail_74_matches() {
        fakes::covered(
            ee::s02::f_0017fe3c__generated,
            feui_input_direction_tail_74,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe3c, 1);
            },
        );
    }

    #[test]
    fn feui_input_direction_tail_75_matches() {
        fakes::covered(
            ee::s02::f_0017fe44__generated,
            feui_input_direction_tail_75,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe44, 1);
            },
        );
    }
}
