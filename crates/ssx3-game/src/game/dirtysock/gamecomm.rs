//! `src/dirtysock/gamecomm.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Game comm.

/// `cGameComm` fields and the game objects its peer checks read. The game's
/// names for these are unknown; each is named for how the code uses it.
mod game_comm {}

pub(crate) mod callee {}

pub(crate) mod send_pause_state {}

pub(crate) mod update_idle_kick_timer {}

pub(crate) mod on_race_start_reset {}

pub(crate) mod on_countdown_start {}

pub(crate) mod on_race_start {}

pub(crate) mod on_race_end {}

pub(crate) mod send_resync {}

// ---------------------------------------------------------------------------
// `cGameComm_UpdateWaitPopup` (0x258cb0) constants.

/// `cGameComm` field: nonzero once the session has closed (clears +0x60).
#[cfg(test)]
pub(crate) const WAIT_POPUP_SHOW_WAIT: u32 = 0x84;

/// `cGameComm` field: cleared when the popup closes.
#[cfg(test)]
pub(crate) const WAIT_POPUP_RESULT: u32 = 0x60;

/// `cGameComm` field: peer pause flag (matches `game_comm`), tested to
/// pick the lobby message.
#[cfg(test)]
pub(crate) const WAIT_POPUP_PEER_PAUSED: u32 = 0x78;

/// `cGameComm` field: popup mode (0 hidden, 1 waiting, 2 counting down).
#[cfg(test)]
pub(crate) const WAIT_POPUP_MODE: u32 = 0x98;

/// `cGameComm` field: local pause flag (matches `game_comm`).
#[cfg(test)]
pub(crate) const WAIT_POPUP_LOCAL_PAUSED: u32 = 0x74;

/// `cGameComm` field: resume grace left.
#[cfg(test)]
pub(crate) const WAIT_POPUP_RESUME_GRACE: u32 = 0x3fc;

