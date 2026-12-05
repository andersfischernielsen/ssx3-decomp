//! `src/scripter/ssxscriptengine.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
#[cfg(test)]
use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::fe::festateloadhint::lqsp;
pub(crate) use crate::game::fe::festateloadhint::p_3 as p_4;
pub(crate) use crate::game::fe::festateloadhint::sqsp;
pub(crate) use crate::game::object::debouncenode::p;
pub(crate) use crate::game::visualfx::renderstateman::gp;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::SCRIPT_LIST_ADD;

    pub(crate) use crate::game::fe::feasyncfile::callee::UI_OBJECT_DTOR;

    pub(crate) use crate::game::fe::festaterewards::callee::GET_SEQ_PROCESS_ID;

    pub(crate) use crate::game::fe::festaterewards::callee::SCRIPT_LIST_ON_SEQ_START;

    pub(crate) use crate::game::fe::festaterewards::callee::SEQ_LISTENER_ON_START;

    pub(crate) use crate::game::main::gamemode::callee::BE_GET_RIDER_PROFILE;

    pub(crate) use crate::game::main::gamemode::callee::UI_LIST_DELETE_ALL;

    pub(crate) use crate::game::main::gamemode::callee::UI_LIST_NODE_DTOR_BODY;
    pub(crate) use crate::game::main::gamemode::callee::UI_LIST_NODE_IS_SENTINEL;

    pub const OV_SCREEN_PROFILE_SAVE_PDA_REFRESH_CARD_INFO: Callee = Callee {
        addr: 0x0021_1380,
        f: ee::s05::OVScreenProfileSavePDA_RefreshCardInfo,
    };

    pub const OV_SCREEN_PROFILE_SAVE_PDA_RESET_SLOT_LIST: Callee = Callee {
        addr: 0x0021_1270,
        f: ee::s05::OVScreenProfileSavePDA_ResetSlotList,
    };

    pub const GAME_STATE_GOTO_NEXT_3: Callee = Callee {
        addr: 0x0023_3aa0,
        f: ee::s06::GameState_GotoNext,
    };

    pub const BUDDY_MAN_CLEAR_LOGIN: Callee = Callee {
        addr: 0x0026_1058,
        f: ee::s06::BuddyMan_ClearLogin,
    };

    pub const BUDDY_MAN_CLEAR_MESSAGES: Callee = Callee {
        addr: 0x0026_1070,
        f: ee::s06::BuddyMan_ClearMessages,
    };

    pub const BUDDY_MAN_DISCONNECT: Callee = Callee {
        addr: 0x0026_1408,
        f: ee::s06::BuddyMan_Disconnect,
    };

    pub const SSX_AUDIO_SYSTEM_DJ_SAY_20E5: Callee = Callee {
        addr: 0x002a_26f0,
        f: ee::s08::SSXAudioSystem_DJSay20E5,
    };

    pub const SPEECH_SYSTEM_CANCEL_PENDING_INSTANCE: Callee = Callee {
        addr: 0x002b_1758,
        f: ee::s08::SpeechSystem_CancelPendingInstance,
    };

    pub const MUSIC_PLAYER_GET_SELECTED_SONG_SED_VALUE: Callee = Callee {
        addr: 0x002b_4908,
        f: ee::s08::MusicPlayer_GetSelectedSongSedValue,
    };

    pub const BANK_MONITOR_RESET_INSTANCE: Callee = Callee {
        addr: 0x002a_d398,
        f: ee::s08::BankMonitor_ResetInstance,
    };

    pub const C_TRANSITION_MAN_START: Callee = Callee {
        addr: 0x002e_4370,
        f: ee::s09::cTransitionMan_Start,
    };

    pub const C_BX_STRING_COPY_BEFORE_WRITE: Callee = Callee {
        addr: 0x0031_8120,
        f: ee::s10::cBXString_CopyBeforeWrite,
    };

    pub const WORLD_OBJ_SAVE: Callee = Callee {
        addr: 0x0034_fe90,
        f: ee::s11::WorldObj_Save,
    };

    pub const SYNC_PROCESS_SAVE: Callee = Callee {
        addr: 0x0035_4980,
        f: ee::s11::SyncProcess_Save,
    };

    pub const ANIM_OBJECT_SAVE: Callee = Callee {
        addr: 0x0034_2150,
        f: ee::s11::AnimObject_Save,
    };

    pub const MOD_OBJ_CREATE_MODIFIER_BLOCK: Callee = Callee {
        addr: 0x0035_5468,
        f: ee::s11::ModObj_CreateModifierBlock,
    };

    pub const RAIL_MODIFIER_LIST_PUSH_FRONT: Callee = Callee {
        addr: 0x0035_b670,
        f: ee::s11::RailModifier_ListPushFront,
    };

    pub const INTC_TABLE_ADD_HANDLER: Callee = Callee {
        addr: 0x0036_1f98,
        f: ee::s12::IntcTable_AddHandler,
    };

    pub const WORLD_OBJ_CTOR: Callee = Callee {
        addr: 0x0034_fb00,
        f: ee::s11::WorldObj_ctor,
    };

    pub const WORLD_OBJ_DTOR: Callee = Callee {
        addr: 0x0034_fbf0,
        f: ee::s11::WorldObj_dtor,
    };

    pub const MODIFIER_BLOCK_FREE_TEX_FLIP: Callee = Callee {
        addr: 0x0035_3150,
        f: ee::s11::ModifierBlock_FreeTexFlip,
    };

    pub const MODIFIER_BLOCK_FREE_BOOST: Callee = Callee {
        addr: 0x0035_3188,
        f: ee::s11::ModifierBlock_FreeBoost,
    };

    pub const MULTI_PARTICLE_DTOR: Callee = Callee {
        addr: 0x0035_7fa0,
        f: ee::s11::MultiParticle_dtor,
    };

    pub const DYNAMIC_EMITTER_FREE_DATA_2: Callee = Callee {
        addr: 0x0037_0cf8,
        f: ee::s12::DynamicEmitter_FreeData,
    };

    pub const RCMP_DECODER_RELEASE_CODEC: Callee = Callee {
        addr: 0x003b_0538,
        f: ee::s13::RCMP_DECODER_ReleaseCodec,
    };

    pub const RIDER_METRIX_AWARD_BONUS_POINTS: Callee = Callee {
        addr: 0x0011_9608,
        f: ee::s00::RiderMetrix_AwardBonusPoints,
    };

    pub const RIDER_ADD_BOOST: Callee = Callee {
        addr: 0x0010_e098,
        f: ee::s00::Rider_AddBoost,
    };

    pub const RIDER_METRIX_SHOW_HUD_NUMBER_2: Callee = Callee {
        addr: 0x0011_7b88,
        f: ee::s00::RiderMetrix_ShowHUDNumber,
    };

    pub const RIDER_METRIX_AWARD_POINTS: Callee = Callee {
        addr: 0x0011_9ef8,
        f: ee::s00::RiderMetrix_AwardPoints,
    };

    pub const AI_CREATE_ACTOR_RIDERS: Callee = Callee {
        addr: 0x0012_9ff8,
        f: ee::s00::AI_CreateActorRiders,
    };

    pub const ACTIVE_CAMERA_TRIGGER_LIST_CLEAR: Callee = Callee {
        addr: 0x0016_c628,
        f: ee::s02::ActiveCameraTriggerList_Clear,
    };

    pub const CAMERA_TRIGGER_STACK_CLEAR_2: Callee = Callee {
        addr: 0x0016_d200,
        f: ee::s02::CameraTriggerStack_Clear,
    };

    pub const CAMERA_TRIGGER_MAN_REMOVE_ALL_TRIGGERS: Callee = Callee {
        addr: 0x0016_cbe0,
        f: ee::s02::CameraTriggerMan_RemoveAllTriggers,
    };

    pub const CAMERA_TRIGGER_MAN_CLEAR_DATA: Callee = Callee {
        addr: 0x0016_bf20,
        f: ee::s02::CameraTriggerMan_ClearData,
    };

    pub const CFE_STATE_OPTIONS_CONTROLLER_SET_VIBRATION: Callee = Callee {
        addr: 0x0018_d108,
        f: ee::s02::cFEStateOptionsController_SetVibration,
    };

    pub const FE_LOCALE_UNLOAD_ALL_TABLES: Callee = Callee {
        addr: 0x0019_5948,
        f: ee::s02::FELocale_UnloadAllTables,
    };

    pub const CFE_STATE_NET_ACCOUNT_MEM_SET_STATE: Callee = Callee {
        addr: 0x001b_70d0,
        f: ee::s03::cFEStateNetAccountMem_SetState,
    };

    pub const NET_FE_STATE_DTOR_3: Callee = Callee {
        addr: 0x001a_85d0,
        f: ee::s03::NetFEState_dtor,
    };

    pub const CFE_LOAD_STATE_SETUP_RESULT_WIDGET: Callee = Callee {
        addr: 0x0024_7ab0,
        f: ee::s06::cFELoadState_SetupResultWidget,
    };

    pub const SND_BANK_UNLOAD_MEMORY_2: Callee = Callee {
        addr: 0x0028_b7e0,
        f: ee::s07::SndBank_UnloadMemory,
    };

    pub const BUILD_BUDDY_LIST: Callee = Callee {
        addr: 0x001a_5898,
        f: ee::s03::cFEStateNetMessenger_BuildBuddyList,
    };

    pub const REFRESH_PLAYER_LIST: Callee = Callee {
        addr: 0x001a_6978,
        f: ee::s03::cFEStateNetMessenger_RefreshPlayerList,
    };

    pub const SET_SELECTED_USER: Callee = Callee {
        addr: 0x001a_9890,
        f: ee::s03::NetFEState_SetSelectedUser,
    };

    pub const GET_SELECTED_USER: Callee = Callee {
        addr: 0x001a_98b0,
        f: ee::s03::NetFEState_GetSelectedUser,
    };

    pub const SHOW_BUDDY_ACTION_POPUP: Callee = Callee {
        addr: 0x001a_b370,
        f: ee::s03::NetFEState_ShowBuddyActionPopup,
    };

    pub const ON_CHILD_EVENT: Callee = Callee {
        addr: 0x001a_97b8,
        f: ee::s03::NetFEState_OnChildEvent,
    };

    pub const GOTO_NEXT_STATE: Callee = Callee {
        addr: 0x001a_8a40,
        f: ee::s03::NetFEState_GotoNextState,
    };

    pub const HANDLE_NET_EVENT: Callee = Callee {
        addr: 0x001a_8e40,
        f: ee::s03::NetFEState_HandleNetEvent,
    };

    pub const ONLINE_CHARACTER_SELECT_CTOR: Callee = Callee {
        addr: 0x001b_0f60,
        f: ee::s03::cFEStateOnlineCharacterSelect_ctor,
    };

    pub const REQUEST_IMAGE: Callee = Callee {
        addr: 0x001d_2150,
        f: ee::s04::cFEStatePreviewReward_RequestImage,
    };

    pub const SEND_PACKET: Callee = Callee {
        addr: 0x0026_4be8,
        f: ee::s07::cSetupMan_SendPacket,
    };

    pub const BANK_MONITOR_RESET: Callee = Callee {
        addr: 0x002a_bb38,
        f: ee::s08::BankMonitorInstance_Reset,
    };

    pub const RIDER_SAY_20B9: Callee = Callee {
        addr: 0x002a_1400,
        f: ee::s08::SSXAudioSystem_RiderSay20B9,
    };

    pub const STOP_BOARD_LOOPS: Callee = Callee {
        addr: 0x0029_2b48,
        f: ee::s07::SSXAudioSystem_StopBoardLoops,
    };

    pub const START_RIDER_BOARD_LOOPS: Callee = Callee {
        addr: 0x0029_2a50,
        f: ee::s07::SSXAudioSystem_StartRiderBoardLoops,
    };

    pub const GET_RACE_MAN: Callee = Callee {
        addr: 0x0028_b1d8,
        f: ee::s07::SSXAudioSystem_GetRaceMan,
    };

    pub const LEVEL_TO_VOLUME: Callee = Callee {
        addr: 0x0028_73d8,
        f: ee::s07::SSXAudioSystem_LevelToVolume,
    };

    pub const SET_CHANNEL_VOLUME: Callee = Callee {
        addr: 0x0028_7700,
        f: ee::s07::SSXAudioSystem_SetChannelVolume,
    };

    pub const GET_CHANNEL_VOLUME: Callee = Callee {
        addr: 0x0028_7920,
        f: ee::s07::SSXAudioSystem_GetChannelVolume,
    };

    pub const AUDIO_SYSTEM_CTOR: Callee = Callee {
        addr: 0x0028_4c68,
        f: ee::s07::SSXAudioSystem_ctor,
    };

    pub const REPLAY_END_SAVE: Callee = Callee {
        addr: 0x0027_0ed8,
        f: ee::s07::Replay_EndSave,
    };

    pub const REPLAY_SET_CONTROLLER_INDEX: Callee = Callee {
        addr: 0x0026_f898,
        f: ee::s07::Replay_SetControllerIndex,
    };

    pub const UI_STATE_CTOR_2_2: Callee = Callee {
        addr: 0x0039_e318,
        f: ee::s13::UIState_ctor_2,
    };

    pub const UI_LIST_CTOR_2: Callee = Callee {
        addr: 0x0039_77e8,
        f: ee::s13::UIList_ctor,
    };

    pub const UI_MENU_SET_SELECTION: Callee = Callee {
        addr: 0x0039_b960,
        f: ee::s13::UIMenu_SetSelection,
    };

    pub const MEM_CARD_BASE_CTOR: Callee = Callee {
        addr: 0x001d_53b0,
        f: ee::s04::MemCardStateBase_ctor,
    };

    pub const MEM_CARD_ON_CHILD_EVENT: Callee = Callee {
        addr: 0x001d_8700,
        f: ee::s04::MemCardStateBase_OnChildEvent,
    };

    pub const RIDER_HAS_RENDER_SLOT: Callee = Callee {
        addr: 0x0011_c0e0,
        f: ee::s00::Rider_HasRenderSlot,
    };

    pub const SETUP_MAN_SET_LOCAL_CHARACTER: Callee = Callee {
        addr: 0x0026_4cf0,
        f: ee::s07::f_00264cf0,
    };

    pub const PATH_PLAT_FIND_BANK_SLOT: Callee = Callee {
        addr: 0x002a_e230,
        f: ee::s08::f_002ae230,
    };

    pub const MENU_SYS_ITEM_DRAW_ROW_4: Callee = Callee {
        addr: 0x002c_a988,
        f: ee::s09::f_002ca988,
    };

    pub const KEYBOARD_POPUP_UPDATE_SCROLL_WINDOW: Callee = Callee {
        addr: 0x001c_c8d8,
        f: ee::s04::f_001cc8d8,
    };

    pub const KEYBOARD_POPUP_MASK_TEXT: Callee = Callee {
        addr: 0x001c_ce98,
        f: ee::s04::f_001cce98,
    };

    pub const KEYBOARD_POPUP_UPDATE_CURSOR_2: Callee = Callee {
        addr: 0x001c_cc30,
        f: ee::s04::f_001ccc30,
    };

    pub const BE_REWARD_INT_IS_PEAK_GOAL_COMPLETE: Callee = Callee {
        addr: 0x0015_7bf0,
        f: ee::s01::f_00157bf0,
    };

    pub const VEC3_NEG_DOT: Callee = Callee {
        addr: 0x0033_00f8,
        f: ee::s11::f_003300f8,
    };

    pub const CBX_STRING_CONCAT_COPY: Callee = Callee {
        addr: 0x0031_8540,
        f: ee::s10::f_00318540,
    };

    pub const CBX_STRING_CTOR_COPY: Callee = Callee {
        addr: 0x0031_7fe8,
        f: ee::s10::f_00317fe8,
    };

    pub const CBX_STRING_DTOR: Callee = Callee {
        addr: 0x0031_8260,
        f: ee::s10::f_00318260,
    };

    pub const ATTACHED_DYNAMIC_EMITTER_CREATE: Callee = Callee {
        addr: 0x002f_2130,
        f: ee::s09::f_002f2130,
    };

    pub const CROWD_MAN2D_CLEAR_SLOT: Callee = Callee {
        addr: 0x0022_9b90,
        f: ee::s05::f_00229b90,
    };

    pub const REPLAY_STREAM_REWIND_READ: Callee = Callee {
        addr: 0x0026_e9b0,
        f: ee::s07::f_0026e9b0,
    };

    pub const CAMERA_ALGORITHM_DEFAULT_FOV: Callee = Callee {
        addr: 0x0016_7e30,
        f: ee::s02::f_00167e30,
    };

    pub const BE_GET_RIDER_CHARACTER: Callee = Callee {
        addr: 0x0014_a080,
        f: ee::s01::f_0014a080,
    };

    pub const GAME_PROCESS_CTOR: Callee = Callee {
        addr: 0x0035_4648,
        f: ee::s11::f_00354648,
    };

    pub const C_FLAG_MANAGER_GROUP_CTOR: Callee = Callee {
        addr: 0x0034_af38,
        f: ee::s11::f_0034af38,
    };

    pub const MC_MANAGER_GET: Callee = Callee {
        addr: 0x0022_7f80,
        f: ee::s05::f_00227f80,
    };

    pub const UI_LIST_FIRST_5: Callee = Callee {
        addr: 0x0039_7840,
        f: ee::s13::f_00397840,
    };

    pub const UI_ASCII_TO_WIDE: Callee = Callee {
        addr: 0x0039_7ad8,
        f: ee::s13::f_00397ad8,
    };

    pub const UI_TEXT_SET_WIDE_STRING_INTERNAL: Callee = Callee {
        addr: 0x003a_0eb0,
        f: ee::s13::f_003a0eb0,
    };

    pub const BELIBRARY_DTOR: Callee = Callee {
        addr: 0x0014_99a8,
        f: ee::s01::f_001499a8,
    };

    pub const UI_SCREEN_FIND_OBJECT_3: Callee = Callee {
        addr: 0x0039_d860,
        f: ee::s13::f_0039d860,
    };

    /// `InSeq_Channel* InSeq_ChannelGetTrack(InSeq_Channel*, int index)`.
    pub const IN_SEQ_CHANNEL_GET_TRACK: Callee = Callee {
        addr: 0x0027_42c8,
        f: ee::s07::f_002742c8,
    };

    /// `void RiderCameraAlgorithm_ctor(RiderCameraAlgorithm*)`.
    pub const RIDER_CAMERA_ALGORITHM_CTOR: Callee = Callee {
        addr: 0x0016_22b0,
        f: ee::s01::f_001622b0,
    };
}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {

    pub(crate) use crate::game::bx::bxstringctor::addr::MEM_MAN_ALLOC;

    pub const STR_HASH: u32 = 0x0031_7670;

    pub const UI_ENGINE_CREATE_SCREEN: u32 = 0x0039_7cc0;

    pub const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;

    pub const CLOSE_UNPINNED_POPUPS: u32 = 0x0039_f600;

    pub const STRCASECMP: u32 = 0x0041_aa88;

    /// `strcmp`.
    pub const STRCMP: u32 = 0x0041_65a8;

    pub const STRLEN: u32 = 0x0041_6810;

    pub const MEMSET: u32 = 0x003e_6448;

    pub const BE_GET_BE: u32 = 0x0014_dc80;

    pub const BE_GET_INTERFACE: u32 = 0x0014_dd58;

    pub const MENU_POP_PAGE: u32 = 0x002c_c460;

    pub const MENU_PUSH_PAGE: u32 = 0x002c_c3b8;

    pub const FE_NET_SEND: u32 = 0x0025_aae0;

    pub const MENU_DTOR_2: u32 = 0x002c_a280;

    pub const MENU_DTOR: u32 = 0x002c_aa80;

    pub const WORLD_GET: u32 = 0x0022_7f80;

    pub const MC_STATUS_TEXT: u32 = 0x0024_1e18;

    pub const RIDER_PREVIEW: u32 = 0x001a_0548;

    pub const RIDER_PREVIEW_BOLTS: u32 = 0x0019_fbe0;

    pub const BE_GET_INTERFACE_9: u32 = 0x0014_ad28;

    pub const HUD_SHOW_NUMBER_DELAYED: u32 = 0x0011_71a8;

    pub const SPATIAL_INSERT: u32 = 0x0032_91e0;

    pub const POSITION_MODIFIER_CTOR_3: u32 = 0x0035_6f68;

    pub const WORLD_PAINTER_2D: u32 = 0x002d_1be0;

    pub const UI_OBJECT_BY_HASH: u32 = 0x0039_d860;

    pub const BANK_MONITOR_ADD: u32 = 0x002a_dbf0;
}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Script engine: free-node list.

// ---------------------------------------------------------------------------
// Script engine: bindings.

// ---------------------------------------------------------------------------
// ScriptViewObj_Update.

// ---------------------------------------------------------------------------
// Script engine lookups.

// ---------------------------------------------------------------------------
// Script engine.

