//! `src/movie/movieplayer.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

pub(crate) use crate::game::dirtysock::tagsunk::at_3 as at;

#[cfg(test)]
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const SET_TIMED_EVENT: Callee = Callee {
        addr: 0x0010_e028,
        f: ee::s00::Rider_SetTimedEvent,
    };

    pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;

    pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;

    pub const BE_CHAR_ATTRIB_FACTOR: u32 = 0x0014_9690;

    pub const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;

    pub const AUDIO_RESET_BOOST_PITCH: u32 = 0x0029_ab08;
}

// ---------------------------------------------------------------------------
// Occlusion manager.

/// `OcclusionMan` fields.
pub(crate) mod occl {}

/// `View` fields used here: the position (w = 1) and the outward normal.
pub(crate) mod view {}

/// Cross-shard calls the generator emitted as `call_indirect` (no alias).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Memory-card manager.

// ---------------------------------------------------------------------------
// Occlusion manager.

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// Memory-card manager state hooks.

// ---------------------------------------------------------------------------
// MC (memory card) manager.

/// `MCManager` fields read by the short card screens option.
mod mc {
    /// Selects the update step; the state machine runs while it is 0.
    #[cfg(test)]
    pub const UPDATE_STEP: u32 = 0xb8;
    /// The manager's general state timer, in updates.
    #[cfg(test)]
    pub const WAIT: u32 = 0x108;
    /// Current state of the state machine.
    #[cfg(test)]
    pub const STATE: u32 = 0x130;

    /// The states the option caps.
    pub mod state {
        /// `MCManager_State02` (0x23e4f8): waits 90 updates, then enters state
        /// 3, which runs the real card check.
        #[cfg(test)]
        pub const PRE_CHECK_WAIT: u32 = 0x02;
        /// `MCManager_State06_Check` (0x23ec00): after the countdown it
        /// inherited, polls the card list that SetState(6) requested, then
        /// acts on it.
        #[cfg(test)]
        pub const LIST_DIR: u32 = 0x06;
        /// `MCManager_State12_Save` (0x23fbb8): waits for the card to go idle
        /// and for the rest of the 60-update hold state 0x11 started, then
        /// enters state 0x13.
        #[cfg(test)]
        pub const SAVE_FINISH: u32 = 0x12;
        /// `MCManager_State21_Load` (0x2405d0): waits for the card to go idle
        /// and for the rest of the 60-update hold state 0x20 started, then
        /// enters state 0x22.
        #[cfg(test)]
        pub const LOAD_FINISH: u32 = 0x21;
    }
}

/// The longest these states wait with the option on: 0.25 s of updates.
#[cfg(test)]
const SHORT_CARD_WAIT_UPDATES: i32 = 15;

/// The wait to use in `state`: capped in four of the states, unchanged
/// elsewhere. Negative: already expired, leave it.
#[cfg(test)]
fn short_card_wait(state: u32, count: i32) -> i32 {
    if matches!(
        state,
        mc::state::PRE_CHECK_WAIT
            | mc::state::LIST_DIR
            | mc::state::SAVE_FINISH
            | mc::state::LOAD_FINISH
    ) {
        count.min(SHORT_CARD_WAIT_UPDATES)
    } else {
        count
    }
}

/// Cap the manager's wait for the option, while the state machine is running.
#[cfg(test)]
fn shorten_card_wait(c: &mut Cpu, manager: Addr) {
    if manager.off(mc::UPDATE_STEP).lw(c) != 0 {
        return;
    }
    let state = manager.off(mc::STATE).lw(c) as u32;
    let wait = manager.off(mc::WAIT).lw(c) as i32;
    let shortened = short_card_wait(state, wait);
    if shortened != wait {
        manager.off(mc::WAIT).sw(c, shortened as u64);
    }
}

// ---------------------------------------------------------------------------
// Save-game writing.

// ---------------------------------------------------------------------------
// Memory-card manager states.

// ---------------------------------------------------------------------------
// Sort comparator and stream helpers.

// ---------------------------------------------------------------------------
// Memory-card manager states.

// ---------------------------------------------------------------------------
// Movie player and misc state hooks.

// ---------------------------------------------------------------------------
// Memory-card manager formatting helpers.

// ---------------------------------------------------------------------------
// `cMCOverlayManager_GetDeviceTotalString` (0x2419f0): format one memory-card
// device's total space into a wide buffer. The device record is at
// `self + a1 * 0xe0`; a missing record, or one with any of three optional
// strings null, leaves the destination untouched.

// ---------------------------------------------------------------------------
// Media control manager state transitions.

