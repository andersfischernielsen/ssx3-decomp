//! `src/be/beintmission.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use crate::guest::Addr;
use ssx3_ee as ee;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (address + the generated shard function, which dispatches through
// its override slot). Entries for calls that the generator emitted as
// `call_indirect` are kept for reference next to the `call_ptr` sites.

#[allow(dead_code)]
pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::fe::feasyncfile::callee::BE_GET_RIDER_CHARACTER_2 as BE_GET_RIDER_CHARACTER;
    pub(crate) use crate::game::fe::feasyncfile::callee::BE_GET_RIDER_PROFILE;

    /// `WorldObj_RunKillScript` (0x34fcc0).
    pub const WORLD_OBJ_RUN_KILL_SCRIPT: Callee = Callee {
        addr: 0x0034_fcc0,
        f: ee::s11::f_0034fcc0,
    };

    /// `UIText_SetWideStringInternal` (0x3a0eb0).
    pub const UITEXT_SET_WIDE_STRING_INTERNAL: Callee = Callee {
        addr: 0x003a_0eb0,
        f: ee::s13::f_003a0eb0,
    };

    /// `MPEG2_Error` (0x3b11e8; an empty stub).
    pub const MPEG2_ERROR: Callee = Callee {
        addr: 0x003b_11e8,
        f: ee::s13::f_003b11e8,
    };

    /// `BEMissionInt_CountMissionsOnTrack` (0x1542a0).
    pub const MISSION_COUNT: Callee = Callee {
        addr: 0x0015_42a0,
        f: ee::s01::f_001542a0,
    };

    /// `BEMissionInt_GetNthMissionOnTrack` (0x1545b0).
    pub const MISSION_NTH: Callee = Callee {
        addr: 0x0015_45b0,
        f: ee::s01::f_001545b0,
    };

    /// `RewardsFile_Load` (0x15ad58).
    pub const REWARDS_FILE_LOAD: Callee = Callee {
        addr: 0x0015_ad58,
        f: ee::s01::f_0015ad58,
    };

    /// `ChaseCamController_SetAlgorithm` (0x15d078).
    pub const CHASE_CAM_SET_ALGORITHM: Callee = Callee {
        addr: 0x0015_d078,
        f: ee::s01::f_0015d078,
    };

    /// `CameraTriggerMan_EmptyStub` (0x16cf40).
    pub const CAMERA_TRIGGER_EMPTY_STUB: Callee = Callee {
        addr: 0x0016_cf40,
        f: ee::s02::f_0016cf40,
    };

    /// `cFEStateUberTrick_RefreshTrickList` (0x183de0).
    pub const UBER_TRICK_REFRESH: Callee = Callee {
        addr: 0x0018_3de0,
        f: ee::s02::f_00183de0,
    };

    /// `cFEStateMemCard_ScanStep` (0x187a38).
    pub const MEMCARD_SCAN_STEP: Callee = Callee {
        addr: 0x0018_7a38,
        f: ee::s02::f_00187a38,
    };

    /// `NetFEState_OnWidgetAction` (0x1a8918).
    pub const NET_FE_STATE_ON_WIDGET_ACTION: Callee = Callee {
        addr: 0x001a_8918,
        f: ee::s03::f_001a8918,
    };

    /// `cOVState_ViewPopup_ShowMessage` (0x1e5428).
    pub const VIEW_POPUP_SHOW_MESSAGE: Callee = Callee {
        addr: 0x001e_5428,
        f: ee::s04::f_001e5428,
    };

    /// `cFEStateBuyAttrib_UpdateBars` (0x1f50b0).
    pub const BUY_ATTRIB_UPDATE_BARS: Callee = Callee {
        addr: 0x001f_50b0,
        f: ee::s04::f_001f50b0,
    };

    /// `cFEStateCareerStats_ShowHighlightsPage` (0x1f5da0).
    pub const CAREER_STATS_SHOW_HIGHLIGHTS: Callee = Callee {
        addr: 0x001f_5da0,
        f: ee::s04::f_001f5da0,
    };

    pub const FIND_MISSION: Callee = Callee {
        addr: 0x0015_4240,
        f: ee::s01::BEMissionInt_FindMission,
    };

    pub const CHASE_CAM_RESET_STATE: Callee = Callee {
        addr: 0x0016_2138,
        f: ee::s01::ChaseCamController_ResetState,
    };

    pub const CHASE_CAM_SET_ALGORITHM_IMMEDIATE: Callee = Callee {
        addr: 0x0015_d050,
        f: ee::s01::ChaseCamController_SetAlgorithmImmediate,
    };

    pub const CHASE_CAM_SET_ALGORITHM_2: Callee = Callee {
        addr: 0x0015_d078,
        f: ee::s01::ChaseCamController_SetAlgorithm,
    };

    pub const GET_RIDER_PREVIEW: Callee = Callee {
        addr: 0x001a_0548,
        f: ee::s03::FEModule_GetRiderPreview,
    };

    pub const RIDER_PREVIEW_SET_VISIBLE: Callee = Callee {
        addr: 0x0019_e538,
        f: ee::s03::FEModule_RiderPreviewSetVisible,
    };

    pub const NET_FE_STATE_CTOR: Callee = Callee {
        addr: 0x001a_8500,
        f: ee::s03::NetFEState_ctor,
    };

    pub const LOBBY_MENU_REQUEST_JOIN_ROOM: Callee = Callee {
        addr: 0x001b_d540,
        f: ee::s03::cFEStateLobbyMenu_RequestJoinRoom,
    };

    pub const POPUP_CONFIRM_CFG_RESET: Callee = Callee {
        addr: 0x001c_5630,
        f: ee::s03::cFEPopupConfirm_CfgReset,
    };

    pub const REWARD_GALLERY_CHECK_REWARDS_READY: Callee = Callee {
        addr: 0x001d_0238,
        f: ee::s04::cFEStateRewardGallery_CheckRewardsReady,
    };

    pub const REWARD_GALLERY_POLL_SHAPE_LOAD: Callee = Callee {
        addr: 0x001c_ff10,
        f: ee::s04::cFEStateRewardGallery_PollShapeLoad,
    };

    pub const BUDDY_MAN_GET_ROSTER_ENTRY: Callee = Callee {
        addr: 0x0026_25c8,
        f: ee::s07::BuddyMan_GetRosterEntry,
    };

    pub const REPLAY_APPLY_CAMERA: Callee = Callee {
        addr: 0x0026_edd8,
        f: ee::s07::Replay_ApplyCamera,
    };

    pub const RACE_PROGRESS_RESET_ALL: Callee = Callee {
        addr: 0x0021_08f8,
        f: ee::s05::RaceProgress_ResetAll,
    };

    pub const MC_MANAGER_END_OPERATION: Callee = Callee {
        addr: 0x0023_ea30,
        f: ee::s06::MCManager_EndOperation,
    };

    pub const SCRIPT_ENGINE_STOP_MAIN_LISTS: Callee = Callee {
        addr: 0x0027_90f8,
        f: ee::s07::ScriptEngine_StopMainLists,
    };

    pub const SCRIPT_ENGINE_STOP_AUX_LISTS: Callee = Callee {
        addr: 0x0027_9488,
        f: ee::s07::ScriptEngine_StopAuxLists,
    };

    pub const SCRIPT_ENGINE_STOP_ALL_PROCESS_SEQS: Callee = Callee {
        addr: 0x0028_2390,
        f: ee::s07::ScriptEngine_StopAllProcessSeqs,
    };

    pub const SCRIPT_ENGINE_GET_INSTANCE: Callee = Callee {
        addr: 0x0027_d2e8,
        f: ee::s07::ScriptEngine_GetInstance,
    };

    pub const SCRIPT_ENGINE_DEACTIVATE_BINDING: Callee = Callee {
        addr: 0x0027_d4a0,
        f: ee::s07::ScriptEngine_DeactivateBinding,
    };

    pub const CROWD_AUDIO_STOP_ALL: Callee = Callee {
        addr: 0x002a_7718,
        f: ee::s08::CrowdAudio_StopAll,
    };

    pub const BANK_MONITOR_STOP_ALL: Callee = Callee {
        addr: 0x002a_d3c0,
        f: ee::s08::BankMonitor_StopAll,
    };

    pub const AUDIO_LEVEL_TO_VOLUME: Callee = Callee {
        addr: 0x0028_73d8,
        f: ee::s07::SSXAudioSystem_LevelToVolume,
    };

    pub const AUDIO_SET_CHANNEL_VOLUME: Callee = Callee {
        addr: 0x0028_7700,
        f: ee::s07::SSXAudioSystem_SetChannelVolume,
    };

    pub const SND_BANK_SET_MEMORY: Callee = Callee {
        addr: 0x0028_b588,
        f: ee::s07::SndBank_SetMemory,
    };

    pub const AUDIO_IS_GAME_MUSIC_ENABLED: Callee = Callee {
        addr: 0x0028_d960,
        f: ee::s07::SSXAudioSystem_IsGameMusicEnabled,
    };

    pub const MUSIC_PLAYER_STOP_SONG: Callee = Callee {
        addr: 0x002b_3ac0,
        f: ee::s08::MusicPlayer_StopSong,
    };

    // Indirect calls the generated code keeps as raw addresses.
    pub const UI_STATE_UPDATE: u32 = 0x0039_e510;

    pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;

    pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;

    pub const BE_NEW_PLAYER_GET_INBOX: u32 = 0x0014_7908;

    pub const WSCRIPT_MAN_EVENT_QUEUE_POP: u32 = 0x0030_c820;

    pub const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;

    pub const AUDIO_START_PRERACE_MUSIC: u32 = 0x0028_72a8;

    pub const SLOGIN_DELETE: u32 = 0x003f_80c0;

    pub const CAMERA_TRIGGER_MAN_UPDATE_MASK1: u32 = 0x0016_d1d8;

    pub const EA_MEMSET: u32 = 0x003e_6448;

    pub const AUDIO_GET_CHANNEL_VOLUME: u32 = 0x0028_7920;
}

/// `lw` through the CPU load path (sign-extended 32-bit load).
#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lw(c)
}

// ---------------------------------------------------------------------------
// Callees / globals.

// ---------------------------------------------------------------------------
// Back-end mission state: 0x440000 holds two parallel record tables (mission
// records at 0x43ee10, 0x24 bytes each; peak records at 0x43d950) and the
// per-session table at 0x440770 (0x2c bytes each).

// 0x440000 - 0x11f0

// 0x440000 + 0x770

// 0x4a0000 + 0x6ca8

// ---------------------------------------------------------------------------
// Mission text getters: a session-string accessor through a virtual method.

// ---------------------------------------------------------------------------
// BE mission / reward lookups.

// ---------------------------------------------------------------------------
// BE mission accessor.

// ---------------------------------------------------------------------------
// Data scans.

// ---------------------------------------------------------------------------
// `BEMissionInt_LoadState` (0x154898): stream-load the selected character's
// two record blocks and the mission's own state into `self`.

// ---------------------------------------------------------------------------
// BEMissionInt_SaveState (0x1547e8)

#[cfg(test)]
pub(crate) mod tests {

    pub(crate) const SEEDS: u32 = 60;
}