/// `void ScriptEngine_ListAdd(ScriptEngine *self, int index, void *cmd,
/// void *arg)` (0x278e20): append a command to list `index` (each list is
/// 0xcc bytes inside the array at `self+0x54c`).
pub fn script_engine_list_add(c: &mut Cpu) {
    /// The array of per-slot script lists.
    const LISTS: u32 = 0x54c;
    /// Size of one `ScriptList`.
    const LIST_SIZE: u32 = 0xcc;

    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = LIST_SIZE as u64;
        frame.save_ra(c, 0);
        c.mult(0, V1, A1, V0);
        c.g[A1][0] = c.g[A2][0];
        c.g[A0][0] = Addr(c.g[A0][0] as u32).off(LISTS).lw(c);
        c.g[A2][0] = c.g[A3][0];
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        callee::SCRIPT_LIST_ADD.call(c, 0x0027_8e44)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script engine accessors.

// ---------------------------------------------------------------------------
// Small register helpers.

/// The address `reg + off`.
#[inline(always)]
pub(crate) fn p_2(c: &Cpu, reg: usize, off: u32) -> u32 {
    abi::r32(c, reg).wrapping_add(off)
}

/// A `gp_5`-relative global address.
#[inline(always)]
pub(crate) fn gp_5(c: &Cpu, off: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Script engine.

/// `void ScriptEngine_OnSeqStart(ScriptEngine* e, ScriptList* list)`
/// (0x27a6b0): tell the listener a sequence started, and if the engine is not
/// in "stopped" mode (state 2) also notify the script list entry `r` of the
/// sequence table (`+0x54c`, `0xcc` bytes each).
pub fn script_engine_on_seq_start(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x40);
        sqsp(c, 17, 0x20);
        sqsp(c, 18, 0x10);
        c.g[S1][0] = c.g[A0][0];
        sqsp(c, 16, 0x30);
        frame.save_ra(c, 0);
        c.g[S2][0] = c.g[A1][0];
        callee::SEQ_LISTENER_ON_START.call(c, 0x0027_a6d0)?;
        c.g[V1][0] = Addr(p_4(r32(c, S1), 0x550)).lw(c);
        c.g[V0][0] = 2;
        let stopped = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = 0xcc;
        if !stopped {
            c.cycles += 10;
            c.g[S0][0] = Addr(p_4(r32(c, S1), 0x54c)).lw(c);
            c.mult(0, V0, V1, V0);
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S2][0];
            c.g[S0][0] = abi::addu(c.g[S0][0], c.g[V0][0]);
            callee::GET_SEQ_PROCESS_ID.call(c, 0x0027_a6f8)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[V0][0];
            c.g[A2][0] = c.g[S2][0];
            callee::SCRIPT_LIST_ON_SEQ_START.call(c, 0x0027_a708)?;
        }
        c.cycles += 6;
        lqsp(c, 16, 0x30);
        lqsp(c, 17, 0x20);
        lqsp(c, 18, 0x10);
        c.g[RA][0] = Addr(c.g[SP][0] as u32).ld(c);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = ra;
        Ok(())
    });
}

/// `lw` at `reg + off`.
#[inline(always)]
pub(crate) fn lw_at_2(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    Addr(r32(c, reg).wrapping_add(off)).lw(c)
}

/// `sw` at `reg + off`.
#[inline(always)]
pub(crate) fn sw_at(c: &mut Cpu, reg: usize, off: u32, v: u64) {
    let a = r32(c, reg).wrapping_add(off);
    c.sw(a, v);
}

/// `sx(x as u32)` of a register's low word.
#[inline(always)]
pub(crate) fn low(c: &Cpu, reg: usize) -> u64 {
    sx(r32(c, reg))
}

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script / music / replay / AI.

// ---------------------------------------------------------------------------
// Script tables and objects.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script objects.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script engine: spawn a chosen script.

// ---------------------------------------------------------------------------
// Script engine: binding filter.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// ScriptEngine_AddScriptObj (0x000027cea8).

// ---------------------------------------------------------------------------
// Script engine.

/// A virtual call: `vt = *(obj + 4)`, `fn = *(vt + slot + 4)`,
/// `this = obj + *(short *)(vt + slot)`, leaving `fn` in `a1` (the register
/// the original issues it from) and returning to `ret`.
#[inline]
pub(crate) fn call_slot(c: &mut Cpu, obj: u64, slot: u32, ret: u32) -> Flow {
    let vt = Addr((obj as u32).wrapping_add(4)).lw(c);
    c.g[V1][0] = vt;
    c.g[A0][0] = Addr((vt as u32).wrapping_add(slot)).lh(c);
    c.g[A1][0] = Addr((vt as u32).wrapping_add(slot + 4)).lw(c);
    let func = c.g[A1][0] as u32;
    c.g[A0][0] = sx((obj as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, func, ret)
}

/// Read track `index` of the sequencer channel `chan`.
#[inline]
pub(crate) fn channel_track(c: &mut Cpu, chan: u64, index: u32, ret: u32) -> Flow {
    c.g[A0][0] = chan;
    c.g[A1][0] = index as u64;
    callee::IN_SEQ_CHANNEL_GET_TRACK.call(c, ret)
}

// ---------------------------------------------------------------------------
// Script sequencer field readers.

/// `void ScriptCam_ReadSubjectFields(ScriptCam* self, float* out)`
/// (0x27c510): ten subject values; `out[i] = *track_i->v04()`.
pub fn script_cam_read_subject_fields(c: &mut Cpu) {
    guest(c, |c| {
        const RET: u32 = 0x0027_c544;
        c.cycles += 100;
        let f = Frame::open(c, 0x30);
        f.save(c, S0, 0x20);
        f.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        c.g[S1][0] = c.g[A1][0];
        f.save_ra(c, 0);
        for i in 0..9u32 {
            channel_track(c, c.g[S0][0], i, RET)?;
            let track = c.g[V0][0];
            call_slot(c, track, 0x20, RET)?;
            let src = c.g[V0][0] as u32;
            c.lwc1(0, src);
            c.swc1(0, (c.g[S1][0] as u32).wrapping_add(4 * i));
        }
        c.lq(16, f.at(c, 0x20));
        c.lq(17, f.at(c, 0x10));
        f.restore_ra(c, 0);
        f.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Script engine update (tick rate).

/// The callees of [`script_engine_update`].
mod engine_update_callee {
    use super::{ee, Callee};
    pub(super) const LIST_UPDATE: Callee = Callee {
        addr: 0x0027_6cc8,
        f: ee::s07::ScriptList_Update,
    };
    pub(super) const UPDATE_PROCESSES: Callee = Callee {
        addr: 0x0028_20b0,
        f: ee::s07::ScriptEngine_UpdateProcesses,
    };
    pub(super) const MOVIE_UPDATE: Callee = Callee {
        addr: 0x0028_3aa0,
        f: ee::s07::ScriptMovie_Update,
    };
    pub(super) const VIEW_UPDATE: Callee = Callee {
        addr: 0x0028_1100,
        f: ee::s07::ScriptViewObj_Update,
    };
    pub(super) const AUDIO_UPDATE: Callee = Callee {
        addr: 0x0028_0640,
        f: ee::s07::ScriptAudioObj_UpdateSounds,
    };
    pub(super) const CAN_SKIP: Callee = Callee {
        addr: 0x0027_7060,
        f: ee::s07::ScriptList_CanSkip,
    };
    pub(super) const GET_STATE: Callee = Callee {
        addr: 0x0027_6b98,
        f: ee::s07::ScriptList_GetState,
    };
    pub(super) const EXIT_SCRIPT_MODE: Callee = Callee {
        addr: 0x0027_bf90,
        f: ee::s07::ScriptEngine_ExitScriptMode,
    };
    pub(super) const IS_PAUSED: Callee = Callee {
        addr: 0x0027_7298,
        f: ee::s07::ScriptList_IsPaused,
    };
    pub(super) const SKIP_CURRENT: Callee = Callee {
        addr: 0x0027_6f48,
        f: ee::s07::ScriptList_SkipCurrent,
    };
}

/// `bool InputBinding_EvalBool(binding, id)` (through the function table).
const INPUT_EVAL_BOOL: u32 = 0x0032_0c48;
/// The skip button's input id.
const INPUT_SKIP: u64 = 0x6f;
/// `GetHashValue32(name)`, the UI state stack lookup, the HUD flag set/clear
/// (through the function table).
const HASH_VALUE32: u32 = 0x0031_7670;
const UI_STATE_FIND: u32 = 0x0039_f9d8;
const HUD_FLAG_SET: u32 = 0x001f_36c0;
const HUD_FLAG_CLEAR: u32 = 0x001f_36d8;

/// Script engine fields.
const ENGINE_LISTS_A: u32 = 0x54c;
const ENGINE_LISTS_B: u32 = 0x624;
const ENGINE_ACTIVE_LIST: u32 = 0x550;
/// Updates (60 Hz frames) before a running script may be skipped
/// (`GameStateEventSelect_Update` sets 30 so the press that started the
/// event cannot skip its intro).
const ENGINE_SKIP_DELAY: u32 = 0x554;

/// Where [`script_engine_update`] continues (its loop heads are resume
/// points of the original's dispatcher: an event at a back edge may unwind
/// the thread there).
#[derive(Clone, Copy)]
enum EngineStage {
    /// 0x278750: the two lists at +0x54c (s1 = offset, s0 = count left).
    ListsA,
    /// 0x278778: the two lists at +0x624.
    ListsB,
    /// 0x2787a8: the two view objects at +0x6d0 (s0 = object, s1 = count left).
    Views,
    /// 0x278810: the riders' skip buttons (s0 = rider slot, s1 = index,
    /// s3 = count, s4 = the active list).
    Riders,
    /// 0x278850: the active list's state, the HUD flag.
    State,
}

/// `void ScriptEngine_Update(ScriptEngine* self)` (0x278720): one update of
/// the script engine: its four script lists, the processes, the movie, the
/// two view objects and the script sounds; then, while a list is active
/// (+0x550 != 2), a rider pressing skip skips its current entry (once the
/// skip delay is over), the engine leaves script mode when the list stopped
/// playing, and the HUD flag follows the list's pause. The skip delay
/// (+0x554) counts down 60 Hz frames: above 60 Hz one per 60 Hz frame
/// (`tick::frame60_due`), so it lasts the same wall time.
pub fn script_engine_update(c: &mut Cpu) {
    use engine_update_callee as callee;
    const FRAME: Frame = Frame { size: 0x70 };
    guest(c, |c| {
        let mut stage = match c.pc {
            0x0027_8720 => {
                c.cycles += 12;
                let f = Frame::open(c, 0x70);
                f.save(c, S0, 0x60);
                f.save(c, S1, 0x50);
                c.g[S0][0] = 1;
                f.save(c, S2, 0x40);
                c.g[S1][0] = 0;
                f.save(c, S3, 0x30);
                c.g[S2][0] = c.g[A0][0];
                f.save(c, S4, 0x20);
                f.save(c, S5, 0x10);
                f.save_ra(c, 0);
                EngineStage::ListsA
            }
            0x0027_8750 => EngineStage::ListsA,
            0x0027_8778 => EngineStage::ListsB,
            0x0027_87a8 => EngineStage::Views,
            0x0027_8810 => EngineStage::Riders,
            0x0027_8850 => EngineStage::State,
            pc => {
                c.jump_out(pc, 0x0027_8720, 0x0027_8914);
                return Ok(());
            }
        };
        loop {
            stage = match stage {
                EngineStage::ListsA | EngineStage::ListsB => {
                    let (lists, head, ret) = match stage {
                        EngineStage::ListsA => (ENGINE_LISTS_A, 0x0027_8750, 0x0027_8760),
                        _ => (ENGINE_LISTS_B, 0x0027_8778, 0x0027_8788),
                    };
                    loop {
                        c.cycles += 6;
                        c.g[A0][0] = Addr(r32(c, S2).wrapping_add(lists)).lw(c);
                        c.g[S0][0] = sx(r32(c, S0).wrapping_sub(1));
                        c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, S1)));
                        callee::LIST_UPDATE.call(c, ret)?;
                        let more = (c.g[S0][0] as i64) >= 0;
                        c.g[S1][0] = sx(r32(c, S1).wrapping_add(0xcc));
                        if !more {
                            break;
                        }
                        if back_edge_unwinds(c, head) {
                            return Ok(());
                        }
                    }
                    if let EngineStage::ListsA = stage {
                        c.cycles += 4;
                        c.g[S3][0] = sx(r32(c, S2).wrapping_add(0x500));
                        c.g[S4][0] = sx(r32(c, S2).wrapping_add(0x92c));
                        c.g[S1][0] = 0;
                        c.g[S0][0] = 1;
                        EngineStage::ListsB
                    } else {
                        c.cycles += 6;
                        c.g[A0][0] = c.g[S2][0];
                        c.g[S0][0] = sx(r32(c, S2).wrapping_add(0x6d0));
                        callee::UPDATE_PROCESSES.call(c, 0x0027_879c)?;
                        c.g[S1][0] = 1;
                        c.g[A0][0] = c.g[S3][0];
                        callee::MOVIE_UPDATE.call(c, 0x0027_87a8)?;
                        EngineStage::Views
                    }
                }
                EngineStage::Views => {
                    loop {
                        c.cycles += 5;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[S1][0] = sx(r32(c, S1).wrapping_sub(1));
                        callee::VIEW_UPDATE.call(c, 0x0027_87b4)?;
                        let more = (c.g[S1][0] as i64) >= 0;
                        c.g[S0][0] = sx(r32(c, S0).wrapping_add(0x120));
                        if !more {
                            break;
                        }
                        if back_edge_unwinds(c, 0x0027_87a8) {
                            return Ok(());
                        }
                    }
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S4][0];
                    callee::AUDIO_UPDATE.call(c, 0x0027_87c4)?;
                    c.g[A1][0] = Addr(r32(c, S2).wrapping_add(ENGINE_ACTIVE_LIST)).lw(c);
                    c.g[V0][0] = 2;
                    let idle = c.g[A1][0] == c.g[V0][0];
                    c.g[V0][0] = 0xcc;
                    if idle {
                        c.cycles += 1;
                        c.g[V0][0] = Addr(r32(c, S2).wrapping_add(ENGINE_SKIP_DELAY)).lw(c);
                        return script_engine_update_leave(c, FRAME);
                    }
                    // The active list; can its current entry be skipped?
                    c.cycles += 8;
                    c.g[V1][0] = Addr(r32(c, S2).wrapping_add(ENGINE_LISTS_A)).lw(c);
                    c.mult(0, V0, A1, V0);
                    c.g[S5][0] = 0x4a_0000;
                    c.g[S4][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
                    c.g[A0][0] = c.g[S4][0];
                    callee::CAN_SKIP.call(c, 0x0027_87ec)?;
                    let skippable = c.g[V0][0] != 0;
                    c.g[V1][0] = Addr(gp(c, -0x848)).lw(c);
                    if !skippable {
                        EngineStage::State
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x84)).lw(c);
                        c.g[V0][0] = Addr(r32(c, V0).wrapping_add(0xc)).lw(c);
                        c.g[S3][0] = Addr(r32(c, V0).wrapping_add(0x7c)).lw(c);
                        let none = (c.g[S3][0] as i64) <= 0;
                        c.g[S1][0] = 0;
                        if none {
                            EngineStage::State
                        } else {
                            c.cycles += 2;
                            c.g[S0][0] = sx(r32(c, V0).wrapping_add(0x40));
                            EngineStage::Riders
                        }
                    }
                }
                EngineStage::Riders => {
                    // A rider with an input map, once the skip delay is over,
                    // pressing skip.
                    c.cycles += 6;
                    c.g[V0][0] = Addr(r32(c, S0)).lw(c);
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0xdf0)).lw(c);
                    c.g[V1][0] = Addr(r32(c, A0)).lw(c);
                    c.g[V0][0] = Addr(r32(c, V1)).lw(c);
                    let mut pressed = false;
                    if c.g[V0][0] != 0 {
                        c.cycles += 3;
                        c.g[V0][0] = Addr(r32(c, S2).wrapping_add(ENGINE_SKIP_DELAY)).lw(c);
                        if c.g[V0][0] == 0 {
                            c.cycles += 4;
                            c.g[A1][0] = INPUT_SKIP;
                            call_ptr(c, INPUT_EVAL_BOOL, 0x0027_883c)?;
                            pressed = c.g[V0][0] != 0;
                        }
                    }
                    c.g[S1][0] = sx(r32(c, S1).wrapping_add(1));
                    if pressed {
                        c.cycles += 4;
                        c.g[A0][0] = c.g[S4][0];
                        callee::SKIP_CURRENT.call(c, 0x0027_88c8)?;
                        if back_edge_unwinds(c, 0x0027_8850) {
                            return Ok(());
                        }
                        EngineStage::State
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S3][0] as i64)) as u64;
                        let more = c.g[V0][0] != 0;
                        c.g[S0][0] = sx(r32(c, S0).wrapping_add(4));
                        if !more {
                            EngineStage::State
                        } else {
                            if back_edge_unwinds(c, 0x0027_8810) {
                                return Ok(());
                            }
                            EngineStage::Riders
                        }
                    }
                }
                EngineStage::State => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S4][0];
                    callee::GET_STATE.call(c, 0x0027_8858)?;
                    c.g[V1][0] = 3;
                    let playing = c.g[V0][0] == c.g[V1][0];
                    c.g[V1][0] = Addr(gp(c, -0x848)).lw(c);
                    if !playing {
                        c.cycles += 3;
                        c.g[A0][0] = c.g[S2][0];
                        callee::EXIT_SCRIPT_MODE.call(c, 0x0027_886c)?;
                        c.g[V1][0] = Addr(gp(c, -0x848)).lw(c);
                    }
                    // The HUD flag (when the HUD state is on the UI stack).
                    c.cycles += 10;
                    c.g[A0][0] = sx(r32(c, S5).wrapping_add(0x34a0));
                    c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x84)).lw(c);
                    c.g[S0][0] = Addr(r32(c, V0).wrapping_add(0x48)).lw(c);
                    c.g[S0][0] = sx(r32(c, S0).wrapping_add(0x18));
                    call_ptr(c, HASH_VALUE32, 0x0027_8884)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, UI_STATE_FIND, 0x0027_8890)?;
                    if c.g[V0][0] != 0 {
                        c.cycles += 4;
                        c.g[A0][0] = c.g[S4][0];
                        callee::IS_PAUSED.call(c, 0x0027_88a0)?;
                        let paused = c.g[V0][0] != 0;
                        c.g[V1][0] = Addr(gp(c, -0x848)).lw(c);
                        c.g[A1][0] = 1;
                        if paused {
                            c.cycles += 6;
                            c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x84)).lw(c);
                            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x94)).lw(c);
                            call_ptr(c, HUD_FLAG_SET, 0x0027_88b8)?;
                        } else {
                            c.cycles += 4;
                            c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x84)).lw(c);
                            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x94)).lw(c);
                            call_ptr(c, HUD_FLAG_CLEAR, 0x0027_88e0)?;
                            c.cycles += 1;
                        }
                    }
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(ENGINE_SKIP_DELAY)).lw(c);
                    return script_engine_update_leave(c, FRAME);
                }
            };
        }
    })
}

/// [`script_engine_update`]'s end (0x2788e4, v0 = the skip delay): the delay
/// goes down by one 60 Hz frame (above 60 only on a 60 Hz frame of its own),
/// then the epilogue.
fn script_engine_update_leave(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 2;
    let delay = c.g[V0][0];
    c.g[V0][0] = sx((delay as u32).wrapping_sub(1));
    if (delay as i64) > 0 {
        c.cycles += 1;
        let field = r32(c, S2).wrapping_add(ENGINE_SKIP_DELAY);
        let left = if crate::tick::frame60_due(c, field, delay as u32) {
            (delay as u32).wrapping_sub(1)
        } else {
            delay as u32
        };
        Addr(field).sw(c, sx(left));
        crate::tick::frame60_ran(c, field, left);
    }
    c.cycles += 9;
    frame.restore(c, S0, 0x60);
    frame.restore(c, S1, 0x50);
    frame.restore(c, S2, 0x40);
    frame.restore(c, S3, 0x30);
    frame.restore(c, S4, 0x20);
    frame.restore(c, S5, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------- ScriptAudioObj_UpdateSounds

// ---------------------------------------------------------------------------
// ScriptEngine_PollAsyncLoads (0x278918)

pub(crate) mod rider_activate_callee {}

// ------------------------------------------------ ScriptRider_ReadFields

// ---------------------------------------------------------------------------
// ScriptEngine_GetTargetPose (0x27a0d8)

/// `void ScriptEngine_GetTargetPose(self, int id, obj, float* pos, int* flag,
/// float* pitch, float* yaw)` (0x27a0d8): the position and orientation a
/// script camera/object aims at, by target id. Clears `flag`, `pitch`,
/// `yaw` and sets `pos = (0, 0, 0, 1)`, then (jump table at `0x481d00`,
/// ids 1-60):
/// - 40-60: the rider `id - 40` (`ScriptEngine_GetRiderPose`);
/// - 1-18: the start point of rider `id + 2` (`GetRiderPathPose`);
/// - 19-39 and 20-22: a locator by kind (`ScriptEngine_GetLocatorPose`, kind
///   0-11, category 50 or 43 for the `ScriptData_GetInfo` objects), most of
///   them dropped onto the ground (`pos.z` from the BXNash collision probe
///   `0x3369d8`), 25 first lowering `pos.z` by 1000, 20-22 using the
///   offsets of the static table at `0x4d3680` (built on first use).
/// Written register for register (the jump table and its shared tails keep
/// the generated block structure).
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unused_mut,
    unreachable_code,
    unused_parens
)]
// ---------------------------------------------------------------------------
// Small leaves and wrappers.