// ---------------------------------------------------------------------------
// `MCManager_OnOperationDone` (0x0023ea90).
//
// `void MCManager::OnOperationDone(MCManager* self)`: finish a memory-card
// operation, refresh the slot and return to the slot state.

// ---------------------------------------------------------------------------
// `MCManager_State22_Load` (0x0023ff00).
//
// `void MCManager::State22_Load(MCManager* self)`: poll the memory-card
// operation and either finish it or start the next step.

// ---------------------------------------------------------------------------
// Memory-card manager.

// ---------------------------------------------------------------------------
// MCManager_BeginReplayWrite (0x00002412a0).

// ---------------------------------------------------------------------------
// MCManager_State0A_Format (0x000023ef68).

// ---------------------------------------------------------------------------
// Memory card manager.

// ---------------------------------------------------------------------------
// OcclusionMan_BuildOccluderPlanes (0x002429b0)
// ---------------------------------------------------------------------------

pub(crate) mod mcus {}

pub(crate) mod mcus_callee {}

pub(crate) mod mc_v01 {}

// ---------------------------------------------------------------------------
// Card status texts.

// ---------------------------------------------------------------------------
// Card error text.

// ---------------------------------------------------------------------------
// Card status flags.

// ---------------------------------------------------------------------------
// Status text.

// ---------------------------------------------------------------------------
// Device record.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    /// A `jr ra` stub the tests use for vtable slots whose result does not
    /// matter (`VfxVisualEffectsTest_Update`).
    pub(crate) const STUB: u32 = 0x0038_f7f8;

    // ------------------------------------------------------------------
    // Memory card manager.

    const MESSAGE_STATES: [u32; 4] = [
        mc::state::PRE_CHECK_WAIT,
        mc::state::LIST_DIR,
        mc::state::SAVE_FINISH,
        mc::state::LOAD_FINISH,
    ];

    #[test]
    fn short_card_wait_caps_only_the_message_states() {
        // Negative: already expired, leave it.
        let pairs = [(90, 15), (16, 15), (15, 15), (14, 14), (0, 0), (-1, -1)];
        for state in MESSAGE_STATES {
            for (count, expected) in pairs {
                assert_eq!(
                    short_card_wait(state, count),
                    expected,
                    "{state:#x} {count}"
                );
            }
        }
        for state in [0, 1, 3, 5, 7, 0x11, 0x13, 0x20, 0x22] {
            for (count, _) in pairs {
                assert_eq!(short_card_wait(state, count), count, "{state:#x} {count}");
            }
        }
    }

    /// Runs `shorten_card_wait` on a manager and returns its wait afterwards.
    fn wait_after_shortening(state: u32, step: u32, wait: u32) -> u32 {
        let mut c = crate::difftest::fresh();
        let this = DATA + 0x100;
        c.bus.write32(this + mc::STATE, state);
        c.bus.write32(this + mc::UPDATE_STEP, step);
        c.bus.write32(this + mc::WAIT, wait);
        shorten_card_wait(&mut c, Addr(this));
        c.bus.read32(this + mc::WAIT)
    }

    #[test]
    fn shorten_card_wait_caps_running_message_states() {
        for state in MESSAGE_STATES {
            assert_eq!(wait_after_shortening(state, 0, 90), 15);
            assert_eq!(wait_after_shortening(state, 0, 14), 14);
            assert_eq!(wait_after_shortening(state, 0, u32::MAX), u32::MAX);
            assert_eq!(wait_after_shortening(state, 0, 0x7fff_ffff), 15);
            // Negative as a signed count: already expired.
            assert_eq!(wait_after_shortening(state, 0, 0x8000_0000), 0x8000_0000);
            // The state machine isn't running; leave RAM untouched.
            assert_eq!(wait_after_shortening(state, 1, 90), 90);
        }
        assert_eq!(wait_after_shortening(3, 0, 90), 90);
    }

    // -------------------------------------------------------- memory card

    // ------------------------------------------------- comparator / streams

    pub(crate) const W: u32 = DATA + 0x1_4000;

    // ------------------------------------------------------------- memcard

    // -------------------------------------------- memory-card format states

    // ------------------------------------------------------ song allocation

    // ---------------------------------------------------- media control mgr

    use crate::difftest::events::driven;

    driven!(gen_prev_slot, ee::s06::f_00241540__generated);

    driven!(gen_next_slot, ee::s06::f_00241400__generated);

    driven!(gen_state07_check, ee::s06::f_0023f698__generated);

    // ------------------------------------------------- MCManager_State1D_Check

    // --------------------------------------------------------- MCManager_ctor
}
