//! `src/ui/uistate.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::scripter::ssxscriptengine::p;
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {

    pub(crate) use crate::game::scripter::ssxscriptengine::callee::UI_LIST_FIRST_5 as UI_LIST_FIRST;

    pub(crate) use crate::game::scripter::ssxscriptengine::callee::UI_LIST_NODE_IS_SENTINEL;

    pub(crate) use crate::game::scripter::ssxscriptengine::callee::UI_SCREEN_FIND_OBJECT_3 as UI_SCREEN_FIND_OBJECT;
}

// ---------------------------------------------------------------------------
// UI states.

/// `void cUIState_hideObjSafe(cUIState* self, char* name)` (0x39e8b8): hide
/// the first screen object whose hash name matches.
pub fn ui_state_hide_object(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x30);
        c.g[A0][0] = sx(p(r32(c, A0), 0x24));
        frame.save(c, S1, 0x10);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0);
        c.g[S1][0] = c.g[A1][0];
        callee::UI_LIST_FIRST.call(c, 0x0039_e8d4)?;
        c.g[S0][0] = c.g[V0][0];
        if c.g[S0][0] == 0 {
            frame.restore(c, S0, 0x20);
        } else {
            loop {
                c.cycles += 8;
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x0031_7670, 0x0039_e8e8)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S0][0];
                callee::UI_SCREEN_FIND_OBJECT.call(c, 0x0039_e8f4)?;
                c.g[A2][0] = c.g[V0][0];
                let missing = c.g[A2][0] == 0;
                c.g[A1][0] = 0;
                if !missing {
                    c.cycles += 7;
                    c.g[V0][0] = Addr(p(r32(c, A2), 8)).lw(c);
                    c.g[A0][0] = Addr(p(r32(c, V0), 0x48)).lh(c);
                    c.g[V1][0] = Addr(p(r32(c, V0), 0x4c)).lw(c);
                    let target = r32(c, V1);
                    c.g[A0][0] = sx(p(r32(c, A2), r32(c, A0)));
                    call_ptr(c, target, 0x0039_e914)?;
                    frame.restore(c, S0, 0x20);
                    break;
                }
                c.cycles += 5;
                c.g[S0][0] = Addr(p(r32(c, S0), 4)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                callee::UI_LIST_NODE_IS_SENTINEL.call(c, 0x0039_e928)?;
                if c.g[V0][0] != 0 {
                    c.cycles += 1;
                    frame.restore(c, S0, 0x20);
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0039_e8e0);
                }
            }
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// FE state transition and messenger.

// ---------------------------------------------------------------------------
// UI state destructor.

pub(crate) mod ui_state {}

pub(crate) mod ui_callee {}

// ---------------------------------------------------------------------------
// UIStateMgr_RenderStub

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) use crate::game::fe::feasyncfile::tests::env;

    pub(crate) use crate::game::fe::feasyncfile::tests::slot_6 as slot;

    pub(crate) use crate::game::fe::feasyncfile::tests::w32;

    pub(crate) use crate::game::fe::feasyncfile::tests::EMPTY;

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_12 as SEEDS;

    /// A NUL-terminated string in the test data area.
    pub(crate) fn cstr(c: &mut Cpu, at: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// `RA` the setup's helper calls return to.
    pub(crate) const RET_2: u32 = 0x0012_3450;

    /// `GetHashValue32(s)`, as the game computes it (the same machine state
    /// in both runs, so it can be called from the setup).
    pub(crate) fn hash(c: &mut Cpu, s: u32) -> u32 {
        c.g[RA][0] = RET_2 as u64;
        c.g[A0][0] = sx(s);
        c.pc = 0x0031_7670;
        ssx3_ee_rt::funcs::call_indirect(c, 0x0031_7670);
        assert_eq!(c.pc, RET_2, "GetHashValue32 did not return");
        c.g[V0][0] as u32
    }

    // ---------------------------------------------------------------- FE/UI

    // ------------------------------------------------------------- UI state.

    // ----------------------------------------------- UIStateMgr_ProcessStates
}