// ---------------------------------------------------------------------------
// ScriptEngine_IsObjBoundToProcess.

// ---------------------------------------------------------------------------
// ScriptEngine_GetTargetObject.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]

/// `base + off` as a 32-bit guest address.
#[inline(always)]
pub(crate) fn oc428_at(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}

/// Copy 16 bytes from `src` to `dst` with two unaligned doubleword pairs
/// (`ldl/ldr` into `lo` and `hi`, then `sdl/sdr`).
#[inline(always)]
pub(crate) fn oc428_copy16(c: &mut Cpu, src: u32, dst: u32, lo: usize, hi: usize) {
    c.ldl(lo, src.wrapping_add(0x7));
    c.ldr(lo, src);
    c.ldl(hi, src.wrapping_add(0xf));
    c.ldr(hi, src.wrapping_add(0x8));
    c.sdl(lo, dst.wrapping_add(0x7));
    c.sdr(lo, dst);
    c.sdl(hi, dst.wrapping_add(0xf));
    c.sdr(hi, dst.wrapping_add(0x8));
}

/// `ScriptEngine_GetTransitionTarget` jump-table entries (the code
/// addresses the table at 0x481df0 holds for the transition types).
pub(crate) const TRANSITION_FADE: u32 = 0x0027_a51c;

pub(crate) const TRANSITION_WIPE_LEFT: u32 = 0x0027_a550;

pub(crate) const TRANSITION_WIPE_RIGHT: u32 = 0x0027_a568;

pub(crate) const TRANSITION_WIPE_UP: u32 = 0x0027_a58c;

pub(crate) const TRANSITION_WIPE_DOWN: u32 = 0x0027_a5b0;

pub(crate) const TRANSITION_WIPE_RANDOM: u32 = 0x0027_a5d4;

pub(crate) const TRANSITION_WHITE_FADE: u32 = 0x0027_a5f0;

pub(crate) const TRANSITION_NONE: u32 = 0x0027_a654;

/// `TransitionEffect* ScriptEngine_GetTransitionTarget(ScriptEngine*, int
/// type, int mode)` (0x27a4a0): build a transition effect object for the
/// script's transition `type` (0 and 8: none, 1: fade, 2-5: wipes in four
/// directions, 6: random wipe, 7: white fade). The colour is red
/// (1,0,0,0) for `mode` 0, white (1,1,1,1) for `mode` 1, and the stack's
/// previous contents otherwise. The type is dispatched through the jump
/// table at 0x481df0 (read from RAM like the original: an unknown target
/// leaves the function through `jump_out`).
pub fn script_engine_get_transition_target(c: &mut Cpu) {
    if c.pc != 0x0027_a4a0 {
        return script_engine_get_transition_target_resume(c);
    }
    guest(c, |c| {
        c.cycles += 4;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        let mode_zero = c.g[A2][0] == 0;
        frame.save_ra(c, 0x20);
        // The colour lives at sp .. sp + 0x10; the effect gets a copy at sp + 0x10.
        let color = frame.at(c, 0);
        if mode_zero {
            // Red: (1, 0, 0, 0).
            c.cycles += 7;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 0);
            c.sw(color + 4, 0);
            c.swc1(0, color);
            c.sw(color + 8, 0);
            c.sw(color + 0xc, 0);
            c.cycles += 1;
            c.g[V0][0] = (c.g[A1][0] < 9) as u64;
        } else {
            c.cycles += 3;
            c.g[V0][0] = 1;
            let white = c.g[A2][0] == c.g[V0][0];
            c.g[V0][0] = (c.g[A1][0] < 9) as u64;
            if white {
                // White: (1, 1, 1, 1).
                c.cycles += 6;
                c.g[AT][0] = 0x3f80_0000;
                c.mtc1(1, 0);
                c.swc1(0, color + 0xc);
                c.swc1(0, color);
                c.swc1(0, color + 4);
                c.swc1(0, color + 8);
                c.cycles += 1;
                c.g[V0][0] = (c.g[A1][0] < 9) as u64;
            } else {
                c.cycles += 2;
            }
        }
        // `done` (0x27a65c): the result is in v0 and s0 restored. `tail`
        // (0x27a658) adds one cycle and restores s0; `none` returns 0.
        'done: {
            'tail: {
                'none: {
                    c.cycles += 2;
                    let known = c.g[V0][0] != 0;
                    c.g[V0][0] = 0x48_0000;
                    if !known {
                        break 'none;
                    }
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1df0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let target = c.g[A0][0] as u32;
                    match target {
                        TRANSITION_FADE | TRANSITION_WHITE_FADE => {
                            if target == TRANSITION_FADE {
                                c.cycles += 13;
                                c.g[A0][0] = 0x14;
                                call_ptr(c, 0x002e_4ce8, 0x0027_a524)?;
                                c.g[S0][0] = c.g[V0][0];
                                oc428_copy16(c, color, color + 0x10, V0, V1);
                                c.g[A0][0] = c.g[S0][0];
                            } else {
                                c.cycles += 10;
                                c.g[A0][0] = 0x14;
                                call_ptr(c, 0x002e_4ce8, 0x0027_a5f8)?;
                                c.g[AT][0] = 0x3f80_0000;
                                c.mtc1(1, 0);
                                c.g[S0][0] = c.g[V0][0];
                                c.g[A0][0] = c.g[S0][0];
                                c.swc1(0, color + 0x1c);
                                c.swc1(0, color + 0x10);
                                c.swc1(0, color + 0x14);
                                c.swc1(0, color + 0x18);
                            }
                            // The fade effect: constructor, vtable, colour.
                            c.cycles += 15;
                            call_ptr(c, 0x002e_4d70, 0x0027_a620)?;
                            c.g[V1][0] = 0x49_0000;
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x7f40));
                            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
                            let s0 = c.g[S0][0] as u32;
                            oc428_copy16(c, color + 0x10, s0 + 4, 6, V1);
                            c.g[V0][0] = c.g[S0][0];
                            break 'tail;
                        }
                        TRANSITION_WIPE_LEFT | TRANSITION_WIPE_RIGHT => {
                            let (alloc_ret, dir) = if target == TRANSITION_WIPE_LEFT {
                                c.cycles += 6;
                                (0x0027_a558, u64::MAX)
                            } else {
                                c.cycles += 5;
                                (0x0027_a570, 1)
                            };
                            c.g[A0][0] = 0x1c;
                            call_ptr(c, 0x002e_4ce8, alloc_ret)?;
                            c.g[A0][0] = c.g[V0][0];
                            c.g[A1][0] = c.g[SP][0];
                            c.g[A2][0] = dir;
                            // Horizontal wipe: (dir, 0).
                            c.cycles += 4;
                            c.g[A3][0] = 0;
                            call_ptr(c, 0x002e_bba8, 0x0027_a584)?;
                            frame.restore(c, S0, 0x30);
                            break 'done;
                        }
                        TRANSITION_WIPE_UP | TRANSITION_WIPE_DOWN => {
                            let (alloc_ret, wipe_ret, dir) = if target == TRANSITION_WIPE_UP {
                                (0x0027_a594, 0x0027_a5a8, u64::MAX)
                            } else {
                                (0x0027_a5b8, 0x0027_a5cc, 1)
                            };
                            // Vertical wipe: (0, dir).
                            c.cycles += 9;
                            c.g[A0][0] = 0x1c;
                            call_ptr(c, 0x002e_4ce8, alloc_ret)?;
                            c.g[A0][0] = c.g[V0][0];
                            c.g[A1][0] = c.g[SP][0];
                            c.g[A2][0] = 0;
                            c.g[A3][0] = dir;
                            call_ptr(c, 0x002e_bba8, wipe_ret)?;
                            frame.restore(c, S0, 0x30);
                            break 'done;
                        }
                        TRANSITION_WIPE_RANDOM => {
                            c.cycles += 7;
                            c.g[A0][0] = 0x1c;
                            call_ptr(c, 0x002e_4ce8, 0x0027_a5dc)?;
                            c.g[A0][0] = c.g[V0][0];
                            c.g[A1][0] = c.g[SP][0];
                            call_ptr(c, 0x002e_be20, 0x0027_a5e8)?;
                            frame.restore(c, S0, 0x30);
                            break 'done;
                        }
                        TRANSITION_NONE => break 'none,
                        _ => {
                            c.jump_out(target, 0x0027_a4a0, 0x0027_a668);
                            return Ok(());
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = 0;
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x30);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// Native resume of `script_engine_get_transition_target` (converted from the `entries` body): any entry
/// other than 0x0027a4a0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_engine_get_transition_target_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0027a4a0 => {
                    c.cycles += 4;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[A2][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    if t {
                        pc = 0x0027a4c4;
                        continue;
                    }
                    pc = 0x0027a4b0;
                    continue;
                }
                0x0027a4b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[A2][0] == c.g[V0][0];
                    c.g[V0][0] = (c.g[A1][0] < 0x9u64) as u64;
                    if t {
                        pc = 0x0027a4e0;
                        continue;
                    }
                    pc = 0x0027a4bc;
                    continue;
                }
                0x0027a4bc => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x0027a4fc;
                        continue;
                    }
                    pc = 0x0027a4c4;
                    continue;
                }
                0x0027a4c4 => {
                    c.cycles += 7;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4), 0u64);
                    c.swc1(0, c.g[SP][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0u64);
                    if t {
                        pc = 0x0027a4f8;
                        continue;
                    }
                    pc = 0x0027a4e0;
                    continue;
                }
                0x0027a4e0 => {
                    c.cycles += 6;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(0, c.g[SP][0] as u32);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x8));
                    pc = 0x0027a4f8;
                    continue;
                }
                0x0027a4f8 => {
                    c.cycles += 1;
                    c.g[V0][0] = (c.g[A1][0] < 0x9u64) as u64;
                    pc = 0x0027a4fc;
                    continue;
                }
                0x0027a4fc => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x0027a654;
                        continue;
                    }
                    pc = 0x0027a504;
                    continue;
                }
                0x0027a504 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1df0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0027a51c => {
                    c.cycles += 13;
                    c.g[RA][0] = sx(0x0027a524);
                    c.g[A0][0] = 0x14;
                    call_ptr(c, 0x002e4ce8, 0x0027a524)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[SP][0] as u32);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x17));
                    c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x1f));
                    c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x18));
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0027a618;
                        continue;
                    }
                    pc = 0x0027a550;
                    continue;
                }
                0x0027a550 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0027a558);
                    c.g[A0][0] = 0x1c;
                    call_ptr(c, 0x002e4ce8, 0x0027a558)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[SP][0];
                    let t = true;
                    c.g[A2][0] = 0xffffffffffffffff;
                    if t {
                        pc = 0x0027a57c;
                        continue;
                    }
                    pc = 0x0027a568;
                    continue;
                }
                0x0027a568 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x0027a570);
                    c.g[A0][0] = 0x1c;
                    call_ptr(c, 0x002e4ce8, 0x0027a570)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0x1;
                    pc = 0x0027a57c;
                    continue;
                }
                0x0027a57c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027a584);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x002ebba8, 0x0027a584)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x0027a65c;
                        continue;
                    }
                    pc = 0x0027a58c;
                    continue;
                }
                0x0027a58c => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x0027a594);
                    c.g[A0][0] = 0x1c;
                    call_ptr(c, 0x002e4ce8, 0x0027a594)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0027a5a8);
                    c.g[A3][0] = 0xffffffffffffffff;
                    call_ptr(c, 0x002ebba8, 0x0027a5a8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x0027a65c;
                        continue;
                    }
                    pc = 0x0027a5b0;
                    continue;
                }
                0x0027a5b0 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x0027a5b8);
                    c.g[A0][0] = 0x1c;
                    call_ptr(c, 0x002e4ce8, 0x0027a5b8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0027a5cc);
                    c.g[A3][0] = 0x1;
                    call_ptr(c, 0x002ebba8, 0x0027a5cc)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x0027a65c;
                        continue;
                    }
                    pc = 0x0027a5d4;
                    continue;
                }
                0x0027a5d4 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x0027a5dc);
                    c.g[A0][0] = 0x1c;
                    call_ptr(c, 0x002e4ce8, 0x0027a5dc)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0027a5e8);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x002ebe20, 0x0027a5e8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x0027a65c;
                        continue;
                    }
                    pc = 0x0027a5f0;
                    continue;
                }
                0x0027a5f0 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x0027a5f8);
                    c.g[A0][0] = 0x14;
                    call_ptr(c, 0x002e4ce8, 0x0027a5f8)?;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x18));
                    pc = 0x0027a618;
                    continue;
                }
                0x0027a618 => {
                    c.cycles += 15;
                    c.g[RA][0] = sx(0x0027a620);
                    call_ptr(c, 0x002e4d70, 0x0027a620)?;
                    c.g[V1][0] = 0x490000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x7f40));
                    c.sw(c.g[S0][0] as u32, c.g[V1][0]);
                    c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x17));
                    c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x1f));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.sdl(6, (c.g[S0][0] as u32).wrapping_add(0xb));
                    c.sdr(6, (c.g[S0][0] as u32).wrapping_add(0x4));
                    c.sdl(3, (c.g[S0][0] as u32).wrapping_add(0x13));
                    c.sdr(3, (c.g[S0][0] as u32).wrapping_add(0xc));
                    let t = true;
                    c.g[V0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0027a658;
                        continue;
                    }
                    pc = 0x0027a654;
                    continue;
                }
                0x0027a654 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x0027a658;
                    continue;
                }
                0x0027a658 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    pc = 0x0027a65c;
                    continue;
                }
                0x0027a65c => {
                    c.cycles += 3;
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0027a4a0, 0x0027a668);
                    return Ok(());
                }
            }
        }
    });
}

/// `ScriptEngine_ChooseScript` offsets: the category filter table header
/// (`+0x53c`), its table of (count, scripts) pairs (`+0x540`) and the master
/// table of 0xc-byte entries whose first word is the priority (`+0x530`).
pub(crate) const SCRIPT_ENGINE_FILTER_HEADER: u32 = 0x53c;

pub(crate) const SCRIPT_ENGINE_FILTER_TABLE: u32 = 0x540;

pub(crate) const SCRIPT_ENGINE_MASTER_TABLE: u32 = 0x530;

/// `Script* ScriptEngine_ChooseScript(ScriptEngine* self, int category)`
/// (0x27b0c0): pick a script of a category for the current game state.
/// Evaluates the 21 choice flags (`ScriptEngine_EvalChoiceParams`), then
/// scans the category's scripts (0x30 bytes: id, then 21 halfword masks at
/// `+4`): a script qualifies when every non-zero mask has a bit set in the
/// matching flag word; only the best (lowest) priority of the master table is
/// kept (a new best resets the list, ties append). The winner is one of the
/// candidates, chosen with `Rand_NextMain() % n`, or 0. The candidate list
/// (100 pointers) is a temporary named allocation.
///
/// The generated body is a `pc` dispatcher whose loop heads (0x27b160,
/// 0x27b190, 0x27b194) are resume points: entered anywhere else, this
/// runs the generated body.
pub fn script_engine_choose_script(c: &mut Cpu) {
    if c.pc != 0x0027_b0c0 {
        return script_engine_choose_script_resume(c);
    }
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S1, 0xa0);
        frame.save(c, S0, 0xb0);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S2, 0x90);
        frame.save(c, S3, 0x80);
        frame.save(c, S4, 0x70);
        frame.save_ra(c, 0x60);
        c.g[V0][0] = c.lw(oc428_at(c.g[S1][0], SCRIPT_ENGINE_FILTER_HEADER));
        let no_filter = c.g[V0][0] == 0;
        c.g[S3][0] = sx((c.g[A1][0] as u32) << 3);
        'epilogue: {
            'no_script: {
                if no_filter {
                    break 'no_script;
                }
                c.cycles += 5;
                c.g[V0][0] = c.lw(oc428_at(c.g[S1][0], SCRIPT_ENGINE_FILTER_TABLE));
                c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                c.g[A1][0] = c.g[SP][0];
                if c.g[V1][0] == 0 {
                    break 'no_script;
                }
                // The 21 choice flags go to sp[0..21].
                c.cycles += 17;
                c.g[A0][0] = c.g[S1][0];
                Callee {
                    addr: 0x0027_bdb8,
                    f: ee::s07::ScriptEngine_EvalChoiceParams,
                }
                .call(c, 0x0027_b110)?;
                c.g[S4][0] = 0xffff; // best priority so far
                c.g[A1][0] = 0x48_0000;
                c.g[A0][0] = 0x190;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1ea0));
                c.g[A2][0] = 0x100;
                c.g[A3][0] = 0;
                c.g[S0][0] = 0; // candidates
                call_ptr(c, 0x0031_7e30, 0x0027_b130)?;
                c.g[S2][0] = c.g[V0][0]; // candidate list
                c.g[V1][0] = 0;
                c.g[V0][0] = c.lw(oc428_at(c.g[S1][0], SCRIPT_ENGINE_FILTER_TABLE));
                c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A1][0] = c.lw(c.g[V0][0] as u32); // script count
                let empty = (c.g[A1][0] as i64) <= 0;
                c.g[T4][0] = c.lw(oc428_at(c.g[V0][0], 4)); // scripts
                if !empty {
                    c.cycles += 5;
                    c.g[T7][0] = c.lw(oc428_at(c.g[S1][0], SCRIPT_ENGINE_MASTER_TABLE));
                    c.g[T6][0] = 0x30;
                    c.g[T5][0] = 0xc;
                    c.mult(0, V0, V1, T6);
                    'scripts: loop {
                        c.cycles += 9;
                        c.g[T3][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
                        c.g[T1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T4][0] as u32));
                        c.g[V0][0] = c.lw(c.g[T1][0] as u32); // script id
                        c.mult(0, V1, V0, T5);
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T7][0] as u32));
                        c.g[T0][0] = c.lw(c.g[V0][0] as u32); // priority
                        let worse = (c.g[S4][0] as i64) < (c.g[T0][0] as i64);
                        c.g[V1][0] = c.g[T3][0];
                        if !worse {
                            c.cycles += 3;
                            c.g[T2][0] = 0;
                            c.g[A3][0] = 0;
                            // The 21 masks against the flags.
                            'masks: loop {
                                c.cycles += 3;
                                c.g[V0][0] = ((c.g[A3][0] as i64) < 21) as u64;
                                let all_pass = c.g[V0][0] == 0;
                                c.g[V0][0] = sx((c.g[A3][0] as u32) << 1);
                                if all_pass {
                                    break 'masks;
                                }
                                c.cycles += 4;
                                c.g[V0][0] =
                                    sx((c.g[T1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[A2][0] = c.lh(oc428_at(c.g[V0][0], 4));
                                let no_mask = c.g[A2][0] == 0;
                                c.g[V0][0] = sx((c.g[A3][0] as u32) << 2);
                                if no_mask {
                                    if event_due(c) && back_edge_unwinds(c, 0x0027_b190) {
                                        return Ok(());
                                    }
                                    c.cycles += 1;
                                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(1));
                                    continue 'masks;
                                }
                                c.cycles += 5;
                                c.g[A0][0] =
                                    sx((c.g[SP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                c.g[V1][0] &= c.g[A2][0];
                                if c.g[V1][0] != 0 {
                                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(1));
                                    if back_edge_unwinds(c, 0x0027_b194) {
                                        return Ok(());
                                    }
                                    continue 'masks;
                                }
                                c.cycles += 1;
                                c.g[T2][0] = 1; // this script fails
                                break 'masks;
                            }
                            c.cycles += 2;
                            let failed = c.g[T2][0] != 0;
                            c.g[V1][0] = c.g[T3][0];
                            if !failed {
                                c.cycles += 3;
                                c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[S4][0] as i64)) as u64;
                                let not_better = c.g[V0][0] == 0;
                                c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                                if !not_better {
                                    // A better priority: restart the candidate list.
                                    c.cycles += 3;
                                    c.g[S4][0] = c.g[T0][0];
                                    c.g[S0][0] = 0;
                                    c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                                }
                                c.cycles += 4;
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(1));
                                c.sw(c.g[V0][0] as u32, c.g[T1][0]);
                                c.g[V1][0] = c.g[T3][0];
                            }
                        }
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A1][0] as i64)) as u64;
                        let more = c.g[V0][0] != 0;
                        c.mult(0, V0, V1, T6);
                        if more {
                            if event_due(c) && back_edge_unwinds(c, 0x0027_b160) {
                                return Ok(());
                            }
                            continue 'scripts;
                        }
                        break 'scripts;
                    }
                }
                // Pick one of the candidates at random.
                c.cycles += 2;
                if c.g[S0][0] == 0 {
                    c.g[S0][0] = 0;
                } else {
                    c.cycles += 5;
                    call_ptr(c, 0x0031_77f0, 0x0027_b214)?;
                    c.divu(0, V0, S0);
                    c.cycles += 4;
                    c.g[V1][0] = c.hi[0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[S0][0] = c.lw(c.g[V1][0] as u32);
                }
                c.cycles += 2;
                let no_list = c.g[S2][0] == 0;
                c.g[V0][0] = c.g[S0][0];
                if !no_list {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x0031_7e98, 0x0027_b240)?;
                    c.g[V0][0] = c.g[S0][0];
                }
                break 'epilogue;
            }
            // 0x27b100: nothing to choose from.
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
        // 0x27b244: epilogue.
        c.cycles += 8;
        frame.restore(c, S0, 0xb0);
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore_ra(c, 0x60);
        frame.close(c);
        Ok(())
    })
}