// ---------------------------------------------------------------------------
// `cGameComm_SendSyncCheck` (0x258f20) constants.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::events::driven;

    use crate::difftest::fakes;

    use ssx3_ee_rt::cpu::sx;

    driven!(c_game_comm_update_generated, ee::s06::f_002570d8__generated);

    driven!(
        c_game_comm_receive_packets_generated,
        ee::s06::f_00257cd8__generated
    );

    driven!(
        c_game_comm_process_control_packets_generated,
        ee::s06::f_00257f98__generated
    );

    driven!(
        c_game_comm_recv_bulk_data_generated,
        ee::s06::f_002581f8__generated
    );

    driven!(c_game_comm_ctor_generated, ee::s06::f_00256c78__generated);

    driven!(c_game_comm_dtor_generated, ee::s06::f_00256ee0__generated);

    use crate::difftest::fakes::machine;
    pub(crate) use crate::game::dirtysock::tagsunk::tests::lobbyrig_arm;
    pub(crate) use crate::game::dirtysock::tagsunk::tests::lobbyrig_mail;

    driven!(wait_ready_gen, ee::s06::f_002586b0__generated);

    // ------------------------------------------------------------------
    // `cGameComm_UpdateWaitPopup` (0x258cb0).

    pub(crate) const WAIT_POPUP_COMM: u32 = DATA + 0x1000;

    pub(crate) const WAIT_POPUP_APP: u32 = DATA + 0x2000;

    pub(crate) const WAIT_POPUP_MGR: u32 = DATA + 0x3000;

    pub(crate) const WAIT_POPUP_UIMGR: u32 = DATA + 0x4000;

    pub(crate) const WAIT_POPUP_STATE: u32 = DATA + 0x5000;

    pub(crate) const WAIT_POPUP_POPUP: u32 = DATA + 0x6000;

    pub(crate) const WAIT_POPUP_STROBJ: u32 = DATA + 0x7000;

    pub(crate) const WAIT_POPUP_STRS1: u32 = DATA + 0x7100;

    pub(crate) const WAIT_POPUP_Y: u32 = DATA + 0x8000;

    pub(crate) const WAIT_POPUP_W: u32 = DATA + 0x8100;

    pub(crate) fn wait_popup_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 0x258c_b0, 4);
        lobbyrig_arm(c);
        c.g[A0][0] = sx(WAIT_POPUP_COMM);
        c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_RESULT, 7);
        c.bus.write32(
            WAIT_POPUP_COMM + WAIT_POPUP_SHOW_WAIT,
            (seed % 3 == 0) as u32,
        );
        c.bus.write32(
            WAIT_POPUP_COMM + WAIT_POPUP_MODE,
            [0, 1, 2, 3, 7][seed as usize / 8 % 5],
        );
        c.bus
            .write32(WAIT_POPUP_COMM + WAIT_POPUP_LOCAL_PAUSED, seed / 40 % 2);
        c.bus
            .write32(WAIT_POPUP_COMM + WAIT_POPUP_PEER_PAUSED, seed / 80 % 2);
        c.bus.write32(
            WAIT_POPUP_COMM + WAIT_POPUP_RESUME_GRACE,
            [1, 0, 0xffff_ffffu32][seed as usize / 7 % 3],
        );
        c.bus.write32(GAME_GP - 0x848, WAIT_POPUP_APP);
        c.bus.write32(GAME_GP - 0x84c, WAIT_POPUP_Y);
        c.bus.write32(WAIT_POPUP_APP + 0x84, WAIT_POPUP_MGR);
        c.bus.write32(WAIT_POPUP_APP + 0x8c, WAIT_POPUP_STROBJ);
        c.bus.write32(
            WAIT_POPUP_MGR + 0x48,
            if seed % 8 == 0 { 0 } else { WAIT_POPUP_UIMGR },
        );
        c.bus
            .write32(WAIT_POPUP_MGR + 0x214, [1, 2, 3][seed as usize / 3 % 3]);
        c.bus.write32(WAIT_POPUP_MGR + 0xc, WAIT_POPUP_W);
        c.bus
            .write32(WAIT_POPUP_W, [0, 4, 5, 6][seed as usize / 11 % 4]);
        c.bus
            .write32(WAIT_POPUP_Y + 0x550, [0, 1, 2, 3][seed as usize / 5 % 4]);
        c.bus.write32(WAIT_POPUP_STROBJ + 0x4, WAIT_POPUP_STRS1);
        c.bus.write16(WAIT_POPUP_STRS1 + 0x20, 0);
        c.bus.write32(WAIT_POPUP_STRS1 + 0x24, fakes::FAKE + 0x10);
        c.bus.write32(
            lobbyrig_mail(0x0039_f9d8),
            if seed % 8 == 1 { 0 } else { WAIT_POPUP_STATE },
        );
        c.bus.write32(WAIT_POPUP_STATE + 0x8, WAIT_POPUP_POPUP);
        c.bus.write16(WAIT_POPUP_POPUP + 0xc0, 0);
        c.bus.write32(WAIT_POPUP_POPUP + 0xc4, fakes::FAKE + 0x20);
    }

    /// Every arm total of the wait popup refresh over the matches seeds:
    /// the no-UI and no-state exits, then the mode/peer/grace tails.
    #[test]
    fn c_game_comm_update_wait_popup_paths() {
        crate::difftest::require_paths(
            ee::s06::f_00258cb0__generated,
            300,
            &[
                22, // no UI manager (every seed % 8 == 0)
                46, // mode/peer early tail (seeds 25, 27, 29, ...)
                52, // state mail missing (35 of 38 seed % 8 == 1)
                83, 87, 89, // peer/peer-paused variants
                94, 102, 108, 109, 110, 111, // show/hide tails
                114, 115, 116, 117, 118, 120, // mode 1/0 tails
                123, 124, 125, 126, 127, // countdown/live tails
                131, 132, 133, 135, 142, // grace/peer-quiet tails
            ],
            &wait_popup_setup,
        );
    }

    // ------------------------------------------------------------------
    // `cGameComm_SendSyncCheck` (0x258f20).
}