/// Native resume of `script_engine_choose_script` (converted from the `generated` body): any entry
/// other than 0x0027b0c0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_engine_choose_script_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0027b0c0 => {
                    c.cycles += 11;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x53c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[A1][0] as u32) << 3);
                    if t {
                        pc = 0x0027b100;
                        continue;
                    }
                    pc = 0x0027b0ec;
                    continue;
                }
                0x0027b0ec => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x540));
                    c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = c.g[V1][0] != 0u64;
                    c.g[A1][0] = c.g[SP][0];
                    if t {
                        pc = 0x0027b108;
                        continue;
                    }
                    pc = 0x0027b100;
                    continue;
                }
                0x0027b100 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0027b244;
                        continue;
                    }
                    pc = 0x0027b108;
                    continue;
                }
                0x0027b108 => {
                    c.cycles += 17;
                    c.g[RA][0] = sx(0x0027b110);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0027bdb8,
                        f: ee::s07::ScriptEngine_EvalChoiceParams,
                    }
                    .call(c, 0x0027b110)?;
                    c.g[S4][0] = 0xffff;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x190;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1ea0));
                    c.g[A2][0] = 0x100;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0027b130);
                    c.g[S0][0] = 0u64;
                    call_ptr(c, 0x00317e30, 0x0027b130)?;
                    c.g[S2][0] = c.g[V0][0];
                    c.g[V1][0] = 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x540));
                    c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                    let t = (c.g[A1][0] as i64) <= 0;
                    c.g[T4][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0027b204;
                        continue;
                    }
                    pc = 0x0027b14c;
                    continue;
                }
                0x0027b14c => {
                    c.cycles += 5;
                    c.g[T7][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x530));
                    c.g[T6][0] = 0x30;
                    c.g[T5][0] = 0xc;
                    c.mult(0, 2, 3, 14);
                    pc = 0x0027b160;
                    continue;
                }
                0x0027b160 => {
                    c.cycles += 9;
                    c.g[T3][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.g[T1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T4][0] as u32));
                    c.g[V0][0] = c.lw(c.g[T1][0] as u32);
                    c.mult(0, 3, 2, 13);
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T7][0] as u32));
                    c.g[T0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V1][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    let t = c.g[V1][0] != 0u64;
                    c.g[V1][0] = c.g[T3][0];
                    if t {
                        pc = 0x0027b1f8;
                        continue;
                    }
                    pc = 0x0027b184;
                    continue;
                }
                0x0027b184 => {
                    c.cycles += 3;
                    c.g[T2][0] = 0u64;
                    let t = true;
                    c.g[A3][0] = 0u64;
                    if t {
                        pc = 0x0027b194;
                        continue;
                    }
                    pc = 0x0027b190;
                    continue;
                }
                0x0027b190 => {
                    c.cycles += 1;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                    pc = 0x0027b194;
                    continue;
                }
                0x0027b194 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A3][0] as i64) < 21i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[A3][0] as u32) << 1);
                    if t {
                        pc = 0x0027b1c8;
                        continue;
                    }
                    pc = 0x0027b1a0;
                    continue;
                }
                0x0027b1a0 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A2][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = c.g[A2][0] == 0u64;
                    c.g[V0][0] = sx((c.g[A3][0] as u32) << 2);
                    if t {
                        if back_edge_unwinds(c, 0x0027b190) {
                            return Ok(());
                        }
                        pc = 0x0027b190;
                        continue;
                    }
                    pc = 0x0027b1b0;
                    continue;
                }
                0x0027b1b0 => {
                    c.cycles += 5;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V1][0] = c.g[V1][0] & c.g[A2][0];

                    if c.g[V1][0] != 0u64 {
                        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                        if back_edge_unwinds(c, 0x0027b194) {
                            return Ok(());
                        }
                        pc = 0x0027b194;
                        continue;
                    }
                    pc = 0x0027b1c4;
                    continue;
                }
                0x0027b1c4 => {
                    c.cycles += 1;
                    c.g[T2][0] = 0x1;
                    pc = 0x0027b1c8;
                    continue;
                }
                0x0027b1c8 => {
                    c.cycles += 2;
                    let t = c.g[T2][0] != 0u64;
                    c.g[V1][0] = c.g[T3][0];
                    if t {
                        pc = 0x0027b1f8;
                        continue;
                    }
                    pc = 0x0027b1d0;
                    continue;
                }
                0x0027b1d0 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[S4][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                    if t {
                        pc = 0x0027b1e8;
                        continue;
                    }
                    pc = 0x0027b1dc;
                    continue;
                }
                0x0027b1dc => {
                    c.cycles += 3;
                    c.g[S4][0] = c.g[T0][0];
                    c.g[S0][0] = 0u64;
                    c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                    pc = 0x0027b1e8;
                    continue;
                }
                0x0027b1e8 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.sw(c.g[V0][0] as u32, c.g[T1][0]);
                    c.g[V1][0] = c.g[T3][0];
                    pc = 0x0027b1f8;
                    continue;
                }
                0x0027b1f8 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.mult(0, 2, 3, 14);
                    if t {
                        if back_edge_unwinds(c, 0x0027b160) {
                            return Ok(());
                        }
                        pc = 0x0027b160;
                        continue;
                    }
                    pc = 0x0027b204;
                    continue;
                }
                0x0027b204 => {
                    c.cycles += 2;

                    if c.g[S0][0] == 0u64 {
                        c.g[S0][0] = 0u64;
                        pc = 0x0027b230;
                        continue;
                    }
                    pc = 0x0027b20c;
                    continue;
                }
                0x0027b20c => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x0027b214);
                    call_ptr(c, 0x003177f0, 0x0027b214)?;
                    c.divu(0, 2, 16);

                    if c.g[S0][0] == 0u64 {
                        pc = 0x0027b220;
                        continue;
                    }
                    pc = 0x0027b220;
                    continue;
                }
                0x0027b220 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.hi[0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[S0][0] = c.lw(c.g[V1][0] as u32);
                    pc = 0x0027b230;
                    continue;
                }
                0x0027b230 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;
                    c.g[V0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0027b244;
                        continue;
                    }
                    pc = 0x0027b238;
                    continue;
                }
                0x0027b238 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0027b240);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x00317e98, 0x0027b240)?;
                    c.g[V0][0] = c.g[S0][0];
                    pc = 0x0027b244;
                    continue;
                }
                0x0027b244 => {
                    c.cycles += 8;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0027b0c0, 0x0027b264);
                    return Ok(());
                }
            }
        }
    });
}

// -- Trivial leaves -----------------------------------------------------------

/// `ScriptEngine_QueueRaceCutscene` (0x0027ac60): `cSSXScriptEngine::AppendEndEventSequence`: for a finished race adds the winner script (by position and character) to script list 0 and, for peak events, the first-win scripts and the peak flag. A dispatcher: its loop back edges are resume points.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut
)]

/// `ScriptEngine_SkipFinishScript` (0x0027a9f0): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn script_engine_skip_finish_script(c: &mut Cpu) {
    if c.pc != 0x0027a9f0 {
        return script_engine_skip_finish_script_resume(c);
    }
    guest(c, |c| {
        'b_27aa50: {
            c.cycles += 12;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
            c.g[A1][0] = 0x1;
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[A2][0] = 0u64;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[RA][0] = sx(0x0027aa10);
            c.g[S1][0] = c.g[A0][0];
            Callee {
                addr: 0x00279148,
                f: ee::s07::ScriptEngine_ListGetEntryType,
            }
            .call(c, 0x0027aa10)?;
            c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xc));
            c.g[V0][0] = (c.g[V1][0] < 0x9u64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[S0][0] = 0u64;
            if t {
                break 'b_27aa50;
            } else {
                'b_27aa4c: {
                    'b_27aa44: {
                        c.cycles += 7;
                        c.g[V0][0] = 0x480000;
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1e20));
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                        let t = c.g[A0][0] as u32;
                        match t {
                            0x0027aa3c => {
                                c.cycles += 2;
                                let t = true;
                                c.g[S0][0] = 0x3;
                                if t {
                                    break 'b_27aa50;
                                } else {
                                    break 'b_27aa44;
                                }
                            }
                            0x0027aa44 => {
                                break 'b_27aa44;
                            }
                            0x0027aa4c => {
                                break 'b_27aa4c;
                            }
                            0x0027aa50 => {
                                break 'b_27aa50;
                            }
                            _ => {
                                c.jump_out(t, 0x0027a9f0, 0x0027aa7c);
                                return Ok(());
                            }
                        }
                    }
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = 0x2;
                    if t {
                        break 'b_27aa50;
                    } else {
                        break 'b_27aa4c;
                    }
                }
                c.cycles += 1;
                c.g[S0][0] = 0x1;
                break 'b_27aa50;
            }
        }
        c.cycles += 11;
        c.g[A0][0] = c.g[S1][0];
        c.g[A2][0] = c.g[S0][0];
        c.g[A1][0] = 0x1;
        c.g[RA][0] = sx(0x0027aa64);
        c.g[A3][0] = 0x1;
        Callee {
            addr: 0x00279070,
            f: ee::s07::ScriptEngine_ListSkip,
        }
        .call(c, 0x0027aa64)?;
        c.g[V0][0] = (0u64 < c.g[S0][0]) as u64;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `script_engine_skip_finish_script` (converted from the `entries` body): any entry
/// other than 0x0027a9f0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_engine_skip_finish_script_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0027a9f0 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.g[A1][0] = 0x1;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A2][0] = 0u64;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[RA][0] = sx(0x0027aa10);
                    c.g[S1][0] = c.g[A0][0];
                    Callee {
                        addr: 0x00279148,
                        f: ee::s07::ScriptEngine_ListGetEntryType,
                    }
                    .call(c, 0x0027aa10)?;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xc));
                    c.g[V0][0] = (c.g[V1][0] < 0x9u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = 0u64;
                    if t {
                        pc = 0x0027aa50;
                        continue;
                    }
                    pc = 0x0027aa20;
                    continue;
                }
                0x0027aa20 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x480000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1e20));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0027aa3c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = 0x3;
                    if t {
                        pc = 0x0027aa50;
                        continue;
                    }
                    pc = 0x0027aa44;
                    continue;
                }
                0x0027aa44 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = 0x2;
                    if t {
                        pc = 0x0027aa50;
                        continue;
                    }
                    pc = 0x0027aa4c;
                    continue;
                }
                0x0027aa4c => {
                    c.cycles += 1;
                    c.g[S0][0] = 0x1;
                    pc = 0x0027aa50;
                    continue;
                }
                0x0027aa50 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A1][0] = 0x1;
                    c.g[RA][0] = sx(0x0027aa64);
                    c.g[A3][0] = 0x1;
                    Callee {
                        addr: 0x00279070,
                        f: ee::s07::ScriptEngine_ListSkip,
                    }
                    .call(c, 0x0027aa64)?;
                    c.g[V0][0] = (0u64 < c.g[S0][0]) as u64;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0027a9f0, 0x0027aa7c);
                    return Ok(());
                }
            }
        }
    });
}

/// `ScriptViewObj_RemoveCam(view, key)` (0x2811e8,
/// `cScriptObjCameraManager_RemoveCameraObject`): finds the camera object in
/// the view's two slots (`+0xd0`) whose `mObjID` equals `key->mObjID`. A
/// found camera loses its entity (when the view is in use, and its attached
/// slot is cleared), the manager is reset and the slot emptied. Returns 1
/// when a camera was removed, else 0.
pub fn script_view_obj_remove_cam(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x60);
        frame.save(c, 16, 0x50);
        frame.save(c, 17, 0x40);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, 18, 0x30);
        c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0xd0));
        frame.save(c, 19, 0x20);
        c.g[S2][0] = 0;
        frame.save(c, 20, 0x10);
        c.g[S3][0] = sx((c.g[S0][0] as u32).wrapping_add(0xdc));
        frame.save_ra(c, 0);
        c.g[S4][0] = u64::MAX;
        c.g[V1][0] = Addr(c.g[A1][0] as u32).off(0x4).lw(c);
        loop {
            c.cycles += 3;
            c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
            let mut found = false;
            if c.g[A0][0] == 0 {
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
            } else {
                c.cycles += 3;
                c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x4).lw(c);
                if c.g[V0][0] != c.g[V1][0] {
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                } else {
                    found = true;
                }
            }
            if found {
                remove_cam_entry(c)?;
                break;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S2][0] as i64) < 2) as u64;
            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
            if c.g[V0][0] == 0 {
                c.cycles += 1;
                c.g[V0][0] = 0;
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0028_1220);
            }
        }
        c.cycles += 8;
        frame.restore(c, 16, 0x50);
        frame.restore(c, 17, 0x40);
        frame.restore(c, 18, 0x30);
        frame.restore(c, 19, 0x20);
        frame.restore(c, 20, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

/// The matched slot of [`script_view_obj_remove_cam`]: detaches the camera
/// (its entity when the view is in use, and its attached index), then resets
/// its manager. Leaves `v0 = 1`.
pub(crate) fn remove_cam_entry(c: &mut Cpu) -> Flow {
    let view = c.g[S0][0] as u32;
    c.cycles += 3;
    c.g[V0][0] = Addr(view).off(0x8).lw(c);
    if (c.g[V0][0] as i64) > 0 {
        c.cycles += 3;
        c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x14).lw(c);
        if c.g[V0][0] != 0 {
            c.cycles += 5;
            c.g[A1][0] = 0;
            Callee {
                addr: 0x0027_d688,
                f: ee::s07::f_0027d688,
            }
            .call(c, 0x0028_1258)?;
            c.g[V0][0] = Addr(view).off(0xdc).lw(c);
            let other = c.g[V0][0] != c.g[S2][0];
            c.g[A0][0] = 0;
            if other {
                c.cycles += 1;
                c.g[A0][0] = 1;
                loop {
                    c.cycles += 3;
                    let inside = (c.g[A0][0] as i64) < 2;
                    c.g[V0][0] = inside as u64;
                    let past_end = c.g[V0][0] == 0;
                    c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
                    if past_end {
                        break;
                    }
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
                    let still_other = c.g[V1][0] != c.g[S2][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if still_other {
                        if event_due(c) {
                            deliver_event_here(c, 0x0028_1274);
                        }
                        continue;
                    }
                    c.cycles += 1;
                    let attached = c.g[V0][0] as u32;
                    let minus_one = c.g[S4][0];
                    Addr(attached).sw(c, minus_one);
                    break;
                }
            } else {
                c.cycles += 2;
                let minus_one = c.g[S4][0];
                Addr(view).off(0xdc).sw(c, minus_one);
            }
            c.cycles += 1;
            c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
        }
    }
    c.cycles += 5;
    c.g[A1][0] = 0;
    Callee {
        addr: 0x0027_d680,
        f: ee::s07::f_0027d680,
    }
    .call(c, 0x0028_12a0)?;
    let slot = c.g[S1][0] as u32;
    Addr(slot).sw(c, 0);
    c.g[V0][0] = 1;
    Ok(())
}

/// The destructors that only forward to the base `ScriptObj` destructor
/// (0x284a28, 0x284aa8), with a 0x10 frame holding `ra`.
pub(crate) fn script_obj_base_dtor_forward(c: &mut Cpu, ret: u32) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        Callee {
            addr: 0x0028_3228,
            f: ee::s07::f_00283228,
        }
        .call(c, ret)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

/// `ScriptEngine_EvalChoiceParams` (0x0027bdb8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn script_engine_eval_choice_params(c: &mut Cpu) {
    if c.pc != 0x0027bdb8 {
        return script_engine_eval_choice_params_resume(c);
    }
    guest(c, |c| {
        c.cycles += 22;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S2][0] = c.g[A1][0];
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S3][0] = 0u64;
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S4][0] = c.g[T0][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S5][0] = c.g[A3][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[S6][0] = c.g[A2][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
        c.g[S1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
        c.g[FP][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x7c));
        c.g[S7][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
        c.g[V0][0] = sx((c.g[S3][0] as u32) << 2);
        'l_27be10: loop {
            'b_27bf10: {
                c.cycles += 5;
                c.g[V1][0] = (c.g[S3][0] < 0x15u64) as u64;
                c.g[S0][0] = c.g[V0][0];
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                let t = c.g[V1][0] == 0u64;
                c.sw(c.g[V0][0] as u32, 0u64);
                if t {
                    break 'b_27bf10;
                } else {
                    'b_27beec: {
                        'b_27bee8: {
                            'b_27bed0: {
                                'b_27beac: {
                                    'b_27be8c: {
                                        'b_27be6c: {
                                            'b_27be5c: {
                                                'b_27be4c: {
                                                    c.cycles += 6;
                                                    c.g[V0][0] = 0x480000;
                                                    c.g[V0][0] =
                                                        sx((c.g[V0][0] as u32)
                                                            .wrapping_add(0x1ec0));
                                                    c.g[V0][0] = sx((c.g[S0][0] as u32)
                                                        .wrapping_add(c.g[V0][0] as u32));
                                                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                    let t = c.g[V1][0] as u32;
                                                    match t {
                                                        0x0027be3c => {
                                                            c.cycles += 2;
                                                            let t = (c.g[S6][0] as i64) < 0;
                                                            c.g[V0][0] =
                                                                sx((c.g[S6][0] as u32) << 2);
                                                            if t {
                                                                break 'b_27bf10;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = true;
                                                                c.g[V0][0] = sx((c.g[S1][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[V0][0] as u32,
                                                                    ));
                                                                if t {
                                                                    break 'b_27bee8;
                                                                } else {
                                                                    break 'b_27be4c;
                                                                }
                                                            }
                                                        }
                                                        0x0027be4c => {
                                                            break 'b_27be4c;
                                                        }
                                                        0x0027be5c => {
                                                            break 'b_27be5c;
                                                        }
                                                        0x0027be6c => {
                                                            break 'b_27be6c;
                                                        }
                                                        0x0027be8c => {
                                                            break 'b_27be8c;
                                                        }
                                                        0x0027beac => {
                                                            break 'b_27beac;
                                                        }
                                                        0x0027bed0 => {
                                                            break 'b_27bed0;
                                                        }
                                                        _ => {
                                                            c.jump_out(t, 0x0027bdb8, 0x0027bf50);
                                                            return Ok(());
                                                        }
                                                    }
                                                }
                                                c.cycles += 2;
                                                let t = (c.g[S5][0] as i64) < 0;
                                                c.g[V0][0] = sx((c.g[S5][0] as u32) << 2);
                                                if t {
                                                    break 'b_27bf10;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[V0][0] = sx((c.g[S1][0] as u32)
                                                        .wrapping_add(c.g[V0][0] as u32));
                                                    if t {
                                                        break 'b_27bee8;
                                                    } else {
                                                        break 'b_27be5c;
                                                    }
                                                }
                                            }
                                            c.cycles += 2;
                                            let t = (c.g[S4][0] as i64) < 0;
                                            c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                                            if t {
                                                break 'b_27bf10;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;
                                                c.g[V0][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                if t {
                                                    break 'b_27bee8;
                                                } else {
                                                    break 'b_27be6c;
                                                }
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x3));
                                        c.g[V0][0] =
                                            ((c.g[V1][0] as i64) < (c.g[FP][0] as i64)) as u64;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                                        if t {
                                            break 'b_27bf10;
                                        } else {
                                            c.cycles += 4;
                                            c.g[V0][0] =
                                                sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x40));
                                            let t = true;
                                            c.g[A0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                                            if t {
                                                break 'b_27beec;
                                            } else {
                                                break 'b_27be8c;
                                            }
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x5));
                                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[S7][0] as i64)) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                                    if t {
                                        break 'b_27bf10;
                                    } else {
                                        c.cycles += 4;
                                        c.g[V0][0] =
                                            sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48));
                                        let t = true;
                                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                                        if t {
                                            break 'b_27beec;
                                        } else {
                                            break 'b_27beac;
                                        }
                                    }
                                }
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                                c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0xa));
                                c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                                if t {
                                    break 'b_27bf10;
                                } else {
                                    c.cycles += 4;
                                    c.g[V0][0] =
                                        sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x5c));
                                    let t = true;
                                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                                    if t {
                                        break 'b_27beec;
                                    } else {
                                        break 'b_27bed0;
                                    }
                                }
                            }
                            c.cycles += 5;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x78));
                            c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0xf));
                            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                            let t = c.g[V0][0] == 0u64;
                            c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                            if t {
                                break 'b_27bf10;
                            } else {
                                c.cycles += 1;
                                c.g[V0][0] =
                                    sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                break 'b_27bee8;
                            }
                        }
                        c.cycles += 1;
                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28));
                        break 'b_27beec;
                    }
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x0027bef4);
                    call_ptr(c, 0x00123128, 0x0027bef4)?;
                    c.g[A0][0] = 0x480000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1bb0));
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.sw(c.g[A1][0] as u32, c.g[V1][0]);
                    break 'b_27bf10;
                }
            }
            c.cycles += 4;
            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
            c.g[V0][0] = ((c.g[S3][0] as i64) < 21i64) as u64;
            if c.g[V0][0] != 0u64 {
                c.g[V0][0] = sx((c.g[S3][0] as u32) << 2);
                if event_due(c) {
                    deliver_event_here(c, 0x0027be10);
                }
                continue 'l_27be10;
            } else {
                c.cycles += 12;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

/// Native resume of `script_engine_eval_choice_params` (converted from the `entries` body): any entry
/// other than 0x0027bdb8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_engine_eval_choice_params_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0027bdb8 => {
                    c.cycles += 22;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S2][0] = c.g[A1][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S3][0] = 0u64;
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S4][0] = c.g[T0][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S5][0] = c.g[A3][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S6][0] = c.g[A2][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[S1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[FP][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x7c));
                    c.g[S7][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                    c.g[V0][0] = sx((c.g[S3][0] as u32) << 2);
                    pc = 0x0027be10;
                    continue;
                }
                0x0027be10 => {
                    c.cycles += 5;
                    c.g[V1][0] = (c.g[S3][0] < 0x15u64) as u64;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    let t = c.g[V1][0] == 0u64;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    if t {
                        pc = 0x0027bf10;
                        continue;
                    }
                    pc = 0x0027be24;
                    continue;
                }
                0x0027be24 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x480000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1ec0));
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = c.g[V1][0] as u32;

                    pc = t;
                    continue;
                }
                0x0027be3c => {
                    c.cycles += 2;
                    let t = (c.g[S6][0] as i64) < 0;
                    c.g[V0][0] = sx((c.g[S6][0] as u32) << 2);
                    if t {
                        pc = 0x0027bf10;
                        continue;
                    }
                    pc = 0x0027be44;
                    continue;
                }
                0x0027be44 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if t {
                        pc = 0x0027bee8;
                        continue;
                    }
                    pc = 0x0027be4c;
                    continue;
                }
                0x0027be4c => {
                    c.cycles += 2;
                    let t = (c.g[S5][0] as i64) < 0;
                    c.g[V0][0] = sx((c.g[S5][0] as u32) << 2);
                    if t {
                        pc = 0x0027bf10;
                        continue;
                    }
                    pc = 0x0027be54;
                    continue;
                }
                0x0027be54 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if t {
                        pc = 0x0027bee8;
                        continue;
                    }
                    pc = 0x0027be5c;
                    continue;
                }
                0x0027be5c => {
                    c.cycles += 2;
                    let t = (c.g[S4][0] as i64) < 0;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                    if t {
                        pc = 0x0027bf10;
                        continue;
                    }
                    pc = 0x0027be64;
                    continue;
                }
                0x0027be64 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if t {
                        pc = 0x0027bee8;
                        continue;
                    }
                    pc = 0x0027be6c;
                    continue;
                }
                0x0027be6c => {
                    c.cycles += 4;
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x3));
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[FP][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                    if t {
                        pc = 0x0027bf10;
                        continue;
                    }
                    pc = 0x0027be7c;
                    continue;
                }
                0x0027be7c => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x40));
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    if t {
                        pc = 0x0027beec;
                        continue;
                    }
                    pc = 0x0027be8c;
                    continue;
                }
                0x0027be8c => {
                    c.cycles += 4;
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x5));
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[S7][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                    if t {
                        pc = 0x0027bf10;
                        continue;
                    }
                    pc = 0x0027be9c;
                    continue;
                }
                0x0027be9c => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48));
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    if t {
                        pc = 0x0027beec;
                        continue;
                    }
                    pc = 0x0027beac;
                    continue;
                }
                0x0027beac => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0xa));
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                    if t {
                        pc = 0x0027bf10;
                        continue;
                    }
                    pc = 0x0027bec0;
                    continue;
                }
                0x0027bec0 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x5c));
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    if t {
                        pc = 0x0027beec;
                        continue;
                    }
                    pc = 0x0027bed0;
                    continue;
                }
                0x0027bed0 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x78));
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0xf));
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                    if t {
                        pc = 0x0027bf10;
                        continue;
                    }
                    pc = 0x0027bee4;
                    continue;
                }
                0x0027bee4 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    pc = 0x0027bee8;
                    continue;
                }
                0x0027bee8 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28));
                    pc = 0x0027beec;
                    continue;
                }
                0x0027beec => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x0027bef4);
                    call_ptr(c, 0x00123128, 0x0027bef4)?;
                    c.g[A0][0] = 0x480000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1bb0));
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.sw(c.g[A1][0] as u32, c.g[V1][0]);
                    pc = 0x0027bf10;
                    continue;
                }
                0x0027bf10 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 21i64) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = sx((c.g[S3][0] as u32) << 2);
                        if back_edge_unwinds(c, 0x0027be10) {
                            return Ok(());
                        }
                        pc = 0x0027be10;
                        continue;
                    }
                    pc = 0x0027bf20;
                    continue;
                }
                0x0027bf20 => {
                    c.cycles += 12;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0027bdb8, 0x0027bf50);
                    return Ok(());
                }
            }
        }
    });
}

/// `ScriptViewObj_Tick` (0x002816a0): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn script_view_obj_tick(c: &mut Cpu) {
    if c.pc != 0x002816a0 {
        return script_view_obj_tick_resume(c);
    }
    guest(c, |c| 'l_2816a0: loop {
        'b_28175c: {
            c.cycles += 21;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[S0][0] = c.g[A1][0];
            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S1][0] = c.g[A0][0];
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
            c.mov_s(22, 13);
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.mov_s(21, 12);
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A0][0] = c.g[S0][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
            c.g[A1][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x002816e0);
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            Callee {
                addr: 0x0027c8e0,
                f: ee::s07::ScriptView_ReadFields,
            }
            .call(c, 0x002816e0)?;
            c.g[RA][0] = sx(0x002816e8);
            c.g[A0][0] = c.g[S0][0];
            Callee {
                addr: 0x0027c888,
                f: ee::s07::ScriptView_GetParams,
            }
            .call(c, 0x002816e8)?;
            c.g[V1][0] = c.lb(c.g[V0][0] as u32);
            let t = c.g[V1][0] == 0u64;
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
            if t {
                break 'b_28175c;
            } else {
                'b_281758: {
                    'b_281750: {
                        c.cycles += 5;
                        c.g[RA][0] = sx(0x002816fc);
                        c.sw((c.g[S1][0] as u32).wrapping_add(0xf0), 0u64);
                        Callee {
                            addr: 0x0028b180,
                            f: ee::s07::SSXAudioSystem_GetInstance,
                        }
                        .call(c, 0x002816fc)?;
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x530));
                        let t = c.g[V1][0] == 0u64;
                        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x118));
                        if t {
                            break 'b_281750;
                        } else {
                            'b_281748: {
                                c.cycles += 8;
                                c.g[RA][0] = sx(0x00281710);
                                call_ptr(c, 0x002b4920, 0x00281710)?;
                                c.mov_s(20, 0);
                                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0xf4));
                                c.c_lt_s(0, 20);
                                let t = !c.fcc();
                                c.g[V0][0] = 0x1;
                                if t {
                                    break 'b_281748;
                                } else {
                                    c.cycles += 3;
                                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xec));
                                    let t = c.g[V1][0] == 0u64;
                                    c.sw((c.g[S1][0] as u32).wrapping_add(0xf0), c.g[V0][0]);
                                    if t {
                                        break 'b_281748;
                                    } else {
                                        c.cycles += 5;
                                        c.g[A0][0] = c.g[S1][0];
                                        c.g[A1][0] = c.g[SP][0];
                                        c.g[RA][0] = sx(0x00281744);
                                        c.mov_s(12, 21);
                                        Callee {
                                            addr: 0x00281c68,
                                            f: ee::s07::ScriptViewObj_CutToShot,
                                        }
                                        .call(c, 0x00281744)?;
                                        c.sw((c.g[S1][0] as u32).wrapping_add(0xec), 0u64);
                                        break 'b_281748;
                                    }
                                }
                            }
                            c.cycles += 2;
                            let t = true;
                            c.swc1(20, (c.g[S1][0] as u32).wrapping_add(0xf4));
                            if t {
                                break 'b_281758;
                            } else {
                                break 'b_281750;
                            }
                        }
                    }
                    c.cycles += 2;
                    c.g[V0][0] = 0x1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xf0), c.g[V0][0]);
                    break 'b_281758;
                }
                c.cycles += 1;
                c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                break 'b_28175c;
            }
        }
        'b_2819dc: {
            c.cycles += 2;
            let t = c.g[V0][0] == 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            if t {
                break 'b_2819dc;
            } else {
                'b_2819d8: {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe8));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    if t {
                        break 'b_2819d8;
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                        c.g[A0][0] = c.lb(c.g[V0][0] as u32);
                        c.g[V1][0] = (c.g[A0][0] < 0x9u64) as u64;
                        let t = c.g[V1][0] == 0u64;
                        c.g[V0][0] = 0x480000;
                        if t {
                            break 'b_2819d8;
                        } else {
                            'b_2819b8: {
                                'b_2818d4: {
                                    c.cycles += 6;
                                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1f20));
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                    let t = c.g[A0][0] as u32;
                                    match t {
                                        0x002816a0 => {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x002816a0);
                                            }
                                            continue 'l_2816a0;
                                        }
                                        0x0028179c => {
                                            'b_2817d4: {
                                                'b_2817c0: {
                                                    c.cycles += 5;
                                                    c.g[V1][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x10));
                                                    c.g[V0][0] =
                                                        c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                                    c.g[V0][0] = sx((c.g[V1][0] as u32)
                                                        .wrapping_add(c.g[V0][0] as u32));
                                                    let t = (c.g[V0][0] as i64) < 0;
                                                    c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                                                    if t {
                                                        break 'b_2817c0;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.mtc1(2, 0);
                                                        c.cvt_s_w(0, 0);
                                                        let t = true;

                                                        if t {
                                                            break 'b_2817d4;
                                                        } else {
                                                            break 'b_2817c0;
                                                        }
                                                    }
                                                }
                                                c.cycles += 5;
                                                c.g[V0][0] = c.g[V0][0] & 0x1;
                                                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                                c.mtc1(2, 0);
                                                c.cvt_s_w(0, 0);
                                                c.add_s(0, 0, 0);
                                                break 'b_2817d4;
                                            }
                                            'b_2817e4: {
                                                c.cycles += 4;
                                                c.c_lt_s(0, 21);
                                                if c.fcc() {
                                                    c.sw(
                                                        (c.g[S1][0] as u32).wrapping_add(0xe8),
                                                        0u64,
                                                    );
                                                    break 'b_2817e4;
                                                } else {
                                                    break 'b_2817e4;
                                                }
                                            }
                                            c.cycles += 12;
                                            c.g[A1][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                            c.g[RA][0] = sx(0x002817f0);
                                            c.g[A0][0] = c.g[S1][0];
                                            Callee {
                                                addr: 0x00281c40,
                                                f: ee::s07::ScriptViewObj_GetSlotCam,
                                            }
                                            .call(c, 0x002817f0)?;
                                            c.g[S3][0] = c.g[V0][0];
                                            c.g[A1][0] = 0x1;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                            c.g[A0][0] = c.g[S1][0];
                                            c.g[RA][0] = sx(0x00281808);
                                            c.g[A1][0] =
                                                sx((c.g[A1][0] as u32)
                                                    .wrapping_sub(c.g[V0][0] as u32));
                                            Callee {
                                                addr: 0x00281c40,
                                                f: ee::s07::ScriptViewObj_GetSlotCam,
                                            }
                                            .call(c, 0x00281808)?;
                                            c.g[S2][0] = c.g[V0][0];
                                            if c.g[S2][0] == 0u64 {
                                                c.sw((c.g[S1][0] as u32).wrapping_add(0xe8), 0u64);
                                                break 'b_2819d8;
                                            } else {
                                                'b_28185c: {
                                                    'b_281844: {
                                                        c.cycles += 8;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x10));
                                                        c.g[V1][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x8));
                                                        c.g[A0][0] = c.g[V0][0];
                                                        c.g[AT][0] = 0x3f800000;
                                                        c.mtc1(1, 20);
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        let t = (c.g[V0][0] as i64) < 0;
                                                        c.g[A1][0] = c.g[V1][0];
                                                        if t {
                                                            break 'b_281844;
                                                        } else {
                                                            c.cycles += 4;
                                                            c.mtc1(2, 0);
                                                            c.cvt_s_w(0, 0);
                                                            let t = true;

                                                            if t {
                                                                break 'b_28185c;
                                                            } else {
                                                                break 'b_281844;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 6;
                                                    c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                                                    c.g[V0][0] = c.g[V0][0] & 0x1;
                                                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                                    c.mtc1(2, 0);
                                                    c.cvt_s_w(0, 0);
                                                    c.add_s(0, 0, 0);
                                                    break 'b_28185c;
                                                }
                                                'b_2818ac: {
                                                    'b_281870: {
                                                        c.cycles += 3;
                                                        c.c_lt_s(0, 21);
                                                        let t = !c.fcc();

                                                        if t {
                                                            break 'b_281870;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.sw(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0xe8),
                                                                0u64,
                                                            );
                                                            if t {
                                                                break 'b_2818ac;
                                                            } else {
                                                                break 'b_281870;
                                                            }
                                                        }
                                                    }
                                                    'b_2818a8: {
                                                        'b_281890: {
                                                            c.cycles += 4;
                                                            c.mtc1(5, 0);
                                                            c.cvt_s_w(0, 0);
                                                            let t = (c.g[A0][0] as i64) < 0;
                                                            c.sub_s(12, 21, 0);
                                                            if t {
                                                                break 'b_281890;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.mtc1(4, 0);
                                                                c.cvt_s_w(0, 0);
                                                                let t = true;

                                                                if t {
                                                                    break 'b_2818a8;
                                                                } else {
                                                                    break 'b_281890;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 6;
                                                        c.g[V1][0] = sx((c.g[A0][0] as u32) >> 1);
                                                        c.g[V0][0] = c.g[A0][0] & 0x1;
                                                        c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                                        c.mtc1(2, 0);
                                                        c.cvt_s_w(0, 0);
                                                        c.add_s(0, 0, 0);
                                                        break 'b_2818a8;
                                                    }
                                                    c.cycles += 1;
                                                    c.div_s(20, 12, 0);
                                                    break 'b_2818ac;
                                                }
                                                c.cycles += 10;
                                                c.mov_s(12, 20);
                                                c.g[RA][0] = sx(0x002818b8);
                                                c.g[A0][0] = c.g[S3][0];
                                                Callee {
                                                    addr: 0x0027d788,
                                                    f: ee::s07::ScriptObjCam_SetWeight,
                                                }
                                                .call(c, 0x002818b8)?;
                                                c.g[AT][0] = 0x3f800000;
                                                c.mtc1(1, 12);
                                                c.g[A0][0] = c.g[S2][0];
                                                c.g[RA][0] = sx(0x002818cc);
                                                c.sub_s(12, 12, 20);
                                                Callee {
                                                    addr: 0x0027d788,
                                                    f: ee::s07::ScriptObjCam_SetWeight,
                                                }
                                                .call(c, 0x002818cc)?;
                                                let t = true;
                                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                                if t {
                                                    break 'b_2819dc;
                                                } else {
                                                    break 'b_2818d4;
                                                }
                                            }
                                        }
                                        0x002818d4 => {
                                            break 'b_2818d4;
                                        }
                                        0x002819b8 => {
                                            break 'b_2819b8;
                                        }
                                        0x002819d8 => {
                                            break 'b_2819d8;
                                        }
                                        _ => {
                                            c.jump_out(t, 0x002816a0, 0x00281a00);
                                            return Ok(());
                                        }
                                    }
                                }
                                'b_281918: {
                                    c.cycles += 17;
                                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                    c.g[RA][0] = sx(0x002818e0);
                                    c.g[A0][0] = c.g[S1][0];
                                    Callee {
                                        addr: 0x00281c40,
                                        f: ee::s07::ScriptViewObj_GetSlotCam,
                                    }
                                    .call(c, 0x002818e0)?;
                                    c.g[S3][0] = c.g[V0][0];
                                    c.g[A1][0] = 0x1;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                    c.g[A0][0] = c.g[S1][0];
                                    c.g[RA][0] = sx(0x002818f8);
                                    c.g[A1][0] =
                                        sx((c.g[A1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                                    Callee {
                                        addr: 0x00281c40,
                                        f: ee::s07::ScriptViewObj_GetSlotCam,
                                    }
                                    .call(c, 0x002818f8)?;
                                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xd8));
                                    c.g[S2][0] = c.g[V0][0];
                                    c.g[RA][0] = sx(0x00281908);
                                    c.mov_s(12, 22);
                                    Callee {
                                        addr: 0x00282d30,
                                        f: ee::s07::cTransitionMan_ScriptAdvanceTimer,
                                    }
                                    .call(c, 0x00281908)?;
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xd8));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                                    if (c.g[V1][0] as i64) <= 0 {
                                        c.sw((c.g[S1][0] as u32).wrapping_add(0xe8), 0u64);
                                        break 'b_281918;
                                    } else {
                                        break 'b_281918;
                                    }
                                }
                                'b_2819a8: {
                                    'b_2819a0: {
                                        'b_28198c: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0xe8));
                                            let t = c.g[V0][0] == 0u64;

                                            if t {
                                                break 'b_28198c;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[S2][0] == 0u64;

                                                if t {
                                                    break 'b_2819a0;
                                                } else {
                                                    'b_281964: {
                                                        'b_281950: {
                                                            c.cycles += 5;
                                                            c.g[V1][0] = c.lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x8));
                                                            c.g[V0][0] = c.lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(c.g[V1][0] as u32));
                                                            let t = (c.g[V0][0] as i64) < 0;
                                                            c.g[V1][0] =
                                                                sx((c.g[V0][0] as u32) >> 1);
                                                            if t {
                                                                break 'b_281950;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.mtc1(2, 0);
                                                                c.cvt_s_w(0, 0);
                                                                let t = true;

                                                                if t {
                                                                    break 'b_281964;
                                                                } else {
                                                                    break 'b_281950;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 5;
                                                        c.g[V0][0] = c.g[V0][0] & 0x1;
                                                        c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                                        c.mtc1(2, 0);
                                                        c.cvt_s_w(0, 0);
                                                        c.add_s(0, 0, 0);
                                                        break 'b_281964;
                                                    }
                                                    c.cycles += 3;
                                                    c.c_lt_s(21, 0);
                                                    let t = !c.fcc();

                                                    if t {
                                                        break 'b_28198c;
                                                    } else {
                                                        c.cycles += 7;
                                                        c.g[AT][0] = 0x3f800000;
                                                        c.mtc1(1, 12);
                                                        c.g[RA][0] = sx(0x00281980);
                                                        c.g[A0][0] = c.g[S2][0];
                                                        Callee {
                                                            addr: 0x0027d788,
                                                            f: ee::s07::ScriptObjCam_SetWeight,
                                                        }
                                                        .call(c, 0x00281980)?;
                                                        c.mtc1(0, 12);
                                                        let t = true;

                                                        if t {
                                                            break 'b_2819a8;
                                                        } else {
                                                            break 'b_28198c;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 2;
                                        let t = c.g[S2][0] == 0u64;

                                        if t {
                                            break 'b_2819a0;
                                        } else {
                                            c.cycles += 3;
                                            c.mtc1(0, 12);
                                            c.g[RA][0] = sx(0x002819a0);
                                            c.g[A0][0] = c.g[S2][0];
                                            Callee {
                                                addr: 0x0027d788,
                                                f: ee::s07::ScriptObjCam_SetWeight,
                                            }
                                            .call(c, 0x002819a0)?;
                                            break 'b_2819a0;
                                        }
                                    }
                                    c.cycles += 2;
                                    c.g[AT][0] = 0x3f800000;
                                    c.mtc1(1, 12);
                                    break 'b_2819a8;
                                }
                                c.cycles += 4;
                                c.g[RA][0] = sx(0x002819b0);
                                c.g[A0][0] = c.g[S3][0];
                                Callee {
                                    addr: 0x0027d788,
                                    f: ee::s07::ScriptObjCam_SetWeight,
                                }
                                .call(c, 0x002819b0)?;
                                let t = true;
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                if t {
                                    break 'b_2819dc;
                                } else {
                                    break 'b_2819b8;
                                }
                            }
                            c.cycles += 7;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xd8));
                            c.g[RA][0] = sx(0x002819c4);
                            c.mov_s(12, 22);
                            Callee {
                                addr: 0x00282d30,
                                f: ee::s07::cTransitionMan_ScriptAdvanceTimer,
                            }
                            .call(c, 0x002819c4)?;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xd8));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                            let t = (c.g[V1][0] as i64) > 0;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                            if t {
                                break 'b_2819dc;
                            } else {
                                c.cycles += 1;
                                c.sw((c.g[S1][0] as u32).wrapping_add(0xe8), 0u64);
                                break 'b_2819d8;
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                break 'b_2819dc;
            }
        }
        c.cycles += 9;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `script_view_obj_tick` (converted from the `entries` body): any entry
/// other than 0x002816a0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_view_obj_tick_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002816a0 => {
                    c.cycles += 21;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S0][0] = c.g[A1][0];
                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S1][0] = c.g[A0][0];
                    c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
                    c.mov_s(22, 13);
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.mov_s(21, 12);
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = c.g[S0][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002816e0);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    Callee {
                        addr: 0x0027c8e0,
                        f: ee::s07::ScriptView_ReadFields,
                    }
                    .call(c, 0x002816e0)?;
                    c.g[RA][0] = sx(0x002816e8);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0027c888,
                        f: ee::s07::ScriptView_GetParams,
                    }
                    .call(c, 0x002816e8)?;
                    c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0028175c;
                        continue;
                    }
                    pc = 0x002816f4;
                    continue;
                }
                0x002816f4 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x002816fc);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xf0), 0u64);
                    Callee {
                        addr: 0x0028b180,
                        f: ee::s07::SSXAudioSystem_GetInstance,
                    }
                    .call(c, 0x002816fc)?;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x530));
                    let t = c.g[V1][0] == 0u64;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x118));
                    if t {
                        pc = 0x00281750;
                        continue;
                    }
                    pc = 0x00281708;
                    continue;
                }
                0x00281708 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x00281710);
                    call_ptr(c, 0x002b4920, 0x00281710)?;
                    c.mov_s(20, 0);
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0xf4));
                    c.c_lt_s(0, 20);
                    let t = !c.fcc();
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00281748;
                        continue;
                    }
                    pc = 0x00281728;
                    continue;
                }
                0x00281728 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xec));
                    let t = c.g[V1][0] == 0u64;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xf0), c.g[V0][0]);
                    if t {
                        pc = 0x00281748;
                        continue;
                    }
                    pc = 0x00281734;
                    continue;
                }
                0x00281734 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00281744);
                    c.mov_s(12, 21);
                    Callee {
                        addr: 0x00281c68,
                        f: ee::s07::ScriptViewObj_CutToShot,
                    }
                    .call(c, 0x00281744)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xec), 0u64);
                    pc = 0x00281748;
                    continue;
                }
                0x00281748 => {
                    c.cycles += 2;
                    let t = true;
                    c.swc1(20, (c.g[S1][0] as u32).wrapping_add(0xf4));
                    if t {
                        pc = 0x00281758;
                        continue;
                    }
                    pc = 0x00281750;
                    continue;
                }
                0x00281750 => {
                    c.cycles += 2;
                    c.g[V0][0] = 0x1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xf0), c.g[V0][0]);
                    pc = 0x00281758;
                    continue;
                }
                0x00281758 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    pc = 0x0028175c;
                    continue;
                }
                0x0028175c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x002819dc;
                        continue;
                    }
                    pc = 0x00281764;
                    continue;
                }
                0x00281764 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe8));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x002819d8;
                        continue;
                    }
                    pc = 0x00281770;
                    continue;
                }
                0x00281770 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                    c.g[A0][0] = c.lb(c.g[V0][0] as u32);
                    c.g[V1][0] = (c.g[A0][0] < 0x9u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002819d8;
                        continue;
                    }
                    pc = 0x00281784;
                    continue;
                }
                0x00281784 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1f20));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0028179c => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                    if t {
                        pc = 0x002817c0;
                        continue;
                    }
                    pc = 0x002817b0;
                    continue;
                }
                0x002817b0 => {
                    c.cycles += 4;
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    let t = true;

                    if t {
                        pc = 0x002817d4;
                        continue;
                    }
                    pc = 0x002817c0;
                    continue;
                }
                0x002817c0 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    c.add_s(0, 0, 0);
                    pc = 0x002817d4;
                    continue;
                }
                0x002817d4 => {
                    c.cycles += 4;
                    c.c_lt_s(0, 21);

                    if c.fcc() {
                        c.sw((c.g[S1][0] as u32).wrapping_add(0xe8), 0u64);
                        pc = 0x002817e4;
                        continue;
                    }
                    pc = 0x002817e4;
                    continue;
                }
                0x002817e4 => {
                    c.cycles += 12;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x002817f0);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x00281c40,
                        f: ee::s07::ScriptViewObj_GetSlotCam,
                    }
                    .call(c, 0x002817f0)?;
                    c.g[S3][0] = c.g[V0][0];
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00281808);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    Callee {
                        addr: 0x00281c40,
                        f: ee::s07::ScriptViewObj_GetSlotCam,
                    }
                    .call(c, 0x00281808)?;
                    c.g[S2][0] = c.g[V0][0];

                    if c.g[S2][0] == 0u64 {
                        c.sw((c.g[S1][0] as u32).wrapping_add(0xe8), 0u64);
                        pc = 0x002819d8;
                        continue;
                    }
                    pc = 0x00281814;
                    continue;
                }
                0x00281814 => {
                    c.cycles += 8;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[A1][0] = c.g[V1][0];
                    if t {
                        pc = 0x00281844;
                        continue;
                    }
                    pc = 0x00281834;
                    continue;
                }
                0x00281834 => {
                    c.cycles += 4;
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    let t = true;

                    if t {
                        pc = 0x0028185c;
                        continue;
                    }
                    pc = 0x00281844;
                    continue;
                }
                0x00281844 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    c.add_s(0, 0, 0);
                    pc = 0x0028185c;
                    continue;
                }
                0x0028185c => {
                    c.cycles += 3;
                    c.c_lt_s(0, 21);
                    let t = !c.fcc();

                    if t {
                        pc = 0x00281870;
                        continue;
                    }
                    pc = 0x00281868;
                    continue;
                }
                0x00281868 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xe8), 0u64);
                    if t {
                        pc = 0x002818ac;
                        continue;
                    }
                    pc = 0x00281870;
                    continue;
                }
                0x00281870 => {
                    c.cycles += 4;
                    c.mtc1(5, 0);
                    c.cvt_s_w(0, 0);
                    let t = (c.g[A0][0] as i64) < 0;
                    c.sub_s(12, 21, 0);
                    if t {
                        pc = 0x00281890;
                        continue;
                    }
                    pc = 0x00281880;
                    continue;
                }
                0x00281880 => {
                    c.cycles += 4;
                    c.mtc1(4, 0);
                    c.cvt_s_w(0, 0);
                    let t = true;

                    if t {
                        pc = 0x002818a8;
                        continue;
                    }
                    pc = 0x00281890;
                    continue;
                }
                0x00281890 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) >> 1);
                    c.g[V0][0] = c.g[A0][0] & 0x1;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    c.add_s(0, 0, 0);
                    pc = 0x002818a8;
                    continue;
                }
                0x002818a8 => {
                    c.cycles += 1;
                    c.div_s(20, 12, 0);
                    pc = 0x002818ac;
                    continue;
                }
                0x002818ac => {
                    c.cycles += 10;
                    c.mov_s(12, 20);
                    c.g[RA][0] = sx(0x002818b8);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0027d788,
                        f: ee::s07::ScriptObjCam_SetWeight,
                    }
                    .call(c, 0x002818b8)?;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002818cc);
                    c.sub_s(12, 12, 20);
                    Callee {
                        addr: 0x0027d788,
                        f: ee::s07::ScriptObjCam_SetWeight,
                    }
                    .call(c, 0x002818cc)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x002819dc;
                        continue;
                    }
                    pc = 0x002818d4;
                    continue;
                }
                0x002818d4 => {
                    c.cycles += 17;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x002818e0);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x00281c40,
                        f: ee::s07::ScriptViewObj_GetSlotCam,
                    }
                    .call(c, 0x002818e0)?;
                    c.g[S3][0] = c.g[V0][0];
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002818f8);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    Callee {
                        addr: 0x00281c40,
                        f: ee::s07::ScriptViewObj_GetSlotCam,
                    }
                    .call(c, 0x002818f8)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xd8));
                    c.g[S2][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00281908);
                    c.mov_s(12, 22);
                    Callee {
                        addr: 0x00282d30,
                        f: ee::s07::cTransitionMan_ScriptAdvanceTimer,
                    }
                    .call(c, 0x00281908)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xd8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));

                    if (c.g[V1][0] as i64) <= 0 {
                        c.sw((c.g[S1][0] as u32).wrapping_add(0xe8), 0u64);
                        pc = 0x00281918;
                        continue;
                    }
                    pc = 0x00281918;
                    continue;
                }
                0x00281918 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe8));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x0028198c;
                        continue;
                    }
                    pc = 0x00281924;
                    continue;
                }
                0x00281924 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;

                    if t {
                        pc = 0x002819a0;
                        continue;
                    }
                    pc = 0x0028192c;
                    continue;
                }
                0x0028192c => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                    if t {
                        pc = 0x00281950;
                        continue;
                    }
                    pc = 0x00281940;
                    continue;
                }
                0x00281940 => {
                    c.cycles += 4;
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    let t = true;

                    if t {
                        pc = 0x00281964;
                        continue;
                    }
                    pc = 0x00281950;
                    continue;
                }
                0x00281950 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    c.add_s(0, 0, 0);
                    pc = 0x00281964;
                    continue;
                }
                0x00281964 => {
                    c.cycles += 3;
                    c.c_lt_s(21, 0);
                    let t = !c.fcc();

                    if t {
                        pc = 0x0028198c;
                        continue;
                    }
                    pc = 0x00281970;
                    continue;
                }
                0x00281970 => {
                    c.cycles += 7;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    c.g[RA][0] = sx(0x00281980);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x0027d788,
                        f: ee::s07::ScriptObjCam_SetWeight,
                    }
                    .call(c, 0x00281980)?;
                    c.mtc1(0, 12);
                    let t = true;

                    if t {
                        pc = 0x002819a8;
                        continue;
                    }
                    pc = 0x0028198c;
                    continue;
                }
                0x0028198c => {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;

                    if t {
                        pc = 0x002819a0;
                        continue;
                    }
                    pc = 0x00281994;
                    continue;
                }
                0x00281994 => {
                    c.cycles += 3;
                    c.mtc1(0, 12);
                    c.g[RA][0] = sx(0x002819a0);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x0027d788,
                        f: ee::s07::ScriptObjCam_SetWeight,
                    }
                    .call(c, 0x002819a0)?;
                    pc = 0x002819a0;
                    continue;
                }
                0x002819a0 => {
                    c.cycles += 2;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    pc = 0x002819a8;
                    continue;
                }
                0x002819a8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002819b0);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0027d788,
                        f: ee::s07::ScriptObjCam_SetWeight,
                    }
                    .call(c, 0x002819b0)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x002819dc;
                        continue;
                    }
                    pc = 0x002819b8;
                    continue;
                }
                0x002819b8 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xd8));
                    c.g[RA][0] = sx(0x002819c4);
                    c.mov_s(12, 22);
                    Callee {
                        addr: 0x00282d30,
                        f: ee::s07::cTransitionMan_ScriptAdvanceTimer,
                    }
                    .call(c, 0x002819c4)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xd8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    let t = (c.g[V1][0] as i64) > 0;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x002819dc;
                        continue;
                    }
                    pc = 0x002819d4;
                    continue;
                }
                0x002819d4 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xe8), 0u64);
                    pc = 0x002819d8;
                    continue;
                }
                0x002819d8 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    pc = 0x002819dc;
                    continue;
                }
                0x002819dc => {
                    c.cycles += 9;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
                    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002816a0, 0x00281a00);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {

    use crate::game::animation::animmodel::tests::oc427_install_fakes;

    use super::*;

    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::RA as TEST_RA;
    use crate::difftest::SP;

    pub(crate) use crate::game::fe::feasyncfile::tests::BE;

    pub(crate) use crate::game::fe::feasyncfile::tests::WORLD_2 as WORLD;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    // ------------------------------------------------------- ScriptViewObj_Update

    // --------------------------------------------------------------- script

    // ------------------------------------------------------------------
    // Script engine.

    // ------------------------------------------------------------------
    // Script engine.

    pub(crate) const SEEDS_4: u32 = 150;

    /// Scrambled registers, the game's `gp`, the fake call hooks (for calls
    /// through pointer slots) and no forced unwind.
    pub(crate) fn base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        machine(c, seed, salt, 0)
    }

    /// A `gp`-relative global address.
    pub(crate) fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    /// Zero `words` words at `at`.
    pub(crate) fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at + 4 * i, 0);
        }
    }

    /// The main heap's struct and a 1 MiB arena (below the test data area and
    /// clear of the fake-call log at 0x900000).
    pub(crate) const MEM_HEAP: u32 = 0x004f_f250;

    pub(crate) const ARENA: u32 = 0x0010_0000;

    pub(crate) const ARENA_SIZE: u32 = 0x0010_0000;

    /// Runs a generated function to completion as a setup step.
    pub(crate) fn run(c: &mut Cpu, addr: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(
            c.pc,
            crate::difftest::RA,
            "setup call {addr:#x} did not return"
        );
        c.g[V0][0]
    }

    /// A fresh dlmalloc arena for the main heap, so allocations and frees in
    /// the callees are real (and identical on both machines).
    pub(crate) fn heap_init(c: &mut Cpu) {
        run(
            c,
            0x0031_ff60,
            ssx3_ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, ARENA as u64, ARENA_SIZE as u64],
        );
    }

    pub(crate) fn alloc(c: &mut Cpu, size: u64) -> u32 {
        run(
            c,
            0x0032_0058,
            ssx3_ee::s10::MEM_HeapMemalign,
            &[MEM_HEAP as u64, 16, size],
        ) as u32
    }

    // ------------------------------------------------------------- script

    // -------------------------------------------------------------- audio

    pub(crate) const SEEDS_10: u32 = 20;

    /// The BELibrary singleton (`gp - 0x1f04`) pointed at a zeroed dummy.
    pub(crate) fn belib_2(c: &mut Cpu) {
        w(c, GAME_GP.wrapping_sub(0x1f04), DATA + 0x8000);
    }

    /// The allocator's main heap header (`D_004FF250`) over 256 KiB of test
    /// RAM, as `DLHeap_InitArena` leaves it (the arena itself stays zeroed).
    pub(crate) fn heap_setup(c: &mut Cpu) {
        const HEAP: u32 = 0x004f_f250;
        let base = DATA + 0x40_0000;
        let start = base.wrapping_add(0xf) & !0xf;
        let rest = 0x4_0000u32.wrapping_sub(start - base) & !0xf;
        w(c, HEAP + 0xc, rest);
        w(c, HEAP + 4, start);
        w(c, HEAP, start);
        w(c, HEAP + 4, start + 0x380);
        w(c, HEAP + 0xc, rest - 0x380);
        w(c, HEAP + 8, start + 0x380);
    }

    // ------------------------------------------------------------ script engine

    // ------------------------------------------------------------------
    // Script tables and objects.

    /// The BELibrary singleton (`gp - 0x1f04`, a zeroed dummy so nothing reads
    /// the disc) and the world (`gp - 0x848`, with no riders).
    pub(crate) fn globals_4(c: &mut Cpu) {
        w(c, GAME_GP.wrapping_sub(0x1f04), BE);
        w(c, GAME_GP.wrapping_sub(0x848), WORLD);
        let game = WORLD + 0x1000;
        w(c, WORLD + 0x84, game);
        let race = WORLD + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x7c, 0);
    }

    // ----------------------------------------------------------------- roster

    // ------------------------------------------------------------ crowd audio

    // -------------------------------------------------------- script engine

    // ---------------------------------------------------------- script engine

    // ------------------------------------------------------ lobby list adds

    // ------------------------------------------------------ binding filter

    // --------------------------------------------------------- script engine

    /// A leaf that returns quickly and only reads its first argument: the
    /// stand-in for the virtual methods the originals call.
    pub(crate) const LEAF: u32 = 0x002c_c098;

    pub(crate) const BE_DUMMY: u32 = DATA + 0x7_0000;

    pub(crate) const WORLD_4: u32 = DATA + 0x1_0000;

    /// Scrambled machine with the game image loaded, the BELibrary singleton
    /// and the world pointer installed (real callees otherwise take long or
    /// runaway paths).
    pub(crate) fn base_14(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(salt ^ 0x9e37_79b9_7f4a_7c15 ^ seed as u64);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(GAME_GP - 0x1f04, BE_DUMMY);
        c.bus.write32(GAME_GP - 0x848, WORLD_4);
        r
    }

    /// Compare hard state, caller-saved state and LO/HI.
    pub(crate) fn check3(g: GuestFn, h: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        for seed in 0..crate::difftest::seed_count(seeds) {
            let r = crate::difftest::compare(g, h, &|c| setup(c, seed));
            assert!(r.hard.is_empty(), "seed {seed} hard: {:#?}", r.hard);
            assert!(r.soft.is_empty(), "seed {seed} soft: {:#?}", r.soft);
            assert!(r.lohi.is_empty(), "seed {seed} lohi: {:#?}", r.lohi);
        }
    }

    // ------------------------------------------------------------------
    // Script engine update.

    const SE_ENGINE: u32 = DATA + 0x2_0000;
    const SE_LISTS_A: u32 = DATA + 0x2_1000;
    const SE_LISTS_B: u32 = DATA + 0x2_1400;
    const SE_WORLD: u32 = DATA + 0x2_2000;
    const SE_GAME: u32 = DATA + 0x2_2200;
    const SE_RACE: u32 = DATA + 0x2_2400;
    const SE_TABLE: u32 = DATA + 0x2_2600;
    const SE_HUD: u32 = DATA + 0x2_2700;
    const SE_RIDERS: u32 = DATA + 0x3_0000;
    const SE_MAP: u32 = DATA + 0x3_8000;
    use crate::game::camera::camera::tests::{INPUT_VM_STOP, INPUT_VM_TABLE, STOP_OPCODE};

    /// `GetHashValue32("")` (the HUD state's name is in the game image; the
    /// fixtures leave it empty).
    fn empty_name_hash() -> u32 {
        let mut c = crate::difftest::fresh();
        c.g[A0][0] = sx(DATA + 0x7_f000);
        c.pc = 0x0031_7670;
        ee::s10::f_00317670(&mut c);
        assert_eq!(c.pc, TEST_RA);
        c.g[V0][0] as u32
    }

    /// A script engine at [`SE_ENGINE`]: four script lists (the active one,
    /// `+0x550`, playing and nested-paused, its current entry maybe
    /// skippable, the others idle), no processes, movie, views or script
    /// sounds; the race's riders with input maps whose skip binding stops the
    /// input VM at once; the UI state table maybe holding the HUD state.
    fn script_engine_fixture(c: &mut Cpu, seed: u32, hash: u32) -> Rng {
        let mut r = machine(c, seed, 0x278720, 0);
        clear(c, SE_ENGINE, 0x2a0);
        clear(c, SE_LISTS_A, 0x200);
        clear(c, SE_WORLD, 0x800);
        clear(c, SE_MAP, 0x120);
        let e = SE_ENGINE;
        w(c, e + 0x54c, SE_LISTS_A);
        w(c, e + 0x624, SE_LISTS_B);
        // The script sounds: four idle triggers.
        for i in 0..4 {
            w(c, e + 0x92c + 0xbc + 0xc * i, u32::MAX);
        }
        let active = [0u32, 1, 2][seed as usize % 3];
        w(c, e + 0x550, active);
        w(c, e + 0x554, [0, 0, 1, 30][(seed / 3 % 4) as usize]);
        // The lists.
        for i in 0..4u32 {
            let l = if i < 2 {
                SE_LISTS_A + 0xcc * i
            } else {
                SE_LISTS_B + 0xcc * (i - 2)
            };
            w(c, l + 0xbc, u32::MAX);
            if i == active {
                let playing = seed / 12 % 4 != 0;
                w(c, l + 0xa4, if playing { 3 } else { 0 });
                w(c, l + 0xc4, 1);
                w(c, l + 0xc8, 1);
                w(c, l + 0xa8, (seed / 48) % 2);
                // The current entry's skippable flag (bit 0).
                w(c, l + 0xc + 8, (seed / 12 % 2) | 2);
            }
        }
        // The world, the race and its riders.
        w(c, GAME_GP.wrapping_sub(0x848), SE_WORLD);
        w(c, SE_WORLD + 0x84, SE_GAME);
        w(c, SE_GAME + 0xc, SE_RACE);
        w(c, SE_GAME + 0x48, SE_TABLE);
        w(c, SE_GAME + 0x94, SE_HUD);
        w(c, SE_HUD + 4, r.next_u32() % 4);
        let riders = seed / 5 % 3;
        w(c, SE_RACE + 0x7c, riders);
        for i in 0..2u32 {
            let rider = SE_RIDERS + 0x1000 * i;
            let binding = rider + 0x100;
            let flag = rider + 0x200;
            w(c, SE_RACE + 0x40 + 4 * i, rider);
            w(c, rider + 0xdf0, binding);
            w(c, binding, flag);
            w(c, flag, (r.next_u32() % 3 != 0) as u32);
            w(c, binding + 4, SE_MAP);
        }
        // The input map: the skip binding (0x6f) is one VM stop.
        w(c, SE_MAP + 4, SE_MAP + 0x80);
        w(c, SE_MAP + 0x14, SE_MAP + 0x400);
        w(c, SE_MAP + 0x80 + 4 * 0x6f, 0);
        w(c, SE_MAP + 0x400, STOP_OPCODE);
        w(c, INPUT_VM_TABLE + 4 * STOP_OPCODE, INPUT_VM_STOP);
        // The VM's result (left in the evaluator's frame): pressed or not.
        w(
            c,
            SP - 0x70 - 0x10 - 0x1d0 + 8,
            if seed % 2 == 0 { 0 } else { 1.0f32.to_bits() },
        );
        // The UI state table: empty, or the HUD state (named "").
        clear(c, SE_TABLE, 0x40);
        if seed % 4 == 1 {
            let node = SE_TABLE + 0x80;
            let sentinel = SE_TABLE + 0xc0;
            w(c, SE_TABLE + 0x18 + 4, node);
            w(c, node, sentinel);
            w(c, node + 4, sentinel);
            w(c, node + 0xc, hash);
            w(c, sentinel + 4, sentinel);
            w(c, sentinel, sentinel);
        }
        c.g[A0][0] = sx(e);
        c.pc = 0x0027_8720;
        r
    }

    driven!(gen_engine_update, ee::s07::f_00278720__generated);

    driven!(hand_engine_update, script_engine_update);

    #[test]
    fn script_engine_update_events_match() {
        let hash = empty_name_hash();
        check_events(gen_engine_update, hand_engine_update, 48, &|c, seed| {
            let mut r = script_engine_fixture(c, seed, hash);
            schedule(c, &mut r, seed, 0x0027_8720)
        });
    }

    // ---------------------------------------------- ScriptAudioObj_UpdateSounds

    // ---------------------------------------------- ScriptEngine_PollAsyncLoads

    use std::ptr::addr_of_mut;

    use std::sync::atomic::AtomicUsize;

    // ----------------------------------------------------------------------
    // ScriptEngine_GetTargetPose

    use crate::difftest::fakes::fake;

    use crate::difftest::fakes::LOG_COUNT;

    // --------------------------------------- ScriptEngine_IsObjBoundToProcess

    // ------------------------------------------ ScriptEngine_GetTargetObject

    pub(crate) fn w_5(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// Gate and scripted results of this module's fakes (by call index & 7).
    pub(crate) const OC423_CTRL: u32 = DATA + 0xf_e000;

    pub(crate) const OC423_MAGIC: u32 = 0x0423_a11e;

    pub(crate) const OC423_RET: u32 = OC423_CTRL + 0x10;

    /// Log the call like every fake, then return the scripted result for this
    /// call index (sign-extended in v0, raw bits in f0).
    pub(crate) fn oc423_fake_call(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(LOG_COUNT);
        let ra = c.g[RA][0] as u32;
        fake(c, addr, ra);
        if c.pc == ra {
            let word = c.bus.read32(OC423_RET + 4 * (n & 7));
            c.g[V0][0] = sx(word);
            c.f[0] = word;
        }
    }

    macro_rules! oc423_fake {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC423_CTRL) != OC423_MAGIC {
                    return fall_back(c, &$prev, $gen);
                }
                oc423_fake_call(c, $addr);
            }
        };
    }
    pub(crate) use oc423_fake;

    // The real ScriptData_GetBankList forwards to InSeq_GetHeaderExtra.

    // The real ScriptAnimBankMan_AddBank takes its short path (bank found).

    /// Gate word of this module's callee fakes (written by `oc427_base`).
    pub(crate) const OC427_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC427_MAGIC: u32 = 0x0c42_7a11;

    /// Result queues of the faked callees: `[head, len, values: u64 x 30]`,
    /// 0x100 bytes per callee, in the order of `OC427_CALLEES`.
    pub(crate) const OC427_QUEUES: u32 = OC427_CTRL + 0x100;

    /// The callees the gated fakes stand in for (all have override slots).
    pub(crate) const OC427_CALLEES: &[u32] = &[
        0x0028_3d28, // ScriptCmdQueue_Count
        0x0028_3d70, // ScriptCmdQueue_At
        0x0027_7dd8, // ScriptList_IsMovieEntry
        0x0027_95d0, // ScriptEngine_SpawnScript
        0x0027_9528, // ScriptEngine_SpawnChosenScript
        0x0028_38e8, // ScriptMovie_Open
        0x0027_3dc0, // InSeq_ChannelStop
        0x0027_4d70, // InSeq_InstanceGetListener
        0x0027_4c20, // InSeq_InstanceGetChannel
        0x0027_43c8, // InSeq_ChannelGetId
        0x0027_3a60, // InSeq_ChannelSelectBlock
        0x0028_1c40, // ScriptViewObj_GetSlotCam
        0x0027_d2e8, // ScriptEngine_GetInstance
        0x0027_d2f0, // ScriptEngine_GetBindingProcess
        0x0011_6fa8, // cHUDFX_ctor
        0x0014_dc80, // BELibrary_GetInstance
        0x0014_dd58, // BELibrary_GetInterface
        0x0014_4bc0, // BENewRaceInt_GetTrackInfo
        0x0014_c6a0, // Bolts_LoadDB
        0x0015_67b8, // BE_ResetProfileCharacters
        0x0015_38e8, // BEMissionInt_IsCollected
        0x0014_6e98, // BENewPlayerInt_GetHumanRider
        0x0014_7398, // BENewPlayerInt_GetCharacter
        0x0014_5750, // BENewRaceInt_GetPeakRivalCharacter
        0x0014_a130, // BE_FindRiderByProfile
        0x0015_35c0, // BEMissionInt_CountCollectedOnPeak
        0x0017_6d68, // Default_3ChaseCameraAlgorithm_ctor
        0x0016_6640, // ChaseCameraAlgorithm_ComputeAngles
        0x0016_6f90, // ChaseCameraAlgorithm_BuildOutputView
        0x0016_73a0, // ChaseCameraAlgorithm_GetView
        0x0031_7e30, // operator_new_named
        0x0031_c228, // Math_Atan
        0x0031_c128, // Math_Asin
        0x0031_7e98, // EA_MemFree
        0x0031_77f0, // Rand_NextMain
        0x0031_7d70, // EA_MemAllocNamed
        0x0032_1500, // InputParser_Error
        0x0032_1af0, // InputParser_NextToken
        0x0032_3268, // InputParser_ParseConditional
        0x0031_bf60, // Math_Sin
        0x0031_c040, // Math_Cos
        0x0032_15f8, // InputParser_AllocNode
        0x0035_06d8, // DeadNode_ctor
        0x0041_6210, // memset
        0x0041_605c, // memcpy
        0x0040_d758, // expf
        0x0040_da10, // logf
        0x0012_3128, // Rider_GetCharacter
        0x0027_42e0, // GetBlockPayload
        0x0031_d790, // cCSICubicSpline_Free
        0x0031_7e50, // __builtin_delete
    ];

    pub(crate) fn oc427_queue_base(addr: u32) -> u32 {
        let i = OC427_CALLEES
            .iter()
            .position(|&a| a == addr)
            .expect("callee without a fake");
        OC427_QUEUES + 0x100 * i as u32
    }

    /// The faked callee `addr` returns `values` from its next calls (then its
    /// default hashed pointer).
    pub(crate) fn oc427_queue(c: &mut Cpu, addr: u32, values: &[u64]) {
        let q = oc427_queue_base(addr);
        c.bus.write32(q, 0);
        c.bus.write32(q + 4, values.len() as u32);
        for (i, v) in values.iter().enumerate() {
            c.bus.write64(q + 8 + 8 * i as u32, *v);
        }
    }

    /// Scrambled registers, the gate, `pc` at the entry, the fakes. `calls`
    /// bounds the call index a fake may unwind at.
    pub(crate) fn oc427_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        oc427_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.pc = entry;
        c.bus.write32(OC427_CTRL, OC427_MAGIC);
        r
    }

    pub(crate) fn oc427_gp(off: i32) -> u32 {
        (GAME_GP as i32 + off) as u32
    }

    use crate::difftest::fill;

    pub(crate) use crate::game::main::gameload::game_module_load_world;
    use ssx3_ee_rt::funcs::register_functions;
    use ssx3_ee_rt::funcs::FnEntry;

    /// Fixture controls (above the fakes' log, `DATA + 0x200000`).
    pub(crate) const OC428_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC428_MAGIC: u32 = 0x0c42_8c42;

    /// Forced results of fake callees, keyed by callee address.
    pub(crate) const OC428_FORCE: u32 = OC428_CTRL + 0x100;

    /// Scratch words the fakes' side effects read (`ReadFields` results...).
    pub(crate) const OC428_AUX: u32 = OC428_CTRL + 0x8000;

    /// Switch the gated fakes on for this machine.
    pub(crate) fn oc428_gate(c: &mut Cpu) {
        c.bus.write32(OC428_CTRL, OC428_MAGIC);
    }

    /// A fake callee: log (`fakes::fake`), then the forced result, then
    /// the callee-specific side effects.
    pub(crate) fn oc428_fake_call(c: &mut Cpu, addr: u32, ra: u32) {
        let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let slot = OC428_FORCE + ((addr >> 2) % 0x7ff) * 8;
        if c.bus.read32(slot) != 0 {
            c.g[V0][0] = c.bus.read32(slot + 4) as u64;
        }
        match addr {
            // ScriptView_ReadFields(view, info): info = { count, first node }.
            0x0027_c8e0 => {
                let count = c.bus.read32(OC428_AUX);
                let first = c.bus.read32(OC428_AUX + 4);
                c.bus.write32(a1, count);
                c.bus.write32(a1 + 4, first);
            }
            // BELibrary_GetInterface(lib, n): the fixture's interface objects.
            0x0014_dd58 => {
                let w = if a1 == 0 {
                    OC428_AUX + 0x10
                } else {
                    OC428_AUX + 0x14
                };
                c.g[V0][0] = c.bus.read32(w) as u64;
            }
            // ComputerActorRider_ctor: a new object whose +0x18 is its rider.
            0x0010_8c80 => {
                let obj = c.g[V0][0] as u32;
                if obj != 0 {
                    c.bus.write32(obj + 0x18, OC428_AUX + 0x8000);
                }
            }
            // Rider_LoadStep(rider): the rider is loaded (state 7).
            0x0011_c298 => c.bus.write32(a0 + 0x880, 7),
            _ => {}
        }
    }

    macro_rules! oc428_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC428_CTRL) != OC428_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    oc428_fake_call(c, $addr, ra);
                }
            )*

            /// Hooks the gated fakes into the callees' override slots (once
            /// per process; with the gate off they run what the slots held).
            pub(crate) fn oc428_install_fakes() {
                $( fakes::hook(addr_of_mut!(ee::$shard::$slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc428_fakes! {
        (oc428_fake_00224da0, 0x0022_4da0, s05, OVERRIDE_00224DA0, f_00224da0__generated),
        (oc428_fake_00224df0, 0x0022_4df0, s05, OVERRIDE_00224DF0, f_00224df0__generated),
        (oc428_fake_00317d70, 0x0031_7d70, s10, OVERRIDE_00317D70, f_00317d70__generated),
        (oc428_fake_003660a8, 0x0036_60a8, s12, OVERRIDE_003660A8, f_003660a8__generated),
        (oc428_fake_00362cc8, 0x0036_2cc8, s12, OVERRIDE_00362CC8, f_00362cc8__generated),
        (oc428_fake_00230698, 0x0023_0698, s06, OVERRIDE_00230698, f_00230698__generated),
        (oc428_fake_002e4578, 0x002e_4578, s09, OVERRIDE_002E4578, f_002e4578__generated),
        (oc428_fake_002ea820, 0x002e_a820, s09, OVERRIDE_002EA820, f_002ea820__generated),
        (oc428_fake_00317670, 0x0031_7670, s10, OVERRIDE_00317670, f_00317670__generated),
        (oc428_fake_0039f9d8, 0x0039_f9d8, s13, OVERRIDE_0039F9D8, f_0039f9d8__generated),
        (oc428_fake_00277598, 0x0027_7598, s07, OVERRIDE_00277598, f_00277598__generated),
        (oc428_fake_002e4ce8, 0x002e_4ce8, s09, OVERRIDE_002E4CE8, f_002e4ce8__generated),
        (oc428_fake_002e4d70, 0x002e_4d70, s09, OVERRIDE_002E4D70, f_002e4d70__generated),
        (oc428_fake_002ebba8, 0x002e_bba8, s09, OVERRIDE_002EBBA8, f_002ebba8__generated),
        (oc428_fake_002ebe20, 0x002e_be20, s09, OVERRIDE_002EBE20, f_002ebe20__generated),
        (oc428_fake_0027c8e0, 0x0027_c8e0, s07, OVERRIDE_0027C8E0, f_0027c8e0__generated),
        (oc428_fake_00281ac8, 0x0028_1ac8, s07, OVERRIDE_00281AC8, f_00281ac8__generated),
        (oc428_fake_00281c68, 0x0028_1c68, s07, OVERRIDE_00281C68, f_00281c68__generated),
        (oc428_fake_003177f0, 0x0031_77f0, s10, OVERRIDE_003177F0, f_003177f0__generated),
        (oc428_fake_00317e30, 0x0031_7e30, s10, OVERRIDE_00317E30, f_00317e30__generated),
        (oc428_fake_00317e98, 0x0031_7e98, s10, OVERRIDE_00317E98, f_00317e98__generated),
        (oc428_fake_0030bac8, 0x0030_bac8, s10, OVERRIDE_0030BAC8, f_0030bac8__generated),
        (oc428_fake_002224a8, 0x0022_24a8, s05, OVERRIDE_002224A8, f_002224a8__generated),
        (oc428_fake_002224b8, 0x0022_24b8, s05, OVERRIDE_002224B8, f_002224b8__generated),
        (oc428_fake_00225b90, 0x0022_5b90, s05, OVERRIDE_00225B90, f_00225b90__generated),
        (oc428_fake_00226600, 0x0022_6600, s05, OVERRIDE_00226600, f_00226600__generated),
        (oc428_fake_003a6c68, 0x003a_6c68, s13, OVERRIDE_003A6C68, f_003a6c68__generated),
        (oc428_fake_003a6c98, 0x003a_6c98, s13, OVERRIDE_003A6C98, f_003a6c98__generated),
        (oc428_fake_003a9800, 0x003a_9800, s13, OVERRIDE_003A9800, f_003a9800__generated),
        (oc428_fake_00309b70, 0x0030_9b70, s10, OVERRIDE_00309B70, f_00309b70__generated),
        (oc428_fake_00144d70, 0x0014_4d70, s01, OVERRIDE_00144D70, f_00144d70__generated),
        (oc428_fake_00147220, 0x0014_7220, s01, OVERRIDE_00147220, f_00147220__generated),
        (oc428_fake_00147338, 0x0014_7338, s01, OVERRIDE_00147338, f_00147338__generated),
        (oc428_fake_00147398, 0x0014_7398, s01, OVERRIDE_00147398, f_00147398__generated),
        (oc428_fake_0014dc80, 0x0014_dc80, s01, OVERRIDE_0014DC80, f_0014dc80__generated),
        (oc428_fake_0014dd58, 0x0014_dd58, s01, OVERRIDE_0014DD58, f_0014dd58__generated),
        (oc428_fake_00108c80, 0x0010_8c80, s00, OVERRIDE_00108C80, f_00108c80__generated),
        (oc428_fake_0010c758, 0x0010_c758, s00, OVERRIDE_0010C758, f_0010c758__generated),
        (oc428_fake_0010c9a8, 0x0010_c9a8, s00, OVERRIDE_0010C9A8, f_0010c9a8__generated),
        (oc428_fake_0012b698, 0x0012_b698, s00, OVERRIDE_0012B698, f_0012b698__generated),
        (oc428_fake_00147290, 0x0014_7290, s01, OVERRIDE_00147290, f_00147290__generated),
        (oc428_fake_00147618, 0x0014_7618, s01, OVERRIDE_00147618, f_00147618__generated),
        (oc428_fake_0011bb40, 0x0011_bb40, s00, OVERRIDE_0011BB40, f_0011bb40__generated),
        (oc428_fake_00144bc0, 0x0014_4bc0, s01, OVERRIDE_00144BC0, f_00144bc0__generated),
        (oc428_fake_0022cce8, 0x0022_cce8, s05, OVERRIDE_0022CCE8, f_0022cce8__generated),
        (oc428_fake_0022d278, 0x0022_d278, s05, OVERRIDE_0022D278, f_0022d278__generated),
        (oc428_fake_0022d8d8, 0x0022_d8d8, s05, OVERRIDE_0022D8D8, f_0022d8d8__generated),
        (oc428_fake_002b6aa0, 0x002b_6aa0, s08, OVERRIDE_002B6AA0, f_002b6aa0__generated),
        (oc428_fake_002dbf80, 0x002d_bf80, s09, OVERRIDE_002DBF80, f_002dbf80__generated),
        (oc428_fake_00318260, 0x0031_8260, s10, OVERRIDE_00318260, f_00318260__generated),
        (oc428_fake_003182d8, 0x0031_82d8, s10, OVERRIDE_003182D8, f_003182d8__generated),
        (oc428_fake_00318448, 0x0031_8448, s10, OVERRIDE_00318448, f_00318448__generated),
        (oc428_fake_00318630, 0x0031_8630, s10, OVERRIDE_00318630, f_00318630__generated),
        (oc428_fake_003186d0, 0x0031_86d0, s10, OVERRIDE_003186D0, f_003186d0__generated),
        (oc428_fake_00334800, 0x0033_4800, s11, OVERRIDE_00334800, f_00334800__generated),
        (oc428_fake_00353ac0, 0x0035_3ac0, s11, OVERRIDE_00353AC0, f_00353ac0__generated),
        (oc428_fake_003a6928, 0x003a_6928, s13, OVERRIDE_003A6928, f_003a6928__generated),
        (oc428_fake_003e5398, 0x003e_5398, s14, OVERRIDE_003E5398, f_003e5398__generated),
        (oc428_fake_00117540, 0x0011_7540, s00, OVERRIDE_00117540, f_00117540__generated),
        (oc428_fake_001172e0, 0x0011_72e0, s00, OVERRIDE_001172E0, f_001172e0__generated),
        (oc428_fake_0011b698, 0x0011_b698, s00, OVERRIDE_0011B698, f_0011b698__generated),
        (oc428_fake_0010fcd8, 0x0010_fcd8, s00, OVERRIDE_0010FCD8, f_0010fcd8__generated),
        (oc428_fake_00270070, 0x0027_0070, s07, OVERRIDE_00270070, f_00270070__generated),
        (oc428_fake_0014f7a8, 0x0014_f7a8, s01, OVERRIDE_0014F7A8, f_0014f7a8__generated),
        (oc428_fake_00117520, 0x0011_7520, s00, OVERRIDE_00117520, f_00117520__generated),
        (oc428_fake_00120d58, 0x0012_0d58, s00, OVERRIDE_00120D58, f_00120d58__generated),
        (oc428_fake_00125958, 0x0012_5958, s00, OVERRIDE_00125958, f_00125958__generated),
        (oc428_fake_0011c298, 0x0011_c298, s00, OVERRIDE_0011C298, f_0011c298__generated),
    }

    /// `cGame_loadTrack` makes about 40 calls, most unported. Like
    /// `cGame_load`'s test it runs in a child process (this test binary, this
    /// one test, `--exact`) whose function table holds only the stub below:
    /// every other callee misses the table and lands in the logging fake. A
    /// table swap in the shared test process would race with the other tests.
    pub(crate) const OC428_CHILD_ENV: &str = "SSX3_OC428_LOADWORLD_CHILD";

    /// `SectionMan_IsEventLoaded`: 0 for the first `n` calls (`n` at
    /// `CTRL + 0x20`), then the fake's non-zero pointer.
    pub(crate) fn oc428_stub_event_loaded(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        let n = c.bus.read32(OC428_CTRL + 0x24);
        c.bus.write32(OC428_CTRL + 0x24, n + 1);
        fakes::fake(c, 0x0022_d278, ret);
        if c.pc == ret && n < c.bus.read32(OC428_CTRL + 0x20) {
            c.g[V0][0] = 0;
        }
    }

    pub(crate) static OC428_STUBS: [FnEntry; 1] = [FnEntry {
        start: 0x0022_d278,
        end: 0x0022_d27c,
        f: oc428_stub_event_loaded,
    }];

    /// The fixture for one seed: the game object (world, big file, section
    /// manager fields), the replay switch, the wait loop's length (0-2 extra
    /// rounds).
    pub(crate) fn oc428_load_world_setup(c: &mut Cpu, seed: u32) {
        if std::env::var_os(OC428_CHILD_ENV).is_some() {
            register_functions(&OC428_STUBS);
        }
        let mut r = machine(c, seed, 0x22f6b0, 44);
        c.pc = 0x0022_f6b0;
        let (this, world, world_data) = (DATA + 0x6_0000, DATA + 0x6_1000, DATA + 0x6_2000);
        fill(c, &mut r, this, 0x40);
        c.bus.write32(this + 0x10, world);
        c.bus.write32(world, world_data);
        c.bus.write32(GAME_GP - 0x1f38, (seed % 2) as u32);
        c.bus.write32(GAME_GP + 0xda0, r.next_u32());
        c.bus.write32(OC428_CTRL + 0x20, (seed / 2) % 3);
        c.g[A0][0] = sx(this);
    }

    pub(crate) fn oc428_load_world_checked() {
        fakes::covered(
            ee::s06::f_0022f6b0__generated,
            game_module_load_world,
            90,
            &oc428_load_world_setup,
        );
    }

    /// `cGame_loadTrack` against the generated body (strict: the arguments
    /// of all calls): replay and race location names, the section wait loop
    /// of 0-2 rounds, unwinds at random call indices.
    #[test]
    fn game_module_load_world_matches() {
        if std::env::var_os(OC428_CHILD_ENV).is_some() {
            return oc428_load_world_checked();
        }
        let name = format!(
            "{}::game_module_load_world_matches",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(OC428_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    // The events test for `BEAggressionInt_DecayAll` was dropped: its loop never reaches a scheduled event on any bounded fixture.

    /// Fixture controls (above the fakes' log, `DATA + 0x200000`).
    pub(crate) const OC433_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC433_MAGIC: u32 = 0x0c43_3c43;

    /// Forced results of fake callees: one 0x40-byte slot per callee address.
    pub(crate) const OC433_FORCE: u32 = OC433_CTRL + 0x100;

    /// Fixture objects live here: above the zeroed region the fakes' pointer
    /// results fall in (`DATA..DATA + 0x40000`).
    pub(crate) const OC433_FIX: u32 = DATA + 0x4_0000;

    /// A 32-bit word of test data.
    pub(crate) fn oc433_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A word at `gp + off`.
    pub(crate) fn oc433_gp(c: &mut Cpu, off: i32, v: u32) {
        c.bus.write32((GAME_GP as i32 + off) as u32, v);
    }

    pub(crate) fn oc433_slot(addr: u32) -> u32 {
        OC433_FORCE + ((addr >> 2) % 0x3fd) * 0x40
    }

    /// Force the results (`v0`, sign-extended) of the successive calls of fake
    /// callee `addr` (the last value repeats).
    pub(crate) fn oc433_force(c: &mut Cpu, addr: u32, vals: &[i32]) {
        let s = oc433_slot(addr);
        c.bus.write32(s, vals.len() as u32);
        c.bus.write32(s + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(s + 8 + 4 * i as u32, *v as u32);
        }
    }

    /// A fake callee: log (`fakes::fake`), then the forced result if any.
    pub(crate) fn oc433_fake_call(c: &mut Cpu, addr: u32, ra: u32) {
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let s = oc433_slot(addr);
        let n = c.bus.read32(s);
        if n != 0 {
            let i = c.bus.read32(s + 4);
            c.bus.write32(s + 4, i + 1);
            let v = c.bus.read32(s + 8 + 4 * i.min(n - 1));
            c.g[V0][0] = sx(v);
        }
    }

    macro_rules! oc433_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                pub(crate) fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC433_CTRL) != OC433_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    oc433_fake_call(c, $addr, ra);
                }
            )*

            /// Hooks the gated fakes into the callees' override slots (once
            /// per process; with the gate off they run what the slots held).
            fn oc433_install_fakes() {
                $( fakes::hook(addr_of_mut!(ee::$shard::$slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc433_fakes! {
        (oc433_fake_00101310, 0x0010_1310, s00, OVERRIDE_00101310, f_00101310__generated),
        (oc433_fake_001033b0, 0x0010_33b0, s00, OVERRIDE_001033B0, f_001033b0__generated),
        (oc433_fake_00113b10, 0x0011_3b10, s00, OVERRIDE_00113B10, f_00113b10__generated),
        (oc433_fake_00144bc0, 0x0014_4bc0, s01, OVERRIDE_00144BC0, f_00144bc0__generated),
        (oc433_fake_00145dd0, 0x0014_5dd0, s01, OVERRIDE_00145DD0, f_00145dd0__generated),
        (oc433_fake_0014dc80, 0x0014_dc80, s01, OVERRIDE_0014DC80, f_0014dc80__generated),
        (oc433_fake_0014dd58, 0x0014_dd58, s01, OVERRIDE_0014DD58, f_0014dd58__generated),
        (oc433_fake_0014de68, 0x0014_de68, s01, OVERRIDE_0014DE68, f_0014de68__generated),
        (oc433_fake_0015cd80, 0x0015_cd80, s01, OVERRIDE_0015CD80, f_0015cd80__generated),
        (oc433_fake_0015cf80, 0x0015_cf80, s01, OVERRIDE_0015CF80, f_0015cf80__generated),
        (oc433_fake_0015d698, 0x0015_d698, s01, OVERRIDE_0015D698, f_0015d698__generated),
        (oc433_fake_0015e030, 0x0015_e030, s01, OVERRIDE_0015E030, f_0015e030__generated),
        (oc433_fake_001619a8, 0x0016_19a8, s01, OVERRIDE_001619A8, f_001619a8__generated),
        (oc433_fake_00161a60, 0x0016_1a60, s01, OVERRIDE_00161A60, f_00161a60__generated),
        (oc433_fake_00162060, 0x0016_2060, s01, OVERRIDE_00162060, f_00162060__generated),
        (oc433_fake_00162310, 0x0016_2310, s01, OVERRIDE_00162310, f_00162310__generated),
        (oc433_fake_00168fe8, 0x0016_8fe8, s02, OVERRIDE_00168FE8, f_00168fe8__generated),
        (oc433_fake_00176d68, 0x0017_6d68, s02, OVERRIDE_00176D68, f_00176d68__generated),
        (oc433_fake_002300f0, 0x0023_00f0, s06, OVERRIDE_002300F0, f_002300f0__generated),
        (oc433_fake_00233aa0, 0x0023_3aa0, s06, OVERRIDE_00233AA0, f_00233aa0__generated),
        (oc433_fake_00234be8, 0x0023_4be8, s06, OVERRIDE_00234BE8, f_00234be8__generated),
        (oc433_fake_00238510, 0x0023_8510, s06, OVERRIDE_00238510, f_00238510__generated),
        (oc433_fake_0026d5e8, 0x0026_d5e8, s07, OVERRIDE_0026D5E8, f_0026d5e8__generated),
        (oc433_fake_0026f228, 0x0026_f228, s07, OVERRIDE_0026F228, f_0026f228__generated),
        (oc433_fake_0026f7b8, 0x0026_f7b8, s07, OVERRIDE_0026F7B8, f_0026f7b8__generated),
        (oc433_fake_00272cc0, 0x0027_2cc0, s07, OVERRIDE_00272CC0, f_00272cc0__generated),
        (oc433_fake_00275920, 0x0027_5920, s07, OVERRIDE_00275920, f_00275920__generated),
        (oc433_fake_00276868, 0x0027_6868, s07, OVERRIDE_00276868, f_00276868__generated),
        (oc433_fake_00277450, 0x0027_7450, s07, OVERRIDE_00277450, f_00277450__generated),
        (oc433_fake_00277598, 0x0027_7598, s07, OVERRIDE_00277598, f_00277598__generated),
        (oc433_fake_002776e0, 0x0027_76e0, s07, OVERRIDE_002776E0, f_002776e0__generated),
        (oc433_fake_00277778, 0x0027_7778, s07, OVERRIDE_00277778, f_00277778__generated),
        (oc433_fake_00277dd8, 0x0027_7dd8, s07, OVERRIDE_00277DD8, f_00277dd8__generated),
        (oc433_fake_00277f08, 0x0027_7f08, s07, OVERRIDE_00277F08, f_00277f08__generated),
        (oc433_fake_00279370, 0x0027_9370, s07, OVERRIDE_00279370, f_00279370__generated),
        (oc433_fake_0027bf90, 0x0027_bf90, s07, OVERRIDE_0027BF90, f_0027bf90__generated),
        (oc433_fake_0027cc28, 0x0027_cc28, s07, OVERRIDE_0027CC28, f_0027cc28__generated),
        (oc433_fake_0027d0c0, 0x0027_d0c0, s07, OVERRIDE_0027D0C0, f_0027d0c0__generated),
        (oc433_fake_0027d2e8, 0x0027_d2e8, s07, OVERRIDE_0027D2E8, f_0027d2e8__generated),
        (oc433_fake_00281a50, 0x0028_1a50, s07, OVERRIDE_00281A50, f_00281a50__generated),
        (oc433_fake_00282540, 0x0028_2540, s07, OVERRIDE_00282540, f_00282540__generated),
        (oc433_fake_00282798, 0x0028_2798, s07, OVERRIDE_00282798, f_00282798__generated),
        (oc433_fake_00283430, 0x0028_3430, s07, OVERRIDE_00283430, f_00283430__generated),
        (oc433_fake_00283440, 0x0028_3440, s07, OVERRIDE_00283440, f_00283440__generated),
        (oc433_fake_00283818, 0x0028_3818, s07, OVERRIDE_00283818, f_00283818__generated),
        (oc433_fake_00283d28, 0x0028_3d28, s07, OVERRIDE_00283D28, f_00283d28__generated),
        (oc433_fake_00283d70, 0x0028_3d70, s07, OVERRIDE_00283D70, f_00283d70__generated),
        (oc433_fake_00288ae0, 0x0028_8ae0, s07, OVERRIDE_00288AE0, f_00288ae0__generated),
        (oc433_fake_0028b180, 0x0028_b180, s07, OVERRIDE_0028B180, f_0028b180__generated),
        (oc433_fake_002ad5f0, 0x002a_d5f0, s08, OVERRIDE_002AD5F0, f_002ad5f0__generated),
        (oc433_fake_00308988, 0x0030_8988, s10, OVERRIDE_00308988, f_00308988__generated),
        (oc433_fake_00308c60, 0x0030_8c60, s10, OVERRIDE_00308C60, f_00308c60__generated),
        (oc433_fake_00308f38, 0x0030_8f38, s10, OVERRIDE_00308F38, f_00308f38__generated),
        (oc433_fake_00309e50, 0x0030_9e50, s10, OVERRIDE_00309E50, f_00309e50__generated),
        (oc433_fake_0030b058, 0x0030_b058, s10, OVERRIDE_0030B058, f_0030b058__generated),
        (oc433_fake_0030b928, 0x0030_b928, s10, OVERRIDE_0030B928, f_0030b928__generated),
        (oc433_fake_0030c390, 0x0030_c390, s10, OVERRIDE_0030C390, f_0030c390__generated),
        (oc433_fake_0030c738, 0x0030_c738, s10, OVERRIDE_0030C738, f_0030c738__generated),
        (oc433_fake_00316898, 0x0031_6898, s10, OVERRIDE_00316898, f_00316898__generated),
        (oc433_fake_00317670, 0x0031_7670, s10, OVERRIDE_00317670, f_00317670__generated),
        (oc433_fake_00317d70, 0x0031_7d70, s10, OVERRIDE_00317D70, f_00317d70__generated),
        (oc433_fake_00317e30, 0x0031_7e30, s10, OVERRIDE_00317E30, f_00317e30__generated),
        (oc433_fake_00326c60, 0x0032_6c60, s10, OVERRIDE_00326C60, f_00326c60__generated),
        (oc433_fake_00370018, 0x0037_0018, s12, OVERRIDE_00370018, f_00370018__generated),
        (oc433_fake_003705e0, 0x0037_05e0, s12, OVERRIDE_003705E0, f_003705e0__generated),
        (oc433_fake_0039f840, 0x0039_f840, s13, OVERRIDE_0039F840, f_0039f840__generated),
        (oc433_fake_003a8528, 0x003a_8528, s13, OVERRIDE_003A8528, f_003a8528__generated),
        (oc433_fake_003a9800, 0x003a_9800, s13, OVERRIDE_003A9800, f_003a9800__generated),
        (oc433_fake_003a9858, 0x003a_9858, s13, OVERRIDE_003A9858, f_003a9858__generated),
        (oc433_fake_003e6448, 0x003e_6448, s14, OVERRIDE_003E6448, f_003e6448__generated),
        (oc433_fake_003e6574, 0x003e_6574, s14, OVERRIDE_003E6574, f_003e6574__generated),
        (oc433_fake_00417828, 0x0041_7828, s15, OVERRIDE_00417828, f_00417828__generated),
    }

    /// Run `hand` against the generated body (`generated`, entered at `entry`)
    /// over `seeds` fixtures: scrambled registers, the gated fakes on, the
    /// BELibrary dummy set, and `setup` for the function's own data. `calls`
    /// is the most fake calls a path makes (the unwind index is drawn below it).
    pub(crate) fn oc433_run(
        generated: GuestFn,
        hand: GuestFn,
        entry: u32,
        calls: u32,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        oc433_install_fakes();
        fakes::covered(generated, hand, seeds, &|c, seed| {
            let mut r = machine(c, seed, entry as u64, calls);
            c.bus.write32(OC433_CTRL, OC433_MAGIC);
            c.bus.write32(GAME_GP - 0x1f04, DATA + 0x8000);
            c.pc = entry;
            setup(c, &mut r, seed);
        });
    }

    // -- trivial leaves ----------------------------------------------------------

    // ---------------------------------------------------- ScriptEngine_*.

    /// Fixture gate: the fakes below run their own code only when this word
    /// holds [`OC554_MAGIC`] in the test machine; otherwise they run the body
    /// they replaced (shared test binary).
    pub(crate) const OC554_GATE: u32 = DATA + 0xf_0000;

    /// The process handle lookup fake returns this pointer (0 for none).
    pub(crate) const OC554_CELL: u32 = DATA + 0xf_0004;

    pub(crate) const OC554_MAGIC: u32 = 0x0554_0ca5;

    /// A gated fake: logs the call through the difftest fakes (arguments and
    /// registers reach the RAM log) when the gate is on.
    macro_rules! oc554_gated {
        ($fake:ident, $prev:ident, $install:ident, $slot:path, $generated:path, $target:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC554_GATE) != OC554_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
            fn $install() {
                fakes::hook(addr_of_mut!($slot), $fake, &$prev);
            }
        };
    }

    oc554_gated!(
        oc554_fake_set_binding,
        OC554_PREV_SET_BINDING,
        oc554_install_set_binding,
        ee::s07::OVERRIDE_0027D688,
        ee::s07::f_0027d688__generated,
        0x0027_d688
    );

    oc554_gated!(
        oc554_fake_set_owner,
        OC554_PREV_SET_OWNER,
        oc554_install_set_owner,
        ee::s07::OVERRIDE_0027D680,
        ee::s07::f_0027d680__generated,
        0x0027_d680
    );

    oc554_gated!(
        oc554_fake_stop_all,
        OC554_PREV_STOP_ALL,
        oc554_install_stop_all,
        ee::s07::OVERRIDE_00282390,
        ee::s07::f_00282390__generated,
        0x0028_2390
    );

    oc554_gated!(
        oc554_fake_kill_all,
        OC554_PREV_KILL_ALL,
        oc554_install_kill_all,
        ee::s07::OVERRIDE_002823F0,
        ee::s07::f_002823f0__generated,
        0x0028_23f0
    );

    oc554_gated!(
        oc554_fake_remove_all,
        OC554_PREV_REMOVE_ALL,
        oc554_install_remove_all,
        ee::s07::OVERRIDE_0027D050,
        ee::s07::f_0027d050__generated,
        0x0027_d050
    );

    oc554_gated!(
        oc554_fake_in_seq_dtor,
        OC554_PREV_IN_SEQ_DTOR,
        oc554_install_in_seq_dtor,
        ee::s07::OVERRIDE_002728D0,
        ee::s07::f_002728d0__generated,
        0x0027_28d0
    );

    oc554_gated!(
        oc554_fake_reset_table,
        OC554_PREV_RESET_TABLE,
        oc554_install_reset_table,
        ee::s07::OVERRIDE_002828B8,
        ee::s07::f_002828b8__generated,
        0x0028_28b8
    );

    oc554_gated!(
        oc554_fake_mem_free,
        OC554_PREV_MEM_FREE,
        oc554_install_mem_free,
        ee::s10::OVERRIDE_00317E98,
        ee::s10::f_00317e98__generated,
        0x0031_7e98
    );

    oc554_gated!(
        oc554_fake_delete,
        OC554_PREV_DELETE,
        oc554_install_delete,
        ee::s10::OVERRIDE_00317E50,
        ee::s10::f_00317e50__generated,
        0x0031_7e50
    );

    oc554_gated!(
        oc554_fake_script_obj_dtor,
        OC554_PREV_SCRIPT_OBJ_DTOR,
        oc554_install_script_obj_dtor,
        ee::s07::OVERRIDE_00283228,
        ee::s07::f_00283228__generated,
        0x0028_3228
    );

    oc554_gated!(
        oc554_fake_pause_all,
        OC554_PREV_PAUSE_ALL,
        oc554_install_pause_all,
        ee::s07::OVERRIDE_00272BF8,
        ee::s07::f_00272bf8__generated,
        0x0027_2bf8
    );

    oc554_gated!(
        oc554_fake_resume_all,
        OC554_PREV_RESUME_ALL,
        oc554_install_resume_all,
        ee::s07::OVERRIDE_00272C70,
        ee::s07::f_00272c70__generated,
        0x0027_2c70
    );

    oc554_gated!(
        oc554_fake_set_speed,
        OC554_PREV_SET_SPEED,
        oc554_install_set_speed,
        ee::s07::OVERRIDE_00274808,
        ee::s07::f_00274808__generated,
        0x0027_4808
    );

    oc554_gated!(
        oc554_fake_async_play,
        OC554_PREV_ASYNC_PLAY,
        oc554_install_async_play,
        ee::s06::OVERRIDE_00253860,
        ee::s06::f_00253860__generated,
        0x0025_3860
    );

    oc554_gated!(
        oc554_fake_force_off,
        OC554_PREV_FORCE_OFF,
        oc554_install_force_off,
        ee::s09::OVERRIDE_002EA820,
        ee::s09::f_002ea820__generated,
        0x002e_a820
    );

    oc554_gated!(
        oc554_fake_pause_sfx,
        OC554_PREV_PAUSE_SFX,
        oc554_install_pause_sfx,
        ee::s08::OVERRIDE_0029CE28,
        ee::s08::f_0029ce28__generated,
        0x0029_ce28
    );

    oc554_gated!(
        oc554_fake_audio_instance,
        OC554_PREV_AUDIO_INSTANCE,
        oc554_install_audio_instance,
        ee::s07::OVERRIDE_0028B180,
        ee::s07::f_0028b180__generated,
        0x0028_b180
    );

    oc554_gated!(
        oc554_fake_ticks,
        OC554_PREV_TICKS,
        oc554_install_ticks,
        ee::s14::OVERRIDE_003E4E98,
        ee::s14::f_003e4e98__generated,
        0x003e_4e98
    );

    oc554_gated!(
        oc554_fake_operator_new,
        OC554_PREV_OPERATOR_NEW,
        oc554_install_operator_new,
        ee::s10::OVERRIDE_00317E30,
        ee::s10::f_00317e30__generated,
        0x0031_7e30
    );

    /// `ScriptEngine_GetProcess` (0x282cb0) returns the process named by the
    /// fixture's cell when the gate is on.
    pub(crate) static OC554_PREV_GET_PROCESS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc554_fake_get_process(c: &mut Cpu) {
        if c.bus.read32(OC554_GATE) != OC554_MAGIC {
            return fakes::fall_back(c, &OC554_PREV_GET_PROCESS, ee::s07::f_00282cb0__generated);
        }
        c.g[V0][0] = c.bus.read32(OC554_CELL) as u64;
        ret(c);
    }

    /// Hooks every gated fake of this module (idempotent).
    pub(crate) fn oc554_install_fakes() {
        oc554_install_set_binding();
        oc554_install_set_owner();
        oc554_install_stop_all();
        oc554_install_kill_all();
        oc554_install_remove_all();
        oc554_install_in_seq_dtor();
        oc554_install_reset_table();
        oc554_install_mem_free();
        oc554_install_delete();
        oc554_install_script_obj_dtor();
        oc554_install_pause_all();
        oc554_install_resume_all();
        oc554_install_set_speed();
        oc554_install_async_play();
        oc554_install_force_off();
        oc554_install_pause_sfx();
        oc554_install_audio_instance();
        oc554_install_ticks();
        oc554_install_operator_new();
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00282CB0),
            oc554_fake_get_process,
            &OC554_PREV_GET_PROCESS,
        );
    }

    /// The machine with the fakes on, and the sound-bank fixture.
    pub(crate) fn oc554_gate_on(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        oc554_install_fakes();
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write32(OC554_GATE, OC554_MAGIC);
        r
    }

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }
}
