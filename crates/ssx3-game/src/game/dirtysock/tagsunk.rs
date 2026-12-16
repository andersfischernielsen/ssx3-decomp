//! `src/dirtysock/tagsunk.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
#[cfg(test)]
use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::VSlot;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::camera::trigger::cameratriggerfactory::at as at_2;

pub(crate) use crate::game::camera::trigger::cameratriggerfactory::lw_at as lw_at_5;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::open;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::spv;

pub(crate) use crate::game::fe::feasyncfile::gp_7 as gp_11;

pub(crate) use crate::game::fe::feasyncfile::gpa;

pub(crate) use crate::game::fe::feasyncfile::lw_3;

pub(crate) use crate::game::fe::feasyncfile::p_5;

pub(crate) use crate::game::fe::fepopupmisc::lw_2;
pub(crate) use crate::game::fe::fepopupmisc::p_2 as p_4;
pub(crate) use crate::game::fe::fepopupmisc::sw as sw_2;
pub(crate) use crate::game::fe::festaterewards::lw_3 as lw_4;
pub(crate) use crate::game::fe::festatetrophyroom::r;

pub(crate) use crate::game::movie::movieplayer::at;

pub(crate) use crate::game::movie::movieplayer::word;

pub(crate) use crate::game::scripter::ssxscriptengine::gp_5 as gp_10;

pub(crate) use crate::game::scripter::ssxscriptengine::p_2 as p_3;

pub(crate) use crate::game::sound::bankmonitor::gp as gp_4;
pub(crate) use crate::game::sound::bankmonitor::leave;
pub(crate) use crate::game::sound::bankmonitor::load_gp;
pub(crate) use crate::game::sound::bankmonitor::p as p_m2;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// `lui` page of the read-only data the lobby, buddy and setup ports load:
/// allocation tags, vtables and debug format strings.
const RODATA_PAGE: u64 = 0x0048_0000;

/// `lui` page of the lobby's tag-field names and message text
/// (`EMPTY_TEXT`, `MSG_TYPE_C`, `PRESENCE_LANG` live here).
const LOBBY_STRINGS_PAGE: u64 = 0x004a_0000;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_9310,
        tag_field_get_string_unescaped,
        "TagFieldGetStringUnescaped",
    ),
    (0x0025_aae0, lobby_man_send_chat, "LobbyMan_SendChat"),
    (
        0x0025_bc48,
        lobby_man_parse_name_suggestions,
        "LobbyMan_ParseNameSuggestions",
    ),
    (0x0025_bf18, lobbyman_edit_account, "LobbyMan_EditAccount"),
    (
        0x0025_cfe0,
        lobbyman_query_own_stats,
        "LobbyMan_QueryOwnStats",
    ),
    (0x0025_d770, lobby_man_peek_room, "LobbyMan_PeekRoom"),
    (0x0025_dac0, lobby_man_create_room, "LobbyMan_CreateRoom"),
    (0x0025_e0c8, lobby_man_request_news, "LobbyMan_RequestNews"),
    (
        0x0025_ee20,
        lobby_man_start_quick_play,
        "LobbyMan_StartQuickPlay",
    ),
    (
        0x0025_f388,
        lobby_man_get_rank_list_entry,
        "LobbyMan_GetRankListEntry",
    ),
    (
        0x0025_fa48,
        lobby_man_chal_request_host,
        "LobbyMan_ChalRequestHost",
    ),
    (
        0x0025_fad0,
        lobby_man_chal_request_join,
        "LobbyMan_ChalRequestJoin",
    ),
    (
        0x0025_fb80,
        lobby_man_send_private_message,
        "LobbyMan_SendPrivateMessage",
    ),
    (
        0x0026_3128,
        buddy_man_has_challenger,
        "BuddyMan_HasChallenger",
    ),
    (
        0x0026_33f8,
        buddy_man_is_same_product_at,
        "BuddyMan_IsSameProductAt",
    ),
    (
        0x0026_6060,
        c_shared_login_man_mc_get_info,
        "cSharedLoginMan_McGetInfo",
    ),
    (
        0x0026_60c8,
        c_shared_login_man_mc_open,
        "cSharedLoginMan_McOpen",
    ),
    (
        0x0026_6170,
        c_shared_login_man_mc_mkdir,
        "cSharedLoginMan_McMkdir",
    ),
    (
        0x0026_61d8,
        c_shared_login_man_mc_delete_file,
        "cSharedLoginMan_McDeleteFile",
    ),
    (
        0x0026_6240,
        cshared_login_man_mc_delete_path,
        "cSharedLoginMan_McDeletePath",
    ),
    (0x0026_80a8, chat_event_clone, "ChatEvent_Clone"),
    (
        0x0025_fd50,
        lobby_man_send_race_report,
        "LobbyMan_SendRaceReport",
    ),
    (0x0026_42b8, c_setup_man_update, "cSetupMan_Update"),
    (0x0026_4be8, c_setup_man_send_packet, "cSetupMan_SendPacket"),
    (
        0x0026_5a68,
        c_shared_login_man_update,
        "cSharedLoginMan_Update",
    ),
    (
        0x0025_9400,
        lobby_man_compare_rank_desc,
        "LobbyMan_CompareRankDesc",
    ),
    (
        0x0025_9468,
        lobby_man_compare_rank_asc,
        "LobbyMan_CompareRankAsc",
    ),
    (0x0025_9b10, lobby_man_on_message, "LobbyMan_OnMessage"),
    (0x0025_a1d0, lobby_man_on_game_start, "LobbyMan_OnGameStart"),
    (
        0x0025_a948,
        lobby_man_create_lobby_api,
        "LobbyMan_CreateLobbyApi",
    ),
    (
        0x0025_ab40,
        lobby_man_post_chat_event,
        "LobbyMan_PostChatEvent",
    ),
    (
        0x0025_b9c8,
        lobby_man_create_account,
        "LobbyMan_CreateAccount",
    ),
    (
        0x0025_c1e0,
        lobby_man_send_lost_by_email,
        "LobbyMan_SendLostByEmail",
    ),
    (
        0x0025_c3f8,
        lobby_man_send_lost_by_name,
        "LobbyMan_SendLostByName",
    ),
    (0x0025_c610, lobby_man_login, "LobbyMan_Login"),
    (
        0x0025_c8a8,
        lobby_man_on_login_reply,
        "LobbyMan_OnLoginReply",
    ),
    (
        0x0025_cd50,
        lobby_man_select_persona,
        "LobbyMan_SelectPersona",
    ),
    (
        0x0025_d048,
        lobby_man_on_own_stats_reply,
        "LobbyMan_OnOwnStatsReply",
    ),
    (
        0x0025_d1b8,
        lobby_man_create_persona,
        "LobbyMan_CreatePersona",
    ),
    (
        0x0025_d428,
        lobby_man_delete_persona,
        "LobbyMan_DeletePersona",
    ),
    (0x0025_d860, lobby_man_move_to_room, "LobbyMan_MoveToRoom"),
    (
        0x0025_d8f8,
        lobby_man_on_move_to_room_reply,
        "LobbyMan_OnMoveToRoomReply",
    ),
    (
        0x0025_db80,
        lobby_man_on_create_room_reply,
        "LobbyMan_OnCreateRoomReply",
    ),
    (0x0025_dde0, lobby_man_on_ping_reply, "LobbyMan_OnPingReply"),
    (0x0025_df00, lobby_man_report_user, "LobbyMan_ReportUser"),
    (0x0025_e138, lobby_man_on_news_reply, "LobbyMan_OnNewsReply"),
    (
        0x0025_e420,
        lobby_man_send_snapshot,
        "LobbyMan_SendSnapshot",
    ),
    (0x0025_e6d0, lobby_man_lookup_user, "LobbyMan_LookupUser"),
    (
        0x0025_e7f0,
        lobby_man_on_lookup_user_reply,
        "LobbyMan_OnLookupUserReply",
    ),
    (
        0x0025_eaa0,
        lobby_man_query_user_stats,
        "LobbyMan_QueryUserStats",
    ),
    (
        0x0025_eb00,
        lobby_man_on_user_stats_reply,
        "LobbyMan_OnUserStatsReply",
    ),
    (
        0x0025_eed8,
        lobby_man_cancel_quick_play,
        "LobbyMan_CancelQuickPlay",
    ),
    (
        0x0025_f288,
        lobby_man_get_room_user_stats,
        "LobbyMan_GetRoomUserStats",
    ),
    (
        0x0025_f4c0,
        lobby_man_send_challenge,
        "LobbyMan_SendChallenge",
    ),
    (
        0x0025_f740,
        lobby_man_clear_challenge_lock,
        "LobbyMan_ClearChallengeLock",
    ),
    (0x0025_f8a0, lobby_man_on_chal_reply, "LobbyMan_OnChalReply"),
    (0x0026_1248, buddy_man_connect, "BuddyMan_Connect"),
    (
        0x0026_1a28,
        buddy_man_on_message_received,
        "BuddyMan_OnMessageReceived",
    ),
    (0x0026_1cd0, buddy_man_add_message, "BuddyMan_AddMessage"),
    (
        0x0026_20d8,
        buddy_man_add_roster_entry,
        "BuddyMan_AddRosterEntry",
    ),
    (0x0026_2690, buddy_man_send_message, "BuddyMan_SendMessage"),
    (0x0026_2768, buddy_man_set_presence, "BuddyMan_SetPresence"),
    (
        0x0026_2af0,
        buddy_man_on_challenge_received,
        "BuddyMan_OnChallengeReceived",
    ),
    (
        0x0026_2ec0,
        buddy_man_remove_temp_entry_at,
        "BuddyMan_RemoveTempEntryAt",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {
    pub(crate) use crate::game::dirtysock::lobbyapi::callee::TAG_FIELD_GET_ADDRESS;

    pub(crate) use crate::game::main::gamestate::callee::TAG_FIELD_SET_STRING;

    pub(crate) use crate::game::movie::movieplayer::callee::STRCPY_2 as STRCPY;

    use super::ee;
    use super::Callee;
    pub(crate) use crate::game::ai::rider::callee::BUDDY_MAN_GET_ROSTER_COUNT as BUDDY_MAN_GET_ROSTER_COUNT_3;
    pub(crate) use crate::game::ai::rider::callee::BUDDY_MAN_GET_ROSTER_ENTRY as BUDDY_MAN_GET_ROSTER_ENTRY_3;
    pub(crate) use crate::game::ai::rider::callee::LOBBY_MAN_GET_LANGUAGE;
    pub(crate) use crate::game::ai::rider::callee::LOBBY_MAN_SEND_REQUEST as LOBBY_MAN_SEND_REQUEST_2;
    pub(crate) use crate::game::be::beintmission::callee::BE_LIBRARY_GET_INSTANCE;
    pub(crate) use crate::game::be::beintmission::callee::BE_LIBRARY_GET_INTERFACE;
    pub(crate) use crate::game::be::beintmission::callee::BUDDY_MAN_GET_ROSTER_ENTRY;

    pub(crate) use crate::game::bx::bxstringctor::callee::EA_MEM_ALLOC_NAMED;

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::callee::LOBBY_API_SEND;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::callee::LOBBY_GET_ROOM_NAME;
    pub(crate) use crate::game::fe::feasyncfile::callee::ATOI;

    pub(crate) use crate::game::fe::feasyncfile::callee::C_COMM_SYSTEM_CHANNEL_SEND;

    pub(crate) use crate::game::fe::feasyncfile::callee::LOBBY_MAN_SEND_DECLINE;
    pub(crate) use crate::game::fe::feasyncfile::callee::LOBBY_MAN_SEND_REQUEST;
    pub(crate) use crate::game::fe::feasyncfile::callee::STRCMP;

    pub(crate) use crate::game::fe::fepopupmisc::callee::LOBBY_MAN_LOOKUP_PEER_ADDR;

    pub(crate) use crate::game::movie::movieplayer::callee::TAG_FIELD_GET_STRING;

    pub(crate) use crate::game::sound::bankmonitor::callee::BUDDY_MAN_CONNECT;

    pub(crate) use crate::game::sound::bankmonitor::callee::MEMCARD_REQUEST_GET_INFO_NOW;
    pub(crate) use crate::game::sound::bankmonitor::callee::SLOGIN_MC_GET_PORT_SLOT;
    pub(crate) use crate::game::sound::bankmonitor::callee::STR_CASE_CMP;

    pub const CAMERA_TRIGGER_STACK_CLEAR: Callee = Callee {
        addr: 0x0016_d200,
        f: ee::s02::CameraTriggerStack_Clear,
    };

    pub const GAME_STATE_GOTO_NEXT: Callee = Callee {
        addr: 0x0023_3aa0,
        f: ee::s06::GameState_GotoNext,
    };

    pub const GAME_MODULE_REQUEST_STATE: Callee = Callee {
        addr: 0x0023_1250,
        f: ee::s06::GameModule_RequestState,
    };

    pub const LOBBY_MAN_SEND_LOCK_CHAL: Callee = Callee {
        addr: 0x0025_fc70,
        f: ee::s06::LobbyMan_SendLockChal,
    };

    /// Cross-shard targets (`call_indirect` in the generated body).
    pub const OPERATOR_DELETE: u32 = 0x0031_7e50;

    pub const LOAD_INDICATOR_CLEAR_BUSY: u32 = 0x001f_36d8;

    pub const WSCRIPT_MAN_DELETE_ALL_PROCESSES: u32 = 0x0030_8f38;

    pub const WSCRIPT_MAN_SPAWN_MISSIONS: u32 = 0x0030_8c60;

    pub const UI_STATE_DTOR: u32 = 0x0039_e390;

    pub const STRCPY_2: u32 = 0x0041_66f4;

    pub const LOBBY_LIST_VISIBLE_COUNT: Callee = Callee {
        addr: 0x003e_e558,
        f: ee::s14::Lobby_ListGetVisibleCount,
    };

    pub const LOBBY_LIST_GET_AT: Callee = Callee {
        addr: 0x003e_e560,
        f: ee::s14::Lobby_ListGetAt,
    };

    pub const BUDDY_FIND_ROSTER_ENTRY: Callee = Callee {
        addr: 0x0026_2468,
        f: ee::s07::BuddyMan_FindRosterEntry,
    };

    pub const BUDDY_IS_BLOCKED_AT: Callee = Callee {
        addr: 0x0026_23e0,
        f: ee::s07::BuddyMan_IsBlockedAt,
    };

    pub const BUDDY_IS_TEMP_AT: Callee = Callee {
        addr: 0x0026_2400,
        f: ee::s07::BuddyMan_IsTempAt,
    };

    pub const SCRIPT_LIST_ADD: Callee = Callee {
        addr: 0x0027_5dd8,
        f: ee::s07::ScriptList_Add,
    };

    pub const BUILTIN_DELETE_2: Callee = Callee {
        addr: 0x0031_7e50,
        f: ee::s10::f_00317e50,
    };

    pub const EA_MEM_ALLOC: Callee = Callee {
        addr: 0x0031_7d70,
        f: ee::s10::f_00317d70,
    };

    pub const UI_OBJECT_LOAD: Callee = Callee {
        addr: 0x0039_fe00,
        f: ee::s13::f_0039fe00,
    };

    pub const CW_SCRIPT_CACHE_ALLOC: Callee = Callee {
        addr: 0x003a_c800,
        f: ee::s13::f_003ac800,
    };

    pub const BE_GET_RIDER_CHARACTER: Callee = Callee {
        addr: 0x0014_a080,
        f: ee::s01::f_0014a080,
    };

    pub const BE_LIBRARY_GET_INSTANCE_2: Callee = Callee {
        addr: 0x0014_dc80,
        f: ee::s01::f_0014dc80,
    };

    pub const BE_LIBRARY_GET_INTERFACE_2: Callee = Callee {
        addr: 0x0014_dd58,
        f: ee::s01::f_0014dd58,
    };

    pub const SSX_AUDIO_GET_INSTANCE: Callee = Callee {
        addr: 0x0028_b180,
        f: ee::s07::f_0028b180,
    };

    pub const SSX_AUDIO_PLAY_CHARACTER_TUNE: Callee = Callee {
        addr: 0x0028_cdf8,
        f: ee::s07::f_0028cdf8,
    };

    pub const CSETUP_MAN_SEND_PACKET: Callee = Callee {
        addr: 0x0026_4be8,
        f: ee::s07::f_00264be8,
    };

    pub const MC_MANAGER_REQUEST_CARD_INFO: Callee = Callee {
        addr: 0x0023_fb20,
        f: ee::s06::f_0023fb20,
    };

    pub const REWARDS_FILE_UNLOAD: Callee = Callee {
        addr: 0x0015_ae00,
        f: ee::s01::RewardsFile_Unload,
    };

    pub const BOUNDED_CAMERA_ALGORITHM_BASE_CTOR: Callee = Callee {
        addr: 0x0017_3208,
        f: ee::s02::BoundedCameraAlgorithmBase_ctor,
    };

    pub const NET_FE_STATE_ON_CHILD_EVENT_2: Callee = Callee {
        addr: 0x001a_97b8,
        f: ee::s03::NetFEState_OnChildEvent,
    };

    pub const SECTION_MAN_IS_EVENT_LOADED: Callee = Callee {
        addr: 0x0022_d278,
        f: ee::s05::SectionMan_IsEventLoaded,
    };

    pub const REPLAY_RESTORE_SNAPSHOT: Callee = Callee {
        addr: 0x0026_db88,
        f: ee::s07::Replay_RestoreSnapshot,
    };

    pub const REPLAY_FREE_SNAPSHOT: Callee = Callee {
        addr: 0x0027_0238,
        f: ee::s07::Replay_FreeSnapshot,
    };

    // Called through the function table (`call_indirect` in the original).

    pub const SCRIPT_MAN_LOAD: u32 = 0x0030_9030;

    pub const SCRIPT_MAN_UNLOAD: u32 = 0x0030_9f18;

    pub const WORLD_VIEW_SET: u32 = 0x001f_36d8;

    pub const MENU_SYS_EVENT: u32 = 0x0020_ab50;

    pub const LOBBY_API_ADD_REQUEST: u32 = 0x003e_8b10;

    pub const MEMITTER_FREE_DATA: Callee = Callee {
        addr: 0x0037_15b0,
        f: ee::s12::f_003715b0,
    };

    pub const DYNAMIC_EMITTER_DTOR: Callee = Callee {
        addr: 0x0037_0c08,
        f: ee::s12::f_00370c08,
    };

    pub const DYNAMIC_EMITTER_FREE_DATA: Callee = Callee {
        addr: 0x0037_0cf8,
        f: ee::s12::f_00370cf8,
    };

    pub const RCMP_DECODE_FRAME: Callee = Callee {
        addr: 0x003b_0600,
        f: ee::s13::f_003b0600,
    };

    pub const RCMP_FRAME_NUMBER: Callee = Callee {
        addr: 0x003b_0580,
        f: ee::s13::f_003b0580,
    };

    pub const CROWD_MAN2D_INIT_SLOT: Callee = Callee {
        addr: 0x0022_9910,
        f: ee::s05::f_00229910,
    };

    pub const GAME_STATE_PRE_RACE_MENU_RESUME: Callee = Callee {
        addr: 0x0023_6cd8,
        f: ee::s06::f_00236cd8,
    };

    pub const LOBBY_MAN_DISCONNECT: Callee = Callee {
        addr: 0x0025_b800,
        f: ee::s06::f_0025b800,
    };

    pub const EA_MEM_FREE_3: u32 = 0x0031_7e98;

    pub const FLOAT_TO_UINT: u32 = 0x0041_39f8;

    pub const GET_HASH_VALUE32: u32 = 0x0031_7670;

    pub const UI_TEXT_SET_ASCII_STRING: u32 = 0x003a_0c50;

    pub const BE_GET_BE: u32 = 0x0014_dc80;

    pub const BE_GET_INTERFACE: u32 = 0x0014_dd58;

    pub const EA_MEM_ALLOC_NAMED_2: u32 = 0x0031_7d70;

    // s03

    // s04
    pub const KEYBOARD_POPUP_UPDATE_CURSOR: Callee = Callee {
        addr: 0x001c_cc30,
        f: ee::s04::f_001ccc30,
    };

    // s05
    pub const SECTION_MAN_PUSH_FREE_NODE: Callee = Callee {
        addr: 0x0022_e288,
        f: ee::s05::f_0022e288,
    };

    // s06

    // s07
    pub const BUDDY_MAN_GET_ROSTER_COUNT: Callee = Callee {
        addr: 0x0026_2598,
        f: ee::s07::f_00262598,
    };

    // s08

    pub const MEM_CARD_ASCII_CHAR_TO_SJIS: Callee = Callee {
        addr: 0x002c_2338,
        f: ee::s08::f_002c2338,
    };

    pub const C_PS2_MEM_CARD_SET_STATE: Callee = Callee {
        addr: 0x002c_48c0,
        f: ee::s08::f_002c48c0,
    };

    pub const C_PS2_MEM_CARD_GET_SAVE_NAME: Callee = Callee {
        addr: 0x002c_54d0,
        f: ee::s08::f_002c54d0,
    };

    pub const C_PS2_MEM_CARD_REQUEST_READ_SAVE: Callee = Callee {
        addr: 0x002c_4788,
        f: ee::s08::f_002c4788,
    };

    // s09

    pub const SNOW_BOX_RESET: Callee = Callee {
        addr: 0x002e_4f10,
        f: ee::s09::f_002e4f10,
    };

    // s10
    pub const MEM_REPORT_POOL_STAT0: Callee = Callee {
        addr: 0x0032_0518,
        f: ee::s10::f_00320518,
    };

    pub const MEM_REPORT_POOL_STAT1: Callee = Callee {
        addr: 0x0032_0520,
        f: ee::s10::f_00320520,
    };

    pub const MEM_REPORT_POOL_STAT2: Callee = Callee {
        addr: 0x0032_0528,
        f: ee::s10::f_00320528,
    };

    pub const MEM_REPORT_POOL_STAT3: Callee = Callee {
        addr: 0x0032_0530,
        f: ee::s10::f_00320530,
    };

    pub const MEM_REPORT_POOL_STAT4: Callee = Callee {
        addr: 0x0032_0538,
        f: ee::s10::f_00320538,
    };

    pub const MEM_REPORT_POOL_STAT5: Callee = Callee {
        addr: 0x0032_0540,
        f: ee::s10::f_00320540,
    };

    pub const MEM_REPORT_POOL_STAT6: Callee = Callee {
        addr: 0x0032_0548,
        f: ee::s10::f_00320548,
    };

    // Fixed cross-shard `call_indirect` targets.

    pub const UI_STATE_ON_ACTIVATE: u32 = 0x0039_e4c0;

    pub const C_BX_STRING_DTOR: u32 = 0x0031_8260;

    pub const LOBBY_LIST_GET_AT_3: u32 = 0x003e_e560;

    pub const SCE_MC_FORMAT: u32 = 0x0040_a998;

    pub const SPRINTF_2: u32 = 0x0041_7828;

    pub const SPRINTF_6: Callee = Callee {
        addr: 0x0041_7828,
        f: ee::s15::f_00417828,
    };

    pub const C_MEM_MAN_ALLOC: Callee = Callee {
        addr: 0x0031_7d70,
        f: ee::s10::f_00317d70,
    };

    pub const TAG_FIELD_FIND: Callee = Callee {
        addr: 0x003e_b6d8,
        f: ee::s14::f_003eb6d8,
    };

    pub const TAG_FIELD_GET_NUMBER: Callee = Callee {
        addr: 0x003e_cf30,
        f: ee::s14::f_003ecf30,
    };

    // Front-end back-end interface accessors.

    // The GM handler.

    // Lobby messages and the network manager.
    pub const LOBBYMAN_SEND_REQUEST: Callee = Callee {
        addr: 0x0025_b608,
        f: ee::s06::LobbyMan_SendRequest,
    };

    // Audio speech helpers.

    // Network teardown.

    // Text layout helpers for the popup description.

    // Rider reset transition effect.

    pub const BE_NEW_RACE_INT_GET_TRACK: Callee = Callee {
        addr: 0x0014_4be0,
        f: ee::s01::f_00144be0,
    };

    pub const BE_NEW_PLAYER_INT_GET_CHARACTER_BY_SLOT: u32 = 0x0014_7488;

    pub const LOBBY_MAN_CLEAR_CHALLENGE_LOCK: u32 = 0x0025_f740;

    pub const BUDDY_MAN_CREATE: Callee = Callee {
        addr: 0x0026_0f80,
        f: ee::s06::f_00260f80,
    };

    pub const BUDDY_MAN_RECONNECT: Callee = Callee {
        addr: 0x0026_13c8,
        f: ee::s06::f_002613c8,
    };

    pub const BUDDY_MAN_IS_CONNECTED: Callee = Callee {
        addr: 0x0026_1460,
        f: ee::s06::f_00261460,
    };

    pub const BUDDY_MAN_IS_TEMP: Callee = Callee {
        addr: 0x0026_2438,
        f: ee::s07::BuddyMan_IsTemp,
    };

    pub const BUDDY_MAN_HAS_MESSAGE_FROM: Callee = Callee {
        addr: 0x0026_2a38,
        f: ee::s07::BuddyMan_HasMessageFrom,
    };

    pub const BUDDY_MAN_FIND_CHALLENGER_INDEX: Callee = Callee {
        addr: 0x0026_2e20,
        f: ee::s07::BuddyMan_FindChallengerIndex,
    };

    pub const BUDDY_MAN_REMOVE_CHALLENGER: Callee = Callee {
        addr: 0x0026_3018,
        f: ee::s07::BuddyMan_RemoveChallenger,
    };

    pub const BUDDY_MAN_HAS_CHALLENGER: Callee = Callee {
        addr: 0x0026_3128,
        f: ee::s07::BuddyMan_HasChallenger,
    };

    pub const NET_ABORT_GAME_SETUP: Callee = Callee {
        addr: 0x0026_3ba8,
        f: ee::s07::f_00263ba8,
    };

    pub const SETUP_MAN_ALLOC_PACKET: Callee = Callee {
        addr: 0x0026_4960,
        f: ee::s07::cSetupMan_AllocPacket,
    };

    pub const SETUP_MAN_POP_PACKET: Callee = Callee {
        addr: 0x0026_49b0,
        f: ee::s07::cSetupMan_PopPacket,
    };

    pub const SETUP_MAN_RECEIVE_PACKETS: Callee = Callee {
        addr: 0x0026_4a58,
        f: ee::s07::cSetupMan_ReceivePackets,
    };

    pub const SETUP_MAN_FLUSH_SEND_QUEUE: Callee = Callee {
        addr: 0x0026_4b20,
        f: ee::s07::cSetupMan_FlushSendQueue,
    };

    pub const SETUP_MAN_SELECT_CHARACTER: Callee = Callee {
        addr: 0x0026_4f88,
        f: ee::s07::cSetupMan_SelectCharacter,
    };

    pub const SETUP_MAN_HOST_RECV_SELECT: Callee = Callee {
        addr: 0x0026_5190,
        f: ee::s07::cSetupMan_HostRecvSelect,
    };

    pub const SETUP_MAN_HOST_RECV_CONFIRM: Callee = Callee {
        addr: 0x0026_5290,
        f: ee::s07::cSetupMan_HostRecvConfirm,
    };

    pub const SETUP_MAN_HOST_RECV_CANCEL: Callee = Callee {
        addr: 0x0026_5398,
        f: ee::s07::cSetupMan_HostRecvCancel,
    };

    pub const SHARED_LOGIN_MAN_DO_LOAD: Callee = Callee {
        addr: 0x0026_5d98,
        f: ee::s07::f_00265d98,
    };

    pub const SHARED_LOGIN_MAN_DO_UPDATE: Callee = Callee {
        addr: 0x0026_5e40,
        f: ee::s07::f_00265e40,
    };

    pub const SHARED_LOGIN_MAN_DO_CREATE: Callee = Callee {
        addr: 0x0026_5e80,
        f: ee::s07::f_00265e80,
    };

    pub const SHARED_LOGIN_MAN_DO_DELETE: Callee = Callee {
        addr: 0x0026_5ec8,
        f: ee::s07::f_00265ec8,
    };

    pub const SHARED_LOGIN_MAN_DO_FINISH: Callee = Callee {
        addr: 0x0026_5f00,
        f: ee::s07::f_00265f00,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG1: Callee = Callee {
        addr: 0x0026_9008,
        f: ee::s07::cSetupMan_ClientRecvMsg1,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG3: Callee = Callee {
        addr: 0x0026_90c8,
        f: ee::s07::cSetupMan_ClientRecvMsg3,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG5: Callee = Callee {
        addr: 0x0026_9188,
        f: ee::s07::cSetupMan_ClientRecvMsg5,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG0: Callee = Callee {
        addr: 0x0026_9240,
        f: ee::s07::cSetupMan_ClientRecvMsg0,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG2: Callee = Callee {
        addr: 0x0026_9300,
        f: ee::s07::cSetupMan_ClientRecvMsg2,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG4: Callee = Callee {
        addr: 0x0026_93c0,
        f: ee::s07::cSetupMan_ClientRecvMsg4,
    };

    pub const SETUP_MAN_HOST_RECV_MSG7: Callee = Callee {
        addr: 0x0026_9478,
        f: ee::s07::cSetupMan_HostRecvMsg7,
    };

    pub const SETUP_MAN_HOST_RECV_MSG9: Callee = Callee {
        addr: 0x0026_9538,
        f: ee::s07::cSetupMan_HostRecvMsg9,
    };

    pub const SETUP_MAN_HOST_RECV_MSG11: Callee = Callee {
        addr: 0x0026_9608,
        f: ee::s07::cSetupMan_HostRecvMsg11,
    };

    pub const SETUP_MAN_HOST_RECV_MSG13: Callee = Callee {
        addr: 0x0026_96f8,
        f: ee::s07::cSetupMan_HostRecvMsg13,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG6: Callee = Callee {
        addr: 0x0026_97d0,
        f: ee::s07::cSetupMan_ClientRecvMsg6,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG7: Callee = Callee {
        addr: 0x0026_9890,
        f: ee::s07::cSetupMan_ClientRecvMsg7,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG8: Callee = Callee {
        addr: 0x0026_9948,
        f: ee::s07::cSetupMan_ClientRecvMsg8,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG9: Callee = Callee {
        addr: 0x0026_9a18,
        f: ee::s07::cSetupMan_ClientRecvMsg9,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG10: Callee = Callee {
        addr: 0x0026_9ae0,
        f: ee::s07::cSetupMan_ClientRecvMsg10,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG11: Callee = Callee {
        addr: 0x0026_9b90,
        f: ee::s07::cSetupMan_ClientRecvMsg11,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG12: Callee = Callee {
        addr: 0x0026_9c40,
        f: ee::s07::cSetupMan_ClientRecvMsg12,
    };

    pub const SETUP_MAN_CLIENT_RECV_MSG13: Callee = Callee {
        addr: 0x0026_9cf0,
        f: ee::s07::cSetupMan_ClientRecvMsg13,
    };

    pub const EA_MEM_COPY: u32 = 0x003e_6574;

    pub const TAG_FIELD_SET_NUMBER: Callee = Callee {
        addr: 0x003e_be40,
        f: ee::s14::f_003ebe40,
    };

    pub const TAG_FIELD_SET_DATE: Callee = Callee {
        addr: 0x003e_c7e0,
        f: ee::s14::f_003ec7e0,
    };

    pub const SLOGIN_POLL: u32 = 0x003f_80e0;

    pub const MEM_MOVE: u32 = 0x0041_610c;

    pub const BUDDY_API_DEL: u32 = 0x003f_11f8;
    pub const BUDDY_MAN_GET_MESSAGE_COUNT: Callee = Callee {
        addr: 0x0026_2938,
        f: ee::s07::f_00262938,
    };

    pub const BUDDY_MAN_GET_MESSAGE: Callee = Callee {
        addr: 0x0026_3630,
        f: ee::s07::f_00263630,
    };

    pub const BUDDY_MAN_DELETE_MESSAGE_AT: Callee = Callee {
        addr: 0x0026_35a8,
        f: ee::s07::f_002635a8,
    };

    pub const BUDDY_MAN_MAP_PRESENCE_STATE: Callee = Callee {
        addr: 0x0026_28c0,
        f: ee::s07::f_002628c0,
    };

    pub const BUDDY_MAN_ADD_ROSTER_ENTRY: Callee = Callee {
        addr: 0x0026_20d8,
        f: ee::s07::f_002620d8,
    };

    pub const BUDDY_MAN_REMOVE_TEMP_ENTRY_AT: Callee = Callee {
        addr: 0x0026_2ec0,
        f: ee::s07::f_00262ec0,
    };

    pub const BUDDY_MAN_COUNT_PERMANENT_ENTRIES: Callee = Callee {
        addr: 0x0026_2280,
        f: ee::s07::f_00262280,
    };

    pub const BUDDY_MAN_COUNT_TEMP_ENTRIES: Callee = Callee {
        addr: 0x0026_22f0,
        f: ee::s07::f_002622f0,
    };

    pub const BUDDY_MAN_CHALLENGER_VECTOR_INSERT: Callee = Callee {
        addr: 0x0026_72c8,
        f: ee::s07::f_002672c8,
    };

    /// `TagFieldSetStringEscaped` (0x259288), via `call_indirect`.
    pub const TAG_FIELD_SET_STRING_ESCAPED: u32 = 0x0025_9288;

    /// `BuddyApi_ClearPresence` (0x3f1538), via `call_indirect`.
    pub const BUDDY_API_CLEAR_PRESENCE: u32 = 0x003f_1538;

    /// `BuddyApi_SetPresenceText` (0x3f1548), via `call_indirect`.
    pub const BUDDY_API_SET_PRESENCE_TEXT: u32 = 0x003f_1548;

    /// `BuddyApi_SetPresenceField` (0x3f1578), via `call_indirect`.
    pub const BUDDY_API_SET_PRESENCE_FIELD: u32 = 0x003f_1578;

    /// `BuddyApi_SetPresence` (0x3f15c8), via `call_indirect`.
    pub const BUDDY_API_SET_PRESENCE: u32 = 0x003f_15c8;

    /// `BuddyApi_Send` (0x3f16d8), via `call_indirect`.
    pub const BUDDY_API_SEND: u32 = 0x003f_16d8;

    /// `BuddyApi_Add` (0x3f0e38), via `call_indirect`.
    pub const BUDDY_API_ADD: u32 = 0x003f_0e38;

    /// `BuddyMan_IsBuddy` through the function table.
    pub const BUDDY_MAN_IS_BUDDY: u32 = 0x0026_2360;

    /// `BuddyMan_IsBlocked` through the function table.
    pub const BUDDY_MAN_IS_BLOCKED: u32 = 0x0026_23b0;

    /// `BuddyMan_MessageVectorInsert` through the function table.
    pub const BUDDY_MAN_MESSAGE_VECTOR_INSERT: u32 = 0x0026_7128;

    /// `TagFieldGetDateYMDHMS` (0x3edd70), via `call_indirect`.
    pub const TAG_FIELD_GET_DATE_YMDHMS: u32 = 0x003e_dd70;

    /// `strcat` (0x4162d0), via `call_indirect`.
    pub const STRCAT: u32 = 0x0041_62d0;

    /// `BuddyMan_CountMessagesFrom` (0x262a08: stored messages from a
    /// sender), via `call_indirect`.
    pub const BUDDY_MAN_COUNT_MESSAGES_FROM: u32 = 0x0026_2a08;

    /// `BuddyApi_Config` (0x3f0818), via `call_indirect`.
    pub const BUDDY_API_CONFIG: u32 = 0x003f_0818;

    /// `cBXString_AppendCStr` (0x318910), via `call_indirect`.
    pub const C_BX_STRING_APPEND_CSTR: u32 = 0x0031_8910;

    /// `BuddyApi_Connect` (0x3f08e8), via `call_indirect`.
    pub const BUDDY_API_CONNECT: u32 = 0x003f_08e8;

    pub const BUDDY_MAN_ADD_MESSAGE: Callee = Callee {
        addr: 0x0026_1cd0,
        f: ee::s06::BuddyMan_AddMessage,
    };

    pub const TAG_FIELD_GET_STRING_UNESCAPED: Callee = Callee {
        addr: 0x0025_9310,
        f: ee::s06::TagFieldGetStringUnescaped,
    };

    pub const BUDDY_MAN_CREATE_API: Callee = Callee {
        addr: 0x0026_14e8,
        f: ee::s06::BuddyMan_CreateApi,
    };

    pub const LOBBY_MAN_SEND_ABORT_CHAL: Callee = Callee {
        addr: 0x0025_fc48,
        f: ee::s06::LobbyMan_SendAbortChal,
    };

    pub const LOBBY_MAN_RESET_CHAL_STATE: Callee = Callee {
        addr: 0x0025_f858,
        f: ee::s06::LobbyMan_ResetChalState,
    };

    pub const LOBBY_MAN_SEND_PRIVATE_MESSAGE: Callee = Callee {
        addr: 0x0025_fb80,
        f: ee::s06::LobbyMan_SendPrivateMessage,
    };

    pub const NET_GET_GAME_SETUP: Callee = Callee {
        addr: 0x0025_91d0,
        f: ee::s06::Net_GetGameSetup,
    };

    pub const C_COMM_SYSTEM_GET_VERSION_TAG: Callee = Callee {
        addr: 0x0025_5a10,
        f: ee::s06::cCommSystem_GetVersionTag,
    };

    /// `LobbyApi_CancelRequest`.
    pub const LOBBY_API_CANCEL_REQUEST: u32 = 0x003e_8d70;

    /// `cBXString_Reset` (0x3180b8), via `call_indirect`.
    pub const C_BX_STRING_RELEASE: u32 = 0x0031_80b8;

    pub const TAG_FIELD_GET_BINARY: Callee = Callee {
        addr: 0x003e_d678,
        f: ee::s14::f_003ed678,
    };

    pub const C_BX_STRING_ASSIGN: Callee = Callee {
        addr: 0x0031_8448,
        f: ee::s10::f_00318448,
    };

    pub const C_BX_STRING_ASSIGN_CSTR: Callee = Callee {
        addr: 0x0031_84e8,
        f: ee::s10::f_003184e8,
    };

    pub const C_BX_STRING_CTOR_CSTR: Callee = Callee {
        addr: 0x0031_82d8,
        f: ee::s10::f_003182d8,
    };

    pub const LOBBY_MAN_REQUEST_NEWS: Callee = Callee {
        addr: 0x0025_e0c8,
        f: ee::s06::f_0025e0c8,
    };

    pub const NET_CONN_MAC: Callee = Callee {
        addr: 0x003f_3f78,
        f: ee::s14::f_003f3f78,
    };

    pub const STRLEN: Callee = Callee {
        addr: 0x0041_6810,
        f: ee::s15::f_00416810,
    };

    pub const LOBBY_HASH_MEMORY_RANGES: Callee = Callee {
        addr: 0x003e_fd30,
        f: ee::s14::f_003efd30,
    };

    /// `cBXString` constructor from a C string (0x317fe8).
    pub const C_BX_STRING_CTOR_COPY: Callee = Callee {
        addr: 0x0031_7fe8,
        f: ee::s10::f_00317fe8,
    };

    /// `LobbyMan_CreateLists` (0x25a778).
    pub const LOBBY_MAN_CREATE_LISTS: Callee = Callee {
        addr: 0x0025_a778,
        f: ee::s06::LobbyMan_CreateLists,
    };

    /// Connection-flags getter (0x266f38).
    pub const C_VOIP_MAN_GET_SHARED_STATUS: Callee = Callee {
        addr: 0x0026_6f38,
        f: ee::s07::f_00266f38,
    };

    /// Lobby-list allocator by index (0x3e85b0).
    pub const LOBBY_API_CREATE_LIST: Callee = Callee {
        addr: 0x003e_85b0,
        f: ee::s14::f_003e85b0,
    };

    /// Lobby API creation helper (0x3e7ff0).
    pub const LOBBY_API_CREATE: Callee = Callee {
        addr: 0x003e_7ff0,
        f: ee::s14::f_003e7ff0,
    };

    /// Lobby API per-index slot setter (0x3e8248).
    pub const LOBBY_API_SET_CALLBACK: Callee = Callee {
        addr: 0x003e_8248,
        f: ee::s14::f_003e8248,
    };

    /// `sscanf` (0x4178b0), via `call_indirect`.
    pub const SSCANF: u32 = 0x0041_78b0;

    /// `BuddyMan_OnChallengeReceived` (0x262af0), via `call_indirect`.
    pub const BUDDY_MAN_ON_CHALLENGE_RECEIVED: u32 = 0x0026_2af0;

    /// `cBXString_OpPlusStrCStr` (0x318630): `*a0` = the string `a1` + the
    /// C string `a2`; via `call_indirect`.
    pub const C_BX_STRING_OP_PLUS_STR_CSTR: u32 = 0x0031_8630;

    pub const LOBBY_MAN_CANCEL_CHALLENGE: Callee = Callee {
        addr: 0x0025_f628,
        f: ee::s06::LobbyMan_CancelChallenge,
    };

    pub const LOBBY_MAN_CHAL_REQUEST_HOST: Callee = Callee {
        addr: 0x0025_fa48,
        f: ee::s06::LobbyMan_ChalRequestHost,
    };

    pub const LOBBY_MAN_CHAL_REQUEST_JOIN: Callee = Callee {
        addr: 0x0025_fad0,
        f: ee::s06::LobbyMan_ChalRequestJoin,
    };

    pub const LOBBY_MAN_POST_CHAT_EVENT: Callee = Callee {
        addr: 0x0025_ab40,
        f: ee::s06::LobbyMan_PostChatEvent,
    };

    /// `TagFieldGetDate` (0x3edb08), via `call_indirect`.
    pub const TAG_FIELD_GET_DATE: u32 = 0x003e_db08;

    /// `BENewRaceInt_SetEventType` (0x144df0), via `call_indirect`.
    pub const BE_NEW_RACE_INT_SET_EVENT_TYPE: u32 = 0x0014_4df0;

    /// `BENewRaceInt_SetEvent` (0x1451e8), via `call_indirect`.
    pub const BE_NEW_RACE_INT_SET_EVENT: u32 = 0x0014_51e8;

    /// `BENewRaceInt_SetNumAIRiders` (0x144d98), via `call_indirect`.
    pub const BE_NEW_RACE_INT_SET_NUM_AI_RIDERS: u32 = 0x0014_4d98;

    pub const LOBBY_MAN_SETUP_NET_RACE: Callee = Callee {
        addr: 0x0025_9098,
        f: ee::s06::LobbyMan_SetupNetRace,
    };

    pub const STR_HASH: Callee = Callee {
        addr: 0x0031_7670,
        f: ee::s10::f_00317670,
    };

    pub const UI_STATE_MGR_FIND_STATE: Callee = Callee {
        addr: 0x0039_f9d8,
        f: ee::s13::f_0039f9d8,
    };

    pub const USTR_COPY: Callee = Callee {
        addr: 0x002c_2508,
        f: ee::s08::f_002c2508,
    };

    pub const NET_EVENT_DTOR: Callee = Callee {
        addr: 0x0026_7e18,
        f: ee::s07::f_00267e18,
    };
}

// ---------------------------------------------------------------------------
// Buddy list.

/// `int TagFieldGetStringUnescaped(const char* tag, char* dst, int size)`
/// (0x00259310): parse a tag field into a stack buffer and copy it, dropping
/// a leading backtick.
pub fn tag_field_get_string_unescaped(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        c.g[A2][0] = sx(word(c, A2).wrapping_add(1));
        c.g[SP][0] = sx(sp(c).wrapping_sub(0x50));
        c.g[V0][0] = sx(word(c, A2) << 3);
        c.sq(30, at(c, SP, 0x30));
        c.g[V0][0] = sx(word(c, V0) >> 3);
        c.sq(16, at(c, SP, 0x40));
        c.g[V0][0] = sx(word(c, V0).wrapping_add(0xf));
        c.sd(at(c, SP, 0x20), c.g[RA][0]);
        c.g[V0][0] = sx(word(c, V0) >> 4);
        c.g[FP][0] = c.g[SP][0];
        c.g[V0][0] = sx(word(c, V0) << 4);
        c.g[S0][0] = c.g[A1][0];
        c.g[SP][0] = sx(sp(c).wrapping_sub(word(c, V0)));
        c.g[RA][0] = sx(0x0025_934c);
        c.g[A1][0] = c.g[SP][0];
        callee::TAG_FIELD_GET_STRING.call(c, 0x0025_934c)?;
        c.g[V1][0] = Addr(sp(c)).lb(c);
        c.g[V0][0] = 0x60;
        let plain = c.g[V1][0] != c.g[V0][0];
        c.g[A0][0] = c.g[S0][0];
        if plain {
            c.cycles += 2;
            c.g[A1][0] = c.g[SP][0];
            callee::STRCPY.call(c, 0x0025_9374)?;
        } else {
            c.cycles += 4;
            c.g[A1][0] = sx(word(c, SP) | 1);
            callee::STRCPY.call(c, 0x0025_9364)?;
        }
        c.cycles += 6;
        c.g[SP][0] = c.g[FP][0];
        frame_restore(c, 16, 0x40);
        frame_restore(c, 30, 0x30);
        c.g[RA][0] = c.ld(at(c, SP, 0x20));
        let ra = word(c, RA);
        c.g[SP][0] = sx(sp(c).wrapping_add(0x50));
        c.pc = ra;
        Ok(())
    })
}

/// `lq reg, off(sp)` (a bare restore, no frame object).
#[inline(always)]
pub(crate) fn frame_restore(c: &mut Cpu, reg: usize, off: u32) {
    let a = at(c, SP, off);
    c.lq(reg, a);
}

pub(crate) mod usbkb {}

pub(crate) mod usbk {}

pub(crate) mod usb_kb {}

pub(crate) mod table {}

pub(crate) mod addr {}

pub(crate) mod table_callee {
    pub(crate) use crate::game::fe::festaterewards::table_callee::BUDDY_PRODUCT_COMPARE;
    pub(crate) use crate::game::fe::festaterewards::table_callee::TAG_FIELD_FIND;
    pub(crate) use crate::game::fe::festaterewards::table_callee::TAG_FIELD_GET_STRING4;
    pub(crate) use crate::game::fe::festaterewards::table_callee::TAG_FIELD_SET_STRING;
}

// ---------------------------------------------------------------------------
// Lobby.

/// `int BuddyMan_MapPresenceState(BuddyMan *man, int slot)` (0x2628c0): maps a
/// slot number to a presence state (0..3) when the list at_3 `man + 0xc8` is
/// present, `-1` for an absent list or a slot outside 0..3.
pub fn buddy_man_map_presence_state(c: &mut Cpu) {
    const PRESENCE: u32 = 0xc8;
    const NONE: u64 = u64::MAX; // -1

    c.cycles += 3;
    let man = Addr(abi::arg(c, 0));
    let slot = c.g[A1][0];
    let present = man.off(PRESENCE).lw(c) != 0;
    c.g[V0][0] = 1;
    if !present {
        c.cycles += 2;
        c.g[V0][0] = NONE;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    if slot == 1 {
        c.cycles += 2;
        c.g[V0][0] = 1;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    let below_two = (slot as i64) < 2;
    c.g[V0][0] = 2;
    if below_two {
        c.cycles += 2;
        if slot == 0 {
            c.cycles += 2;
            c.g[V0][0] = 0;
            abi::ret(c);
            return;
        }
        c.cycles += 2;
        c.g[V0][0] = NONE;
        c.cycles += 2;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    c.g[V0][0] = 3;
    if slot == 2 {
        c.cycles += 2;
        c.g[V0][0] = 2;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    c.g[V0][0] = NONE;
    if slot == 3 {
        c.cycles += 2;
        c.g[V0][0] = 3;
        abi::ret(c);
        return;
    }
    // (The original branches once more, to the shared -1 return.)
    c.cycles += 4;
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Buddies / world state / sound banks.

// ---------------------------------------------------------------------------
// cSharedLoginMan_Shutdown and the memory-card callbacks.

// ---------------------------------------------------------------------------
// TibExtMemFree.

// ---------------------------------------------------------------------------
// Small register helpers.

/// A `gp_2`-relative global.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

/// A 32-bit guest pointer argument.
#[inline(always)]
pub(crate) fn arg(c: &Cpu, i: usize) -> u32 {
    abi::arg(c, i)
}

// ---------------------------------------------------------------------------
// Lobby.

// ---------------------------------------------------------------------------
// Singletons: destroy.

// ---------------------------------------------------------------------------
// Shared login manager: memory-card requests (one wrapper per request code).

// ---------------------------------------------------------------------------
// Shared login manager: card slots (virtual getters on the login object at_3
// `*(gp + 0x2e8)`).

/// `operator delete(void *p_m2)` (`__builtin_delete`), reached through the
/// function table as the generated code does (`call_indirect`).
pub(crate) const OPERATOR_DELETE: u32 = 0x0031_7e50;

// ---------------------------------------------------------------------------
// Deleting destructors.

/// The shared body of the `(flags & 1)` deleting destructors: republish
/// `vtable` at_3 `self + offset` and delete `self` when bit 0 of `flags` is set.
pub(crate) fn deleting_dtor(c: &mut Cpu, vtable: u32, offset: u32, ret: u32) -> Flow {
    c.cycles += 7;
    let frame = Frame::open(c, 0x10);
    let vptr = sx(vtable);
    c.g[V0][0] = vptr;
    frame.save_ra(c, 0);
    c.g[A1][0] &= 1;
    Addr((c.g[A0][0] as u32).wrapping_add(offset)).sw(c, vptr);
    if c.g[A1][0] != 0 {
        c.cycles += 2;
        call_ptr(c, OPERATOR_DELETE, ret)?;
    }
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// Lobby accessors.

// ---------------------------------------------------------------------------
// Buddy accessors.

/// `Lobby_List *` holding the buddy roster (`self + 0xcc`).
#[cfg(test)]
pub(crate) const BUDDY_ROSTER: u32 = 0xcc;

// ---------------------------------------------------------------------------
// Login manager.

// ---------------------------------------------------------------------------
// Buddy list.

// ---------------------------------------------------------------------------
// Login manager.

// ---------------------------------------------------------------------------
// Network singletons.

/// A `gp_3`-relative global word.
#[inline(always)]
pub(crate) fn gp_3(c: &Cpu, off: i32) -> u32 {
    r(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Login / USB keyboard.

// ---------------------------------------------------------------------------
// Lobby / buddies / login.

/// `void cSharedLoginMan_McGetInfo(u32 code)` (0x266060): ask the login
/// manager for the memcard port slot, then start the memcard info request
/// with the error byte it returned.
pub fn c_shared_login_man_mc_get_info(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        callee::SLOGIN_MC_GET_PORT_SLOT.call(c, 0x0026_6070)?;
        c.g[V1][0] = Addr(sp(c)).lbu(c);
        c.g[V0][0] = 9;
        load_gp(c, A0, 0x2e8);
        c.sw(gp_4(c, 0x2f4), c.g[V0][0]);
        c.g[A1][0] = c.g[V1][0];
        c.sw(gp_4(c, 0x2ec), c.g[V1][0]);
        callee::MEMCARD_REQUEST_GET_INFO_NOW.call(c, 0x0026_608c)?;
        c.g[V0][0] = 1;
        frame.restore_ra(c, 0x10);
        c.sw(gp_4(c, 0x2e4), c.g[V0][0]);
        leave(c, 0x20);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Small helpers.

/// The address `reg + off`.
#[inline(always)]
pub(crate) fn at_3(c: &Cpu, reg: usize, off: u32) -> u32 {
    r32(c, reg).wrapping_add(off)
}

/// The address `base + off`.
#[inline(always)]
pub(crate) fn p_2(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

/// A `gp_5`-relative global.
#[inline(always)]
pub(crate) fn gp_5(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

/// `sw reg, base + off`.
#[inline(always)]
pub(crate) fn sw(c: &mut Cpu, base: u32, off: u32, v: u64) {
    c.sw(p_2(base, off), v)
}

/// The constant an original builds with `lui reg, hi; addiu reg, reg, lo`
/// (the vtables): its 32-bit value, sign-extended.
#[inline(always)]
pub(crate) fn const_reg(c: &mut Cpu, reg: usize, hi: u32, lo: i32) {
    c.g[reg][0] = sx(hi.wrapping_add(lo as u32));
}

// ---------------------------------------------------------------------------
// Lobby manager.

// ---------------------------------------------------------------------------
// Login and voice managers.

// ---------------------------------------------------------------------------
// Lobby.

/// `D_004A3028`: the lobby instance; `D_004A2EEC`: the game comm object.
pub(crate) const LOBBY_INSTANCE_GP: i32 = -0xc8;

pub(crate) const GAME_COMM_GP: i32 = -0x204;

/// A `gp_8`-relative global address.
#[inline(always)]
pub(crate) fn gp_8(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Lobby / setup managers.

// ---------------------------------------------------------------------------
// Network events.

/// `NetEvent* NetEvent_Clone(NetEvent* e)` (0x267e48): allocate 8 bytes from
/// the network heap (tagged with `D_00480488`) and copy the event's first
/// word and the class vtable at_3 `D_004812B0`. 20 cycles plus the allocation.
pub fn net_event_clone(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = sx(0x0048_0488);
        frame.save(c, 16, 0x10);
        let self_ = r32(c, A0);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[A0][0] = 8;
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        call_ptr(c, callee::EA_MEM_ALLOC_NAMED_2, 0x0026_7e70)?;
        c.g[A1][0] = c.lw(self_);
        c.g[V1][0] = sx(0x0048_12b0);
        c.g[A0][0] = c.g[V0][0];
        frame.restore(c, 16, 0x10);
        frame.restore_ra(c, 0);
        c.sw(p_m2(r32(c, A0), 4), c.g[V1][0]);
        c.sw(r32(c, A0), c.g[A1][0]);
        frame.close(c);
        Ok(())
    })
}

/// A `gp_9`-relative global.
#[inline(always)]
pub(crate) fn gp_9(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

/// `lw` (sign-extended).
#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

// ---------------------------------------------------------------------------
// Net-event destructors, replay and script engine.

// ---------------------------------------------------------------------------
// Shared login / voip.

/// `void cSharedLoginMan_McDeletePath(void* name, int code)` (0x266240):
/// format the memory-card error, copy the path into a local buffer, show the
/// error and set the login state to 0xd.
pub fn cshared_login_man_mc_delete_path(c: &mut Cpu) {
    c.cycles += 22;
    let frame = Frame::open(c, 0x90);
    frame.save(c, S1, 0x70);
    c.g[S1][0] = c.g[A0][0];
    frame.save(c, S0, 0x80);
    c.g[A0][0] = c.g[A1][0];
    frame.save_ra(c, 0x60);
    c.g[A1][0] = c.g[SP][0];
    if call_ptr(c, 0x003f_a1d0, 0x0026_6260).is_err() {
        return;
    }
    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
    c.g[A1][0] = c.g[S1][0];
    c.g[A0][0] = c.g[S0][0];
    if call_ptr(c, 0x0041_66f4, 0x0026_6270).is_err() {
        return;
    }
    c.g[A0][0] = Addr(gp_10(c, 0x2e8)).lw(c);
    c.g[A1][0] = c.g[S0][0];
    if call_ptr(c, 0x002c_6ce0, 0x0026_627c).is_err() {
        return;
    }
    c.g[V0][0] = 0xd;
    frame.restore(c, S0, 0x80);
    frame.restore(c, S1, 0x70);
    c.g[RA][0] = Addr(p_3(c, SP, 0x60)).ld(c);
    c.sw(gp_10(c, 0x2e4), c.g[V0][0]);
    let ra = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
    c.pc = ra;
}

// ---------------------------------------------------------------------------
// Net event clone constructors.

/// The three clone constructors: allocate 0xc bytes from pool `+0x488`,
/// store the event code, the class vtable and the copied sequence number.
macro_rules! event_clone {
    ($fname:ident, $doc:expr, $ret:expr, $word:expr, $vt:expr) => {
        #[doc = $doc]
        pub fn $fname(c: &mut Cpu) {
            guest(c, |c| {
                c.cycles += 23;
                let frame = Frame::open(c, 0x20);
                c.g[A1][0] = 0x0048_0000;
                frame.save(c, S0, 0x10);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
                c.g[S0][0] = c.g[A0][0];
                frame.save_ra(c, 0);
                c.g[A0][0] = 0xc;
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                call_ptr(c, 0x0031_7d70, $ret)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = lw_2(c, p_4(c.g[S0][0], 8));
                c.g[V0][0] = $word;
                c.g[V1][0] = $vt;
                sw_2(c, (c.g[A0][0] as u32), c.g[V0][0]);
                frame.restore(c, S0, 0x10);
                c.g[V0][0] = c.g[A0][0];
                frame.restore_ra(c, 0);
                sw_2(c, p_4(c.g[A0][0], 4), c.g[V1][0]);
                sw_2(c, p_4(c.g[A0][0], 8), c.g[A1][0]);
                frame.close(c);
                Ok(())
            })
        }
    };
}

event_clone!(
    net_event102_clone,
    "`NetEvent102_Clone(NetEvent102* self)` (0x267ec8): copy the event code 0x102.",
    0x0026_7ef0,
    0x102,
    0x0048_1290
);

event_clone!(
    net_event102_base_clone,
    "`NetEvent102Base_Clone(NetEvent* self)` (0x267f58): copy the base event 0x102.",
    0x0026_7f80,
    0x102,
    0x0048_1290
);

event_clone!(
    net_error_event_clone,
    "`NetErrorEvent_Clone(NetErrorEvent* self)` (0x267fe8): copy the error event 0x116.",
    0x0026_8010,
    0x116,
    0x0048_1250
);

// ---------------------------------------------------------------------------
// Network and script objects.

// ---------------------------------------------------------------------------
// Lobby.

/// `void LobbyMan_SendChat(LobbyMan* self, void* value)` (0x25aae0): format the
/// chat field into a 0x200-byte buffer and send it on the lobby socket.
pub fn lobby_man_send_chat(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x220);
        frame.save(c, S0, 0x210);
        frame.save_ra(c, 0x200);
        c.g[S0][0] = c.g[A0][0];
        c.g[V0][0] = lw_3(c, c.g[S0][0] as u32);
        let inactive = c.g[V0][0] == 0;
        c.g[A3][0] = c.g[A1][0];
        if !inactive {
            c.cycles += 13;
            c.g[A2][0] = 0x004a_0000;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3010));
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x200;
            Addr(c.g[SP][0] as u32).sb(c, 0);
            call_ptr(c, 0x0025_9288, 0x0025_ab14)?;
            c.g[A1][0] = 0x6d65_0000;
            c.g[A0][0] = lw_3(c, p_5(c.g[S0][0], 0x54));
            c.g[A1][0] |= 0x7367;
            c.g[A2][0] = c.g[SP][0];
            c.g[A3][0] = 0;
            c.g[T0][0] = 0;
            call_ptr(c, 0x003e_8b10, 0x0025_ab30)?;
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x210);
        frame.restore_ra(c, 0x200);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Network events.

// ---------------------------------------------------------------------------
// Net / lobby / UI.

/// `void LobbyMan_QueryOwnStats(LobbyMan* self)` (0x25cfe0): format the
/// player's stats into a tag string and queue request 0x1b.
pub fn lobbyman_query_own_stats(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x220));
        c.g[A2][0] = 0x004a_0000;
        c.sq(S0, p_m2(c.g[SP][0] as u32, 0x210));
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3108));
        c.sd(p_m2(c.g[SP][0] as u32, 0x200), c.g[RA][0]);
        c.g[S0][0] = c.g[A0][0];
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x200;
        c.g[A3][0] = Addr(p_m2(c.g[S0][0] as u32, 0x80)).lw(c);
        c.g[RA][0] = sx(0x0025_d00c);
        c.sb(c.g[SP][0] as u32, 0);
        call_ptr(c, 0x003e_c180, 0x0025_d00c)?;
        c.g[T0][0] = 0x0027_0000;
        c.g[A2][0] = 0x6f6e_0000;
        c.g[AT][0] = 0x41a0_0000;
        c.mtc1(AT, 12);
        c.g[A0][0] = c.g[S0][0];
        c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7340));
        c.g[A1][0] = 0x1b;
        c.g[A2][0] = c.g[A2][0] | 0x6c6e;
        c.g[A3][0] = c.g[SP][0];
        call_ptr(c, 0x0025_b608, 0x0025_d034)?;
        c.lq(S0, p_m2(c.g[SP][0] as u32, 0x210));
        c.g[RA][0] = c.ld(p_m2(c.g[SP][0] as u32, 0x200));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x220));
        c.pc = ra;
        Ok(())
    })
}

/// `cSharedLoginMan_McMkdir(self, name, code)` 0x266170: fill the memory-card
/// error record, copy the name into a local buffer and ask the MC layer to
/// create the directory; record the pending request kind.
pub fn c_shared_login_man_mc_mkdir(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 26;
        let frame = Frame::open(c, 0xa0);
        frame.save(c, S1, 0x80);
        frame.save(c, S2, 0x70);
        let self_ = abi::arg64(c, 0);
        let name = abi::arg64(c, 1);
        c.g[S1][0] = self_;
        c.g[S2][0] = name;
        frame.save(c, S0, 0x90);
        frame.save_ra(c, 0x60);
        c.g[A1][0] = sp(c) as u64;
        c.g[A0][0] = abi::arg64(c, 2);
        call_ptr(c, 0x003f_a1d0, 0x0026_6198)?;
        let buf = p_m2(sp(c), 0x10);
        c.g[S0][0] = sx(buf);
        c.g[A1][0] = self_;
        c.g[A0][0] = sx(buf);
        call_ptr(c, 0x0041_66f4, 0x0026_61a8)?;
        c.g[A0][0] = Addr(gp_11(c, 0x2e8)).lw(c);
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S2][0];
        call_ptr(c, 0x002c_6c50, 0x0026_61b8)?;
        c.g[V0][0] = 0xb;
        frame.restore(c, S0, 0x90);
        frame.restore(c, S1, 0x80);
        frame.restore(c, S2, 0x70);
        frame.restore_ra(c, 0x60);
        Addr(gp_11(c, 0x2e4)).sw(c, c.g[V0][0]);
        frame.close(c);
        Ok(())
    })
}

/// `cSharedLoginMan_McDeleteFile(self, name, code)` 0x2661d8: fill the error
/// record, format the path and ask the MC layer to remove the file.
pub fn c_shared_login_man_mc_delete_file(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 26;
        let frame = Frame::open(c, 0x90);
        frame.save(c, S0, 0x80);
        frame.save(c, S1, 0x70);
        let self_ = abi::arg64(c, 0);
        let name = abi::arg64(c, 1);
        c.g[S0][0] = self_;
        c.g[S1][0] = name;
        frame.save_ra(c, 0x60);
        c.g[A1][0] = sp(c) as u64;
        c.g[A0][0] = abi::arg64(c, 2);
        call_ptr(c, 0x003f_a1d0, 0x0026_61fc)?;
        c.g[A2][0] = c.g[S0][0];
        c.g[A1][0] = 0x4a0000;
        c.g[S0][0] = sx(p_m2(sp(c), 0x10));
        c.g[A3][0] = c.g[S1][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = sx(0x004a_33e8);
        call_ptr(c, 0x0041_7828, 0x0026_6218)?;
        c.g[A0][0] = Addr(gp_11(c, 0x2e8)).lw(c);
        c.g[A1][0] = c.g[S0][0];
        call_ptr(c, 0x002c_6ce0, 0x0026_6224)?;
        c.g[V0][0] = 0xc;
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore_ra(c, 0x60);
        Addr(gp_11(c, 0x2e4)).sw(c, c.g[V0][0]);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Net and buddy manager.

/// `cSetupMan` quit-event hook helpers.

/// `LobbyMan_RequestNews(self, value)` (0x25e0c8): when the lobby manager is
/// connected, format the tag-encoded "news" request and send it.
pub fn lobby_man_request_news(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x120);
        frame.save(c, S0, 0x110);
        frame.save_ra(c, 0x100);
        c.g[S0][0] = c.g[A0][0];
        c.g[V0][0] = Addr(c.g[S0][0] as u32).lw(c);
        let idle = c.g[V0][0] == 0;
        c.g[A2][0] = 0x4a0000;
        if !idle {
            c.cycles += 16;
            c.g[A3][0] = c.g[A1][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2f58));
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x100;
            Addr(c.g[SP][0] as u32).sb(c, 0);
            call_ptr(c, 0x003e_be40, 0x0025_e0fc)?;
            c.g[T0][0] = 0x270000;
            c.g[A2][0] = 0x6e650000;
            c.g[AT][0] = 0x41a00000;
            c.mtc1(AT, 12);
            c.g[A0][0] = c.g[S0][0];
            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7228));
            c.g[A1][0] = 0xe;
            c.g[A2][0] = c.g[A2][0] | 0x7773;
            c.g[A3][0] = c.g[SP][0];
            call_ptr(c, 0x0025_b608, 0x0025_e124)?;
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `int cSharedLoginMan_McOpen(cSharedLoginMan* m, void* a, char* buf,
/// int slot)` (0x002660c8): format the slot's name into a stack buffer, then
/// ask the memory card manager to open it; returns 4.
pub fn c_shared_login_man_mc_open(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 32;
        c.g[SP][0] = sx(sp(c).wrapping_sub(0xb0));
        c.sq(S1, sp(c).wrapping_add(0x90));
        c.sq(S2, sp(c).wrapping_add(0x80));
        c.g[S1][0] = c.g[A1][0];
        c.sq(S3, sp(c).wrapping_add(0x70));
        c.g[S2][0] = c.g[A0][0];
        c.g[A1][0] = c.g[SP][0];
        c.sq(S0, sp(c).wrapping_add(0xa0));
        c.sd(sp(c).wrapping_add(0x60), c.g[RA][0]);
        c.g[S3][0] = c.g[A3][0];
        c.g[A0][0] = c.g[A2][0];
        call_ptr(c, 0x003f_a1d0, 0x0026_60f8)?; // SLoginMc_GetPortSlot
        c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A1][0] = sx(0x004a_33e8);
        c.g[A3][0] = c.g[S1][0];
        c.g[A2][0] = c.g[S2][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0041_7828, 0x0026_6114)?; // sprintf
        c.g[A0][0] = c.lw(gpa(c, 0x2e8));
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S3][0];
        call_ptr(c, 0x002c_6968, 0x0026_6124)?; // cPS2MemCard_RequestOpen
        c.g[V0][0] = 4;
        c.lq(S0, sp(c).wrapping_add(0xa0));
        c.lq(S1, sp(c).wrapping_add(0x90));
        c.lq(S2, sp(c).wrapping_add(0x80));
        c.lq(S3, sp(c).wrapping_add(0x70));
        c.g[RA][0] = c.ld(sp(c).wrapping_add(0x60));
        c.sw(gpa(c, 0x2e4), c.g[V0][0]);
        c.g[SP][0] = sx(sp(c).wrapping_add(0xb0));
        abi::ret(c);
        Ok(())
    })
}

/// `void LobbyMan_ChalRequestJoin(LobbyMan* self, const char* name)`
/// (0x25fad0): build the challenge tag record and send a join request.
pub fn lobby_man_chal_request_join(c: &mut Cpu) {
    guest(c, |c| {
        lobby_chal_request(
            c,
            0x004a_3250,
            0x18,
            [0x0025_fafc, 0x0025_fb18, 0x0025_fb48],
        )
    });
}

/// `void LobbyMan_ChalRequestHost(LobbyMan* self, const char* name)`
/// (0x25fa48): build the challenge tag record and send a host request.
pub fn lobby_man_chal_request_host(c: &mut Cpu) {
    guest(c, |c| {
        lobby_chal_request(
            c,
            0x004a_3240,
            0x15,
            [0x0025_fa74, 0x0025_fa90, 0x0025_fac0],
        )
    });
}

/// Shared body of the two challenge requests: a 0x100-byte tag buffer with
/// the name and the "chal" field, then `LobbyMan_SendRequest(self, kind,
/// 0x6368616c, buf, 20.0f)`.
pub(crate) fn lobby_chal_request(c: &mut Cpu, tag: u32, kind: u64, rets: [u32; 3]) -> Flow {
    c.cycles += 34;
    let frame = Frame::open(c, 0x120);
    c.g[A3][0] = c.g[A1][0];
    frame.save(c, S0, 0x110);
    c.g[A2][0] = 0x4a_0000;
    c.g[S0][0] = c.g[A0][0];
    frame.save_ra(c, 0x100);
    c.g[A0][0] = c.g[SP][0];
    c.g[A2][0] = sx(0x004a_3108);
    c.sb(r32(c, SP), 0);
    c.g[RA][0] = sx(rets[0]);
    c.g[A1][0] = 0x100;
    call_ptr(c, 0x003e_c180, rets[0])?;
    c.g[A2][0] = 0x4a_0000;
    c.g[A3][0] = 0x4a_0000;
    c.g[A0][0] = c.g[SP][0];
    c.g[A2][0] = sx(0x004a_2f68);
    c.g[A3][0] = sx(tag);
    c.g[RA][0] = sx(rets[1]);
    c.g[A1][0] = 0x100;
    call_ptr(c, 0x003e_c180, rets[1])?;
    c.g[V1][0] = 0x1;
    c.g[T0][0] = 0x27_0000;
    c.g[A2][0] = 0x6368_0000;
    c.g[AT][0] = 0x41a0_0000;
    c.mtc1(1, 12);
    Addr(r32(c, S0)).sw(c, c.g[V1][0]);
    c.g[A0][0] = c.g[S0][0];
    c.g[T0][0] = sx(0x0026_8ea0);
    c.g[A1][0] = kind;
    c.g[A2][0] = c.g[A2][0] | 0x616c;
    c.g[RA][0] = sx(rets[2]);
    c.g[A3][0] = c.g[SP][0];
    callee::LOBBY_MAN_SEND_REQUEST.call(c, rets[2])?;
    frame.restore(c, S0, 0x110);
    frame.restore_ra(c, 0x100);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// Buddy manager.

/// `void LobbyMan_PeekRoom(LobbyMan* self, int room)` (0x25d770): build the
/// room name and send the "peek" lobby request.
pub fn lobby_man_peek_room(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        open(c, 0x130);
        let sp0 = spv(c);
        c.sq(16, at_2(sp0, 0x120));
        c.sq(17, at_2(sp0, 0x110));
        c.g[S0][0] = c.g[A0][0];
        c.sd(at_2(sp0, 0x100), c.g[RA][0]);
        let this = c.g[S0][0];
        c.g[V0][0] = lw_at_5(c, this, 0);
        c.g[V1][0] = 0x4a0000;
        let nolist = c.g[V0][0] == 0;
        if !nolist {
            // The two name sources: the room name (or the empty name).
            c.cycles += 4;
            c.sb(sp0, 0);
            c.g[V0][0] = u64::MAX;
            let unnamed = c.g[A1][0] == c.g[V0][0];
            c.g[S1][0] = sx(at_2(c.g[V1][0] as u32, 0x2f58));
            if !unnamed {
                c.cycles += 4;
                callee::LOBBY_GET_ROOM_NAME.call(c, 0x0025_d7a8)?;
                c.g[A2][0] = c.g[S1][0];
            } else {
                c.cycles += 3;
                c.g[V0][0] = 0x4a0000;
                c.g[V0][0] = sx(at_2(c.g[V0][0] as u32, 0x2f40));
                c.g[A2][0] = c.g[S1][0];
            }
            c.cycles += 11;
            c.g[A3][0] = c.g[V0][0];
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_d7cc)?;
            c.g[A1][0] = 0x70650000;
            c.g[A0][0] = lw_at_5(c, this, 0x54);
            c.g[A1][0] = c.g[A1][0] | 0x656b;
            c.g[A2][0] = c.g[SP][0];
            c.g[A3][0] = 0;
            c.g[T0][0] = 0;
            call_ptr(c, callee::LOBBY_API_SEND, 0x0025_d7e8)?;
        }
        c.cycles += 5;
        c.lq(16, at_2(sp0, 0x120));
        c.lq(17, at_2(sp0, 0x110));
        c.g[RA][0] = c.ld(at_2(sp0, 0x100));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx(at_2(sp0, 0x130));
        c.pc = ra;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Network lock message.

// ---------------------------------------------------------------------------
// Buddy and script engine lookups.

/// `int BuddyMan_IsSameProductAt(BuddyMan* self, int idx)` (0x2633f8): true if
/// roster entry `idx`'s product tag equals this console's product.
pub fn buddy_man_is_same_product_at(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        let idx_negative = (c.g[S0][0] as i64) < 0;
        c.g[S1][0] = c.g[A0][0];
        let mut zero = false;
        if idx_negative {
            zero = true;
        } else {
            c.cycles += 5;
            callee::BUDDY_MAN_GET_ROSTER_COUNT_3.call(c, 0x0026_341c)?;
            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
            let out_of_range = c.g[V0][0] != 0;
            c.g[V0][0] = 0;
            if !out_of_range {
                c.cycles += 5;
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = c.g[S1][0];
                callee::BUDDY_MAN_GET_ROSTER_ENTRY_3.call(c, 0x0026_3434)?;
                c.g[A1][0] = 0x4a0000;
                if c.g[V0][0] == 0 {
                    zero = true;
                } else {
                    c.cycles += 14;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x54));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x31f8));
                    call_ptr(c, table_callee::TAG_FIELD_FIND, 0x0026_3448)?;
                    c.g[A3][0] = 0x4a0000;
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0x10;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f40));
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, table_callee::TAG_FIELD_GET_STRING4, 0x0026_3460)?;
                    c.g[A0][0] = lw_4(c, S1, 0xec);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, table_callee::BUDDY_PRODUCT_COMPARE, 0x0026_346c)?;
                    c.g[V0][0] = (c.g[V0][0] < 1) as u64;
                }
            }
        }
        if zero {
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_SendPrivateMessage(Lobby*, char* to, char* message)`
/// (0x25fb80): build a 0x100-byte request tag from `to` (field 0x4a3258) and
/// `message` (field 0x4a3010) with the 0x40004000 flags, then send the request
/// (`0x6d657367`) to the lobby name at_3 `lobby+0x54`.
pub fn lobby_man_send_private_message(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 39;
        let frame = Frame::open(c, 0x130);
        c.g[A3][0] = c.g[A1][0];
        frame.save(c, S0, 0x120);
        c.g[A1][0] = 0x100;
        frame.save(c, S1, 0x110);
        c.g[S0][0] = c.g[A2][0];
        c.g[S1][0] = c.g[A0][0];
        c.g[A2][0] = 0x004a_0000;
        frame.save_ra(c, 0x100);
        c.g[A0][0] = c.g[SP][0];
        Addr(c.g[SP][0] as u32).sb(c, 0);
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3258));
        call_ptr(c, 0x003e_c180, 0x0025_fbb4)?; // TagFieldSetString
        c.g[A2][0] = 0x004a_0000;
        c.g[A0][0] = c.g[SP][0];
        c.g[A3][0] = c.g[S0][0];
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3010));
        c.g[A1][0] = 0x100;
        call_ptr(c, 0x003e_c180, 0x0025_fbcc)?;
        c.g[A2][0] = 0x004a_0000;
        c.g[A3][0] = 0x4000_4000;
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3260));
        c.g[A1][0] = 0x100;
        call_ptr(c, 0x003e_bf28, 0x0025_fbe8)?; // TagFieldSetFlags
        c.g[A0][0] = lw(c, p_m2(c.g[S1][0] as u32, 0x54));
        c.g[A3][0] = 0x0027_0000;
        c.g[A1][0] = 0x6d65_0000;
        c.g[T0][0] = c.g[S1][0];
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x7138));
        c.g[A1][0] |= 0x7367;
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x003e_8b10, 0x0025_fc08)?; // LobbyApi_Send
        frame.restore(c, S0, 0x120);
        frame.restore(c, S1, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    });
}

/// `void* LobbyMan_GetRankListEntry(self, outIndex, outSlot, outField)`
/// (0x25f388): resolve the current rank-list handle to its tag structure and
/// hand back its two fields.
pub fn lobby_man_get_rank_list_entry(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S1, 0x40);
        frame.save(c, S2, 0x30);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S3, 0x20);
        c.g[S2][0] = c.g[A2][0];
        frame.save(c, S0, 0x50);
        frame.save_ra(c, 0x10);
        c.g[V0][0] = Addr(r32(c, S1)).lw(c);
        let active = c.g[V0][0] != 0;
        c.g[S3][0] = c.g[A3][0];
        let entry: u64;
        if !active {
            c.cycles += 2;
            c.g[V0][0] = 0;
        } else {
            c.cycles += 8;
            c.g[V0][0] = Addr(p_m2(r32(c, S1), 0xf8)).lw(c);
            c.g[V0][0] = sx(r32(c, V0) << 2);
            c.g[V0][0] = sx(p_m2(r32(c, S1), r32(c, V0)));
            c.g[A0][0] = Addr(p_m2(r32(c, V0), 0x1ec)).lw(c);
            call_ptr(c, 0x003e_e560, 0x0025f3d0)?;
            c.g[S0][0] = c.g[V0][0];
            let missing = c.g[S0][0] == 0;
            c.g[A3][0] = sx(0x004a_0000);
            entry = c.g[S0][0];
            if !missing {
                c.cycles += 10;
                c.g[A0][0] = sx(p_m2(r32(c, S0), 0x28));
                c.g[A3][0] = sx(0x004a_2f30);
                c.g[A1][0] = c.g[SP][0];
                c.g[A2][0] = 8;
                call_ptr(c, 0x003e_d678, 0x0025f3f0)?;
                c.g[V1][0] = Addr(p_m2(r32(c, SP), 4)).lw(c);
                Addr(r32(c, S3)).sw(c, c.g[V1][0]);
                c.g[V0][0] = Addr(p_m2(r32(c, S1), 0xf8)).lw(c);
                let slot = c.g[V0][0] != 0;
                c.g[V0][0] = Addr(r32(c, SP)).lw(c);
                if !slot {
                    c.cycles += 1;
                    c.g[V0][0] = Addr(r32(c, S0)).lw(c);
                }
                c.cycles += 1;
                Addr(r32(c, S2)).sw(c, c.g[V0][0]);
            }
            c.cycles += 1;
            c.g[V0][0] = entry;
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Lobby manager: create the peer table.

// ---------------------------------------------------------------------------
// Lobby manager: list-changed handlers.

// ---------------------------------------------------------------------------
// Buddy manager: roster replies.

// ---------------------------------------------------------------------------
/// `ChatEvent_Clone` (0x2680a8): deep-copy a chat event, cloning its two
/// strings and returning the new object.
pub fn chat_event_clone(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 44;
        let frame = Frame::open(c, 0x60);
        c.g[A1][0] = 0x480000;
        frame.save(c, S2, 0x30);
        c.g[A2][0] = 0x20000000;
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S0, 0x50);
        frame.save(c, S1, 0x40);
        c.g[A3][0] = 0u64;
        frame.save_ra(c, 0x20);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x498));
        c.g[A0][0] = 0x10;
        call_ptr(c, 0x00317d70, 0x0026_80d8)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x8));
        call_ptr(c, 0x00317fe8, 0x0026_80e8)?;
        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xc));
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x00317fe8, 0x0026_80f8)?;
        c.g[V1][0] = 0x480000;
        c.g[V0][0] = 0xde;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1230));
        c.g[A1][0] = c.g[SP][0];
        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8));
        c.sw(c.g[S0][0] as u32, c.g[V0][0]);
        call_ptr(c, 0x00317fe8, 0x0026_8118)?;
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[A1][0] = c.g[S1][0];
        call_ptr(c, 0x00317fe8, 0x0026_8124)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x00318260, 0x0026_8130)?;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x00318260, 0x0026_813c)?;
        c.g[V0][0] = c.g[S0][0];
        c.lq(17, frame.at(c, 0x40));
        c.lq(16, frame.at(c, 0x50));
        c.lq(18, frame.at(c, 0x30));
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_StartQuickPlay(self, request, int mode)` (0x25ee20): when
/// the lobby manager is idle, build the quick-play request tags and send it.
pub fn lobby_man_start_quick_play(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x130);
        frame.save(c, S0, 0x120);
        frame.save(c, S1, 0x110);
        c.g[V1][0] = c.g[A2][0];
        let this = c.g[A0][0];
        c.g[S0][0] = this;
        frame.save_ra(c, 0x100);
        c.g[V0][0] = Addr(this as u32).lw(c);
        let idle = c.g[V0][0] == 0;
        c.g[S1][0] = c.g[A1][0];
        let mut tail = 1;
        if !idle {
            c.cycles += 3;
            c.g[V0][0] = c.g[V0][0] ^ 0x1;
            if c.g[V0][0] != 0 {
                tail = 0;
            } else {
                c.cycles += 28;
                c.sw(p_m2(c.g[S0][0] as u32, 0xa4), c.g[V1][0]);
                c.g[A2][0] = 0x4a0000;
                c.g[A3][0] = 0x480000;
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3200));
                c.g[A0][0] = c.g[SP][0];
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x8d0));
                c.sb(c.g[SP][0] as u32, 0);
                c.g[A1][0] = 0x100;
                call_ptr(c, 0x003e_c180, 0x0025_ee74)?;
                c.g[A2][0] = 0x4a0000;
                c.g[T1][0] = 0x4a0000;
                c.g[T0][0] = 0x14;
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3208));
                c.g[A3][0] = c.g[S1][0];
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = 0x100;
                c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x2f30));
                call_ptr(c, 0x003e_c3c0, 0x0025_ee98)?;
                c.g[T0][0] = 0x270000;
                c.g[A2][0] = 0x71750000;
                c.g[AT][0] = 0x41a00000;
                c.mtc1(1, 12);
                c.g[A0][0] = c.g[S0][0];
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7188));
                c.g[A1][0] = 0x12;
                c.g[A2][0] = c.g[A2][0] | 0x696b;
                c.g[A3][0] = c.g[SP][0];
                call_ptr(c, 0x0025_b608, 0x0025_eec0)?;
            }
        }
        c.cycles += tail;
        frame.restore(c, S0, 0x120);
        c.cycles += 4;
        frame.restore(c, S1, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Buddy manager.

/// `int BuddyMan_HasChallenger(BuddyMan* m, const char* name)` (0x263128):
/// walk the challenger list comparing names; returns 1 and bumps the entry's
/// flag on a match, 0 at_3 the end of the list.
pub fn buddy_man_has_challenger(c: &mut Cpu) {
    // Dispatcher-shaped: an event at_3 a back edge can unwind and the trampoline
    // resumes at_3 the loop head, so `pc` selects the stage and the loop state
    // lives in s0-s3 exactly as the generated code keeps it.
    const ENTRY: u32 = 0x0026_3128;
    const MATCHED: u32 = 0x0026_3164;
    const NEXT: u32 = 0x0026_316c;
    const CHECK: u32 = 0x0026_3188;
    const ADVANCE: u32 = 0x0026_31a8;
    const DONE: u32 = 0x0026_31c4;
    guest(c, |c| {
        // The frame lives on the guest stack, so a resumed call finds it at_3
        // the same sp-relative offsets; only `sp` itself is set in ENTRY.
        let frame = Frame { size: 0x60 };
        let mut pc = c.pc;
        loop {
            match pc {
                ENTRY => {
                    c.cycles += 13;
                    c.g[SP][0] = sx(r(c, SP).wrapping_sub(0x60));
                    frame.save(c, S2, 0x30);
                    frame.save(c, S3, 0x20);
                    frame.save(c, S0, 0x50);
                    let this = r(c, A0);
                    c.g[S3][0] = sx(this);
                    frame.save(c, S1, 0x40);
                    frame.save_ra(c, 0x10);
                    c.g[V1][0] = Addr(p_m2(this, 0xc0)).lw(c);
                    c.g[S0][0] = Addr(p_m2(this, 0xbc)).lw(c);
                    c.g[V0][0] = sx(r(c, V1).wrapping_sub(r(c, S0)));
                    c.g[V0][0] = sx((r(c, V0) as i32 >> 2) as u32);
                    let empty = c.g[V0][0] == 0;
                    c.g[S2][0] = c.g[A1][0];
                    if empty {
                        c.cycles += 2;
                        c.g[V0][0] = 0;
                        pc = DONE;
                    } else {
                        pc = 0x0026_3174;
                    }
                    continue;
                }
                0x0026_3174 => {
                    c.cycles += 3;
                    c.g[S1][0] = c.g[S0][0];
                    let at_end = c.g[S1][0] == c.g[V1][0];
                    c.g[V0][0] = 0;
                    if at_end {
                        pc = DONE;
                    } else {
                        pc = 0x0026_3180;
                    }
                    continue;
                }
                0x0026_3180 => {
                    c.cycles += 2;
                    c.g[S0][0] = Addr(r(c, S1)).lw(c);
                    pc = CHECK;
                    continue;
                }
                MATCHED => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(NEXT);
                    c.g[A1][0] = 2;
                    call_ptr(c, 0x0031_8260, NEXT)?;
                    c.g[V0][0] = 1;
                    pc = DONE;
                    continue;
                }
                CHECK => {
                    c.cycles += 8;
                    c.g[A0][0] = sx(r(c, SP));
                    c.g[RA][0] = sx(0x0026_3194);
                    c.g[A1][0] = c.g[S2][0];
                    call_ptr(c, 0x0031_82d8, 0x0026_3194)?;
                    c.g[A0][0] = Addr(r(c, S0)).lw(c);
                    c.g[RA][0] = sx(0x0026_31a0);
                    c.g[A1][0] = c.g[S2][0];
                    call_ptr(c, 0x0041_65a8, 0x0026_31a0)?;
                    let same = c.g[V0][0] == 0;
                    c.g[A0][0] = sx(r(c, SP));
                    if same {
                        if event_due(c) {
                            if crate::events::deliver_event(c, MATCHED) {
                                return Ok(());
                            }
                        }
                        pc = MATCHED;
                        continue;
                    }
                    pc = ADVANCE;
                    continue;
                }
                ADVANCE => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0026_31b0);
                    c.g[A1][0] = 2;
                    call_ptr(c, 0x0031_8260, 0x0026_31b0)?;
                    c.g[S1][0] = sx(r(c, S1).wrapping_add(4));
                    c.g[V0][0] = Addr(p_m2(r(c, S3), 0xc0)).lw(c);
                    if c.g[S1][0] != c.g[V0][0] {
                        c.g[S0][0] = Addr(r(c, S1)).lw(c);
                        pc = CHECK;
                        if event_due(c) {
                            if crate::events::deliver_event(c, CHECK) {
                                return Ok(());
                            }
                        }
                        continue;
                    }
                    pc = 0x0026_31c0;
                    continue;
                }
                0x0026_31c0 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0;
                    pc = DONE;
                    continue;
                }
                DONE => {
                    c.cycles += 7;
                    frame.restore(c, 16, 0x50);
                    frame.restore(c, 17, 0x40);
                    frame.restore(c, 18, 0x30);
                    frame.restore(c, 19, 0x20);
                    frame.restore_ra(c, 0x10);
                    frame.close(c);
                    return Ok(());
                }
                other => {
                    c.jump_out(other, ENTRY, 0x0026_31e0);
                    return Ok(());
                }
            }
        }
    })
}

// ---------------------------------------------------------------------------
// `LobbyMan_CreateRoom` (0x0025dac0).
//
// `void LobbyMan_CreateRoom(LobbyMan* self, char* name, int players, int mode)`:
// format the room name, append the optional password and send the create
// request.

pub fn lobby_man_create_room(c: &mut Cpu) {
    guest(c, |c| {
        'b_25db68: {
            c.cycles += 11;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x240));
            c.g[V1][0] = c.g[A2][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x220));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x210));
            c.g[S1][0] = c.g[A3][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x230));
            c.g[S2][0] = c.g[A0][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x200), c.g[RA][0]);
            c.g[V0][0] = c.lw(c.g[S2][0] as u32);
            let t = c.g[V0][0] == 0u64;
            c.g[A0][0] = c.g[A1][0];
            if t {
                break 'b_25db68;
            } else {
                'b_25db40: {
                    c.cycles += 16;
                    c.g[A2][0] = c.g[A0][0];
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A3][0] = c.g[V1][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3150));
                    c.g[RA][0] = sx(0x0025db08);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00417828, 0x0025db08)?;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A3][0] = c.g[S0][0];
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2f58));
                    c.sb(c.g[SP][0] as u32, 0u64);
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0025db24);
                    c.g[A1][0] = 0x100;
                    call_ptr(c, 0x003ec180, 0x0025db24)?;
                    let t = c.g[S1][0] == 0u64;
                    c.g[A2][0] = 0x4a0000;
                    if t {
                        break 'b_25db40;
                    } else {
                        c.cycles += 5;
                        c.g[A3][0] = c.g[S1][0];
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3040));
                        c.g[A0][0] = c.g[SP][0];
                        c.g[RA][0] = sx(0x0025db40);
                        c.g[A1][0] = 0x100;
                        call_ptr(c, 0x003ec180, 0x0025db40)?;
                        break 'b_25db40;
                    }
                }
                c.cycles += 10;
                c.g[T0][0] = 0x270000;
                c.g[A2][0] = 0x726f0000;
                c.g[AT][0] = 0x41a00000;
                c.mtc1(1, 12);
                c.g[A0][0] = c.g[S2][0];
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x72a0));
                c.g[A1][0] = 0x11;
                c.g[A2][0] = c.g[A2][0] | 0x6f6d;
                c.g[RA][0] = sx(0x0025db68);
                c.g[A3][0] = c.g[SP][0];
                call_ptr(c, 0x0025b608, 0x0025db68)?;
                break 'b_25db68;
            }
        }
        c.cycles += 6;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x230));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x220));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x210));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x200));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x240));
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `cSetupMan_HostRecvCancel` (0x00265398).
//
// `void cSetupMan_HostRecvCancel(cSetupMan* self, Packet* out)`: acknowledge a
// cancelled join and pass the queue on.

// ---------------------------------------------------------------------------
// Setup manager / audio / song setup.

// ---------------------------------------------------------------------------
// LobbyMan_SendLockChal (0x000025fc70).

// ---------------------------------------------------------------------------
// LobbyMan_OnDisconnect (0x00002598c8).

// ---------------------------------------------------------------------------
// LobbyMan_ParseNameSuggestions (0x000025bc48).

/// `LobbyMan_ParseNameSuggestions`: parse the name-suggestion list the server sent.
pub fn lobby_man_parse_name_suggestions(c: &mut Cpu) {
    guest(c, |c| {
        'b_25bd1c: {
            'b_25bd18: {
                c.cycles += 20;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x140));
                c.g[V0][0] = 0x4a0000;
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.g[S1][0] = c.g[A0][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x100), c.g[RA][0]);
                c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xc));
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3090));
                call_ptr(c, 0x003eb6d8, 0x0025bc70)?;
                c.g[A3][0] = 0x4a0000;
                c.g[A0][0] = c.g[V0][0];
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f40));
                c.g[A1][0] = c.g[SP][0];
                c.g[A2][0] = 0x100;
                call_ptr(c, 0x003ed378, 0x0025bc88)?;
                c.g[V1][0] = c.lb(c.g[SP][0] as u32);
                c.g[S0][0] = c.g[SP][0];
                let t = c.g[V1][0] == 0u64;
                c.sw((c.g[S1][0] as u32).wrapping_add(0x284), 0u64);
                if t {
                    break 'b_25bd18;
                } else {
                    c.cycles += 2;
                    c.g[S2][0] = 0x2c;
                    c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                    'l_25bca0: loop {
                        'b_25bce4: {
                            'b_25bce0: {
                                c.cycles += 2;
                                let t = c.g[V0][0] == 0u64;
                                c.g[A1][0] = c.g[S0][0];
                                if t {
                                    break 'b_25bce0;
                                } else {
                                    'b_25bccc: {
                                        c.cycles += 2;
                                        let t = c.g[V0][0] == c.g[S2][0];
                                        c.g[V1][0] = 0x2c;
                                        if t {
                                            break 'b_25bccc;
                                        } else {
                                            c.cycles += 2;
                                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                            'l_25bcb8: loop {
                                                c.cycles += 3;
                                                c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                                                if c.g[V0][0] == 0u64 {
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[S1][0] as u32).wrapping_add(0x284)
                                                        );
                                                    break 'b_25bce4;
                                                } else {
                                                    c.cycles += 2;
                                                    if c.g[V0][0] != c.g[V1][0] {
                                                        c.g[S0][0] =
                                                            sx((c.g[S0][0] as u32)
                                                                .wrapping_add(0x1));
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x0025bcb8);
                                                        }
                                                        continue 'l_25bcb8;
                                                    } else {
                                                        break 'b_25bccc;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                                    if c.g[V0][0] == 0u64 {
                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x284));
                                        break 'b_25bce4;
                                    } else {
                                        c.cycles += 2;
                                        c.sb(c.g[S0][0] as u32, 0u64);
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        break 'b_25bce0;
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x284));
                            break 'b_25bce4;
                        }
                        c.cycles += 9;
                        c.g[A0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x274));
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x284), c.g[V0][0]);
                        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, 0x003184e8, 0x0025bcfc)?;
                        c.g[V1][0] = c.lb(c.g[S0][0] as u32);
                        if c.g[V1][0] == 0u64 {
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                            break 'b_25bd1c;
                        } else {
                            c.cycles += 4;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x284));
                            c.g[V0][0] = ((c.g[V0][0] as i64) < 4i64) as u64;
                            if c.g[V0][0] != 0u64 {
                                c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                                if event_due(c) {
                                    deliver_event_here(c, 0x0025bca0);
                                }
                                continue 'l_25bca0;
                            } else {
                                break 'b_25bd18;
                            }
                        }
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
            break 'b_25bd1c;
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x100));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
        c.pc = t;
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Lobby quick play.

// ---------------------------------------------------------------------------
// LobbyMan reply handlers
// ---------------------------------------------------------------------------

/// `void LobbyMan_EditAccount(LobbyMan *self, Msg *msg)` (0x25bf18): build the
/// account-edit screen's four message strings into a stack buffer and send
/// the "edit" request with the account id.
pub fn lobbyman_edit_account(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0x270);
        c.g[A2][0] = 0x004a_0000;
        frame.save(c, 17, 0x250);
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2f58));
        frame.save(c, 18, 0x240);
        c.g[S1][0] = abi::arg64(c, 1);
        frame.save(c, 16, 0x260);
        c.g[S2][0] = abi::arg64(c, 0);
        frame.save_ra(c, 0x230);
        let this = c.g[S2][0] as u32;
        let msg = c.g[S1][0] as u32;
        let buf = c.g[SP][0] as u32;

        c.g[A0][0] = sx(buf);
        c.g[A1][0] = 0x200;
        c.g[A3][0] = c.lw(this.wrapping_add(0x48));
        c.sb(buf, 0);
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bf50)?;
        c.g[V1][0] = c.lw(msg.wrapping_add(0x44));
        let no_title = c.g[V1][0] == 0;
        c.g[A2][0] = 0x004a_0000;
        if !no_title {
            c.cycles += 11;
            c.g[A3][0] = c.lw(this.wrapping_add(0x4c));
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3040));
            c.g[A0][0] = sx(buf);
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bf70)?;
            c.g[A2][0] = 0x004a_0000;
            c.g[A3][0] = c.lw(msg.wrapping_add(4));
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x30a0));
            c.g[A0][0] = sx(buf);
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bf88)?;
        }

        // Second string: the two "selected" markers.
        c.cycles += 3;
        c.g[V0][0] = c.lw(msg.wrapping_add(0x48));
        let none = c.g[V0][0] == 0;
        c.g[V0][0] = 0x59;
        if !none {
            c.cycles += 17;
            c.g[A0][0] = c.lw(msg.wrapping_add(0x38));
            c.g[V1][0] = c.lw(msg.wrapping_add(0x3c));
            c.g[A2][0] = 0x4e;
            if c.g[A0][0] != 0 {
                c.g[A2][0] = c.g[V0][0];
            }
            let line = c.g[SP][0] as u32 + 0x200;
            c.g[S0][0] = sx(line);
            c.g[A1][0] = 0x004a_0000;
            c.g[A3][0] = 0x4e;
            if c.g[V1][0] != 0 {
                c.g[A3][0] = c.g[V0][0];
            }
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3030));
            c.g[A0][0] = sx(line);
            callee::SPRINTF_6.call(c, 0x0025_bfc0)?;
            c.g[A2][0] = 0x004a_0000;
            c.g[A3][0] = c.g[S0][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3048));
            c.g[A0][0] = sx(buf);
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bfd8)?;
        }

        // Third string: the account id.
        c.cycles += 3;
        c.g[V0][0] = c.lw(msg.wrapping_add(0x4c));
        let no_id = c.g[V0][0] == 0;
        c.g[A0][0] = sx(buf);
        if !no_id {
            c.cycles += 5;
            c.g[A2][0] = 0x004a_0000;
            c.g[A3][0] = c.lw(msg.wrapping_add(0xc));
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3050));
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bff8)?;
        }

        // Send the request and queue a 0xc-byte node on self+0xf0.
        c.cycles += 34;
        c.g[AT][0] = 0x41a0_0000;
        c.mtc1(1, 12); // f12 = 20.0
        c.g[T0][0] = 0x0027_0000;
        c.g[A2][0] = 0x6564_0000;
        c.g[A3][0] = c.g[SP][0];
        c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7408));
        c.g[A1][0] = 5;
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = c.g[A2][0] | 0x6974;
        callee::LOBBYMAN_SEND_REQUEST.call(c, 0x0025_c020)?;

        c.g[S0][0] = 0xcd;
        c.g[A1][0] = 0x0048_0000;
        c.g[A0][0] = 8;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        callee::C_MEM_MAN_ALLOC.call(c, 0x0025_c03c)?;
        c.g[S1][0] = c.g[V0][0];
        c.g[V1][0] = c.lw(this.wrapping_add(0xf0));
        c.g[V0][0] = 0x0048_0000;
        c.sw(c.g[S1][0] as u32, c.g[S0][0]);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12b0));
        c.g[A1][0] = 0x0048_0000;
        c.sw((c.g[S1][0] as u32).wrapping_add(4), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x220), c.g[V1][0]);
        c.g[A0][0] = 0xc;
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        callee::C_MEM_MAN_ALLOC.call(c, 0x0025_c070)?;
        c.g[A1][0] = c.g[V0][0];
        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(8));
        if c.g[V0][0] != 0 {
            c.sw((c.g[A1][0] as u32).wrapping_add(8), c.g[S1][0]);
        }

        // Splice the node in after the list head.
        c.cycles += 15;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x220));
        frame.restore(c, 16, 0x260);
        c.sw(c.g[A1][0] as u32, c.g[V0][0]);
        frame.restore(c, 17, 0x250);
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(4));
        frame.restore(c, 18, 0x240);
        c.sw((c.g[A1][0] as u32).wrapping_add(4), c.g[V1][0]);
        frame.restore_ra(c, 0x230);
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(4));
        c.sw(c.g[A0][0] as u32, c.g[A1][0]);
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x220));
        c.sw((c.g[V0][0] as u32).wrapping_add(4), c.g[A1][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x210), c.g[A1][0]);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Net_UpdateConnect (0x263828)

/// `gp-0x238`: the comm system (`+0x20` its state: 5 connected, 6 failed;
/// `+0x28` the connection error); `gp-0xc8`: the lobby manager (`+0xf0` its
/// message list head); `gp-0x848`: the app (`+0x14` the frame time).
pub(crate) const NET_COMM_SYSTEM_GP: u32 = 0x238;

/// `gp+0x238`: the buddy manager (`BuddyMan`).
pub(crate) const BUDDY_MAN_GP: i32 = 0x238;

pub(crate) mod tag {

    pub const WHEN: u32 = 0x004a_2f80;

    pub const REPT: u32 = 0x004a_3278;

    pub const AUTH: u32 = 0x004a_2f78;

    pub const COMMERR: u32 = 0x004a_3280;

    pub const SCOMERR: u32 = 0x004a_3288;

    pub const FINISH0: u32 = 0x004a_3290;

    pub const FINISH1: u32 = 0x004a_3298;

    pub const DNF0: u32 = 0x004a_32a0;

    pub const DNF1: u32 = 0x004a_32a8;

    pub const DESYNC: u32 = 0x004a_32b0;

    pub const NAME0: u32 = 0x004a_32b8;

    pub const QUIT0: u32 = 0x004a_32c0;

    pub const CHEAT0: u32 = 0x004a_32c8;

    pub const DISC0: u32 = 0x004a_32d0;

    pub const SCORE0: u32 = 0x004a_32d8;

    pub const POINTS0: u32 = 0x004a_32e0;

    pub const SCORE1: u32 = 0x004a_32e8;

    pub const NAME1: u32 = 0x004a_32f0;

    pub const QUIT1: u32 = 0x004a_32f8;

    pub const CHEAT1: u32 = 0x004a_3300;

    pub const DISC1: u32 = 0x004a_3308;

    pub const POINTS1: u32 = 0x004a_3310;

    pub const PINGRSLT: u32 = 0x0048_0920;

    pub const STALLCNT: u32 = 0x0048_0930;

    pub const CERRSTAT: u32 = 0x0048_0940;

    pub const CERRFLGS: u32 = 0x0048_0950;

    pub const DIDQUIT0: u32 = 0x0048_0960;

    pub const DIDQUIT1: u32 = 0x0048_0970;

    pub const RSLTSLCK: u32 = 0x0048_0980;

    pub const RACETRA0: u32 = 0x0048_0990;

    pub const RACEEVE0: u32 = 0x0048_09a0;

    pub const CHARACTER0: u32 = 0x0048_09b0;

    pub const RACETIM0: u32 = 0x0048_09c0;

    /// First per-rider stat tag for rider 0 (`SPINDEG0`); the rest follow at
    /// +0x10 steps through `PLOSTRE0`, except the `POINTS0` tag.
    pub const STATS0_BASE: u32 = 0x0048_09d0;

    pub const CHARACTER1: u32 = 0x0048_0be0;

    pub const RACETIM1: u32 = 0x0048_0bf0;

    /// First per-rider stat tag for rider 1 (`SPINDEG1`).
    pub const STATS1_BASE: u32 = 0x0048_0c00;

    /// Game-start record fields (`LobbyMan_OnGameStart`).
    pub const NAME: u32 = 0x004a_2f58;

    pub const SELF: u32 = 0x004a_2f60;

    pub const HOST: u32 = 0x004a_2f68;

    pub const OPPO: u32 = 0x004a_2f70;

    pub const P1: u32 = 0x004a_2f88;

    pub const P2: u32 = 0x004a_2f90;

    pub const FROM: u32 = 0x004a_2f98;

    pub const ADDR: u32 = 0x004a_2fa0;

    pub const SEED: u32 = 0x004a_2fa8;

    pub const TYPE: u32 = 0x004a_3358;

    pub const USER: u32 = 0x004a_3360;

    pub const SUBJ: u32 = 0x004a_3368;

    pub const BODY: u32 = 0x004a_3370;

    pub const SECS: u32 = 0x004a_3398;

    pub const S: u32 = 0x004a_31f8;

    pub const SSXID: u32 = 0x004a_33a8;

    pub const LOCID: u32 = 0x004a_33b0;

    pub const SZ1: u32 = 0x004a_33b8;

    pub const SZ2: u32 = 0x004a_33c0;

    pub const SZ3: u32 = 0x004a_33c8;
}

/// Size of the report record built on the stack.
pub(crate) const REPORT_BUF_SIZE: u32 = 0x800;

/// `EA_MemAllocNamed` name string for the queued lobby message.
pub(crate) const NET_EVENT_TAG: u32 = 0x0048_0488;

/// Vtable stored in the queued lobby message.
pub(crate) const NET_EVENT_VTABLE: u32 = 0x0048_12b0;

/// The `'rank'` request kind passed to `LobbyMan_SendRequest`.
pub(crate) const REQ_RANK: u32 = 0x7261_6e6b;

/// `lw reg, GAME_COMM_GP(gp)`: the report reloads the game-comm pointer
/// before each of its field reads, into the register the compiled code uses.
pub(crate) fn load_game_comm(c: &mut Cpu, reg: usize) {
    c.g[reg][0] = c.lw(gp_8(c, GAME_COMM_GP));
}

/// `TagFieldSetNumber(sp, 0x800, tag, a3)`: the caller sets `a3` itself
/// (a stats load, a stack spill, or `v0` after `__fixunssfsi`).
pub(crate) fn set_number(c: &mut Cpu, tag_addr: u32, ret_addr: u32) -> crate::call::Flow {
    c.g[A0][0] = c.g[SP][0];
    c.g[A1][0] = REPORT_BUF_SIZE as u64;
    c.g[A2][0] = sx(tag_addr);
    callee::TAG_FIELD_SET_NUMBER.call(c, ret_addr)
}

/// Return addresses of one rider's stat-block calls, in call order.
pub(crate) struct RiderRets {
    ints: [u32; 14],
    float_fix: [u32; 10],
    float_num: [u32; 10],
    tail: [u32; 10],
}

pub(crate) const RIDER_STATS_INT_OFFS: [u32; 14] = [
    0x00, 0x04, 0x08, 0x10, 0x14, 0x18, 0x24, 0x28, 0x2c, 0x30, 0x34, 0x38, 0x3c, 0x40,
];

pub(crate) const RIDER_STATS_FLOAT_OFFS: [u32; 10] =
    [0x44, 0x48, 0x4c, 0x50, 0x54, 0x58, 0x60, 0x64, 0x68, 0x6c];

pub(crate) const RIDER_STATS_TAIL_OFFS: [u32; 10] =
    [0x70, 0x74, 0x78, 0x7c, 0x80, 0x84, 0x90, 0x9c, 0xa4, 0xa8];

/// One rider's stat block: 14 int fields, 10 float fields converted with
/// `__fixunssfsi`, then 10 more int fields (the `+0x9c` field takes
/// `points_tag` instead of the sequential tag). The two generated blocks
/// have this exact shape apart from the stats register, the tag base and
/// the return addresses, which are all parameters.
pub(crate) fn report_rider_stats(
    c: &mut Cpu,
    stats_reg: usize,
    base_tag: u32,
    points_tag: u32,
    rets: &RiderRets,
) -> crate::call::Flow {
    for (i, &off) in RIDER_STATS_INT_OFFS.iter().enumerate() {
        c.g[A3][0] = c.lw((c.g[stats_reg][0] as u32).wrapping_add(off));
        set_number(c, base_tag.wrapping_add(0x10 * i as u32), rets.ints[i])?;
    }
    for (i, &off) in RIDER_STATS_FLOAT_OFFS.iter().enumerate() {
        let tag_addr = base_tag.wrapping_add(0x10 * (14 + i) as u32);
        c.lwc1(12, (c.g[stats_reg][0] as u32).wrapping_add(off));
        c.g[S0][0] = sx(tag_addr);
        call_ptr(c, callee::FLOAT_TO_UINT, rets.float_fix[i])?;
        c.g[A3][0] = c.g[V0][0];
        set_number(c, tag_addr, rets.float_num[i])?;
    }
    for (i, &off) in RIDER_STATS_TAIL_OFFS.iter().enumerate() {
        let tag_addr = if i == 7 {
            points_tag
        } else if i < 7 {
            base_tag.wrapping_add(0x10 * (24 + i) as u32)
        } else {
            base_tag.wrapping_add(0x10 * (23 + i) as u32)
        };
        c.g[A3][0] = c.lw((c.g[stats_reg][0] as u32).wrapping_add(off));
        set_number(c, tag_addr, rets.tail[i])?;
    }
    Ok(())
}

pub(crate) const RIDER0_RETS: RiderRets = RiderRets {
    ints: [
        0x0026_0378,
        0x0026_0390,
        0x0026_03a8,
        0x0026_03c0,
        0x0026_03d8,
        0x0026_03f0,
        0x0026_0408,
        0x0026_0420,
        0x0026_0438,
        0x0026_0450,
        0x0026_0468,
        0x0026_0480,
        0x0026_0498,
        0x0026_04b0,
    ],
    float_fix: [
        0x0026_04c0,
        0x0026_04e4,
        0x0026_0508,
        0x0026_052c,
        0x0026_0550,
        0x0026_0574,
        0x0026_0598,
        0x0026_05bc,
        0x0026_05e0,
        0x0026_0604,
    ],
    float_num: [
        0x0026_04d4,
        0x0026_04f8,
        0x0026_051c,
        0x0026_0540,
        0x0026_0564,
        0x0026_0588,
        0x0026_05ac,
        0x0026_05d0,
        0x0026_05f4,
        0x0026_0618,
    ],
    tail: [
        0x0026_0630,
        0x0026_0648,
        0x0026_0660,
        0x0026_0678,
        0x0026_0690,
        0x0026_06a8,
        0x0026_06c0,
        0x0026_06d8,
        0x0026_06f0,
        0x0026_0708,
    ],
};

/// `void LobbyMan_SendRaceReport(LobbyMan* self, int auth, int player0, int
/// player1, void* stats0, void* stats1)` (0x25fd50): build the post-race
/// "rank" report record (WHEN/REPT/AUTH, race flags, both riders' stat
/// tags) in a 0x800-byte stack buffer, send it with `LobbyMan_SendRequest`,
/// and queue the NetEvent message on the lobby list. Returns at once when
/// `*self == 0`.
pub fn lobby_man_send_race_report(c: &mut Cpu) {
    guest(c, |c| {
        {
            c.cycles += 19;
            let frame = Frame::open(c, 0x900);
            frame.save(c, S0, 0x8f0);
            frame.save(c, S1, 0x8e0);
            c.g[S0][0] = c.g[A2][0];
            frame.save(c, S3, 0x8c0);
            c.g[S1][0] = c.g[A3][0];
            frame.save(c, S5, 0x8a0);
            c.g[S3][0] = c.g[T1][0];
            frame.save(c, S2, 0x8d0);
            frame.save(c, S4, 0x8b0);
            frame.save(c, S6, 0x890);
            frame.save(c, S7, 0x880);
            frame.save(c, FP, 0x870);
            frame.save_ra(c, 0x860);
            c.sw(frame.at(c, 0x820), c.g[A0][0]);
            c.sw(frame.at(c, 0x824), c.g[A1][0]);
            c.g[V0][0] = c.lw(c.g[A0][0] as u32);
            let no_report = c.g[V0][0] == 0;
            c.g[S5][0] = c.g[T0][0];
            if !no_report {
                {
                    c.cycles += 18;
                    call_ptr(c, callee::BE_LIBRARY_GET_INSTANCE, 0x0025_fda4)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0;
                    call_ptr(c, callee::BE_LIBRARY_GET_INTERFACE, 0x0025_fdb0)?;
                    c.sw(frame.at(c, 0x828), c.g[V0][0]);
                    c.g[A1][0] = 0x7;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, callee::BE_LIBRARY_GET_INTERFACE, 0x0025_fdc4)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[T4][0] = 0;
                    load_game_comm(c, A0);
                    c.g[T3][0] = 0;
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc0));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x18));
                    let no_flags = c.g[V0][0] == 0;
                    c.sw(frame.at(c, 0x82c), c.g[V1][0]);
                    if !no_flags {
                        c.cycles += 3;
                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x9c));
                        if c.g[V0][0] != 0 {
                            c.g[T3][0] = 0x1;
                        } else {
                            c.cycles += 1;
                            c.g[T4][0] = 0x1;
                        }
                    }
                }
                {
                    let swapped;
                    {
                        c.cycles += 13;
                        load_game_comm(c, V0);
                        c.g[V1][0] = 0x530000;
                        c.g[A0][0] = 0x1;
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4b30));
                        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa0));
                        c.g[T0][0] = c.g[V0][0];
                        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa4));
                        c.g[T2][0] = c.g[A0][0];
                        c.g[T1][0] = c.g[A0][0];
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                        if c.g[A1][0] != 0 {
                            c.g[T2][0] = 0;
                        }
                        swapped = c.g[V0][0] == 0;
                        if c.g[A2][0] != 0 {
                            c.g[T1][0] = 0;
                        }
                        if !swapped {
                            // Player order from the 0x534b30 table: rider 0
                            // is finish0/stats0 (report+0x90 name).
                            c.cycles += 4;
                            c.sw(frame.at(c, 0x830), c.g[S0][0]);
                            c.g[V0][0] = c.lw(frame.at(c, 0x820));
                            c.g[S2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x90));
                            if c.g[T1][0] == 0 {
                                c.cycles += 1;
                                c.sw(frame.at(c, 0x834), 0);
                            } else {
                                c.cycles += 3;
                                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x38));
                                let zero = c.g[V1][0] == 0;
                                c.g[A3][0] = 0;
                                if !zero {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x34));
                                    c.g[A3][0] =
                                        sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                                }
                                c.cycles += 2;
                                c.sw(frame.at(c, 0x834), c.g[A3][0]);
                            }
                            c.cycles += 2;
                            if c.g[T4][0] == 0 {
                                c.sw(frame.at(c, 0x838), 0);
                            } else {
                                c.cycles += 3;
                                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x38));
                                let zero = c.g[V1][0] == 0;
                                c.g[A3][0] = 0;
                                if !zero {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x34));
                                    c.g[A3][0] =
                                        sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                                }
                                c.cycles += 1;
                                c.sw(frame.at(c, 0x838), c.g[A3][0]);
                            }
                            c.cycles += 15;
                            c.g[V0][0] = 0x1;
                            c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                            c.g[FP][0] = c.g[V0][0];
                            c.g[S7][0] = c.g[V0][0];
                            c.g[V0][0] = 0x530000;
                            c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xa0));
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4b30));
                            if c.g[V1][0] == 0 {
                                c.g[S7][0] = 0;
                            }
                            c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x32c));
                            if c.g[A0][0] == 0 {
                                c.g[FP][0] = 0;
                            }
                            c.g[S4][0] = c.g[S5][0];
                            c.sw(frame.at(c, 0x840), c.g[A1][0]);
                            c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x24));
                            c.sw(frame.at(c, 0x83c), c.g[V1][0]);
                            if c.g[T2][0] == 0 {
                                c.cycles += 1;
                                c.sw(frame.at(c, 0x844), 0);
                            } else {
                                c.cycles += 3;
                                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x3c));
                                let zero = c.g[V1][0] == 0;
                                c.g[A3][0] = 0;
                                if !zero {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x34));
                                    c.g[A3][0] =
                                        sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                                }
                                c.cycles += 2;
                                c.sw(frame.at(c, 0x844), c.g[A3][0]);
                            }
                            c.cycles += 2;
                            if c.g[T3][0] == 0 {
                                c.sw(frame.at(c, 0x848), 0);
                            } else {
                                c.cycles += 3;
                                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x3c));
                                let zero = c.g[V1][0] == 0;
                                c.g[A3][0] = 0;
                                if !zero {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x34));
                                    c.g[A3][0] =
                                        sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                                }
                                c.cycles += 1;
                                c.sw(frame.at(c, 0x848), c.g[A3][0]);
                            }
                            c.cycles += 9;
                            c.g[V0][0] = 0x1;
                            load_game_comm(c, V1);
                            c.g[S6][0] = c.g[V0][0];
                            c.g[S0][0] = c.g[V0][0];
                            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa4));
                            c.g[S5][0] = c.g[S3][0];
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                            c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                        }
                    }
                    if swapped {
                        // Player order swapped: rider 0 is finish1/stats1
                        // (report+0x94 name).
                        c.cycles += 4;
                        c.sw(frame.at(c, 0x830), c.g[S1][0]);
                        c.g[A0][0] = c.lw(frame.at(c, 0x820));
                        c.g[S2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x94));
                        if c.g[T2][0] == 0 {
                            c.cycles += 1;
                            c.sw(frame.at(c, 0x834), 0);
                        } else {
                            c.cycles += 3;
                            c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x3c));
                            let zero = c.g[V1][0] == 0;
                            c.g[A3][0] = 0;
                            if !zero {
                                c.cycles += 2;
                                c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x34));
                                c.g[A3][0] =
                                    sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                            }
                            c.cycles += 2;
                            c.sw(frame.at(c, 0x834), c.g[A3][0]);
                        }
                        c.cycles += 2;
                        if c.g[T3][0] == 0 {
                            c.sw(frame.at(c, 0x838), 0);
                        } else {
                            c.cycles += 3;
                            c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x3c));
                            let zero = c.g[V1][0] == 0;
                            c.g[A3][0] = 0;
                            if !zero {
                                c.cycles += 2;
                                c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x34));
                                c.g[A3][0] =
                                    sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                            }
                            c.cycles += 1;
                            c.sw(frame.at(c, 0x838), c.g[A3][0]);
                        }
                        c.cycles += 16;
                        c.g[V0][0] = 0x1;
                        c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x14));
                        c.g[FP][0] = c.g[V0][0];
                        c.g[S7][0] = c.g[V0][0];
                        c.g[V0][0] = 0x530000;
                        c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xa4));
                        c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4b30));
                        if c.g[V1][0] == 0 {
                            c.g[S7][0] = 0;
                        }
                        c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x328));
                        if c.g[A0][0] == 0 {
                            c.g[FP][0] = 0;
                        }
                        c.g[S4][0] = c.g[S3][0];
                        c.g[S1][0] = c.g[S0][0];
                        c.sw(frame.at(c, 0x840), c.g[A1][0]);
                        c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x28));
                        c.sw(frame.at(c, 0x83c), c.g[V1][0]);
                        if c.g[T1][0] == 0 {
                            c.cycles += 1;
                            c.sw(frame.at(c, 0x844), 0);
                        } else {
                            c.cycles += 3;
                            c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x38));
                            let zero = c.g[V1][0] == 0;
                            c.g[A3][0] = 0;
                            if !zero {
                                c.cycles += 2;
                                c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x34));
                                c.g[A3][0] =
                                    sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                            }
                            c.cycles += 2;
                            c.sw(frame.at(c, 0x844), c.g[A3][0]);
                        }
                        c.cycles += 2;
                        if c.g[T4][0] == 0 {
                            c.sw(frame.at(c, 0x848), 0);
                        } else {
                            c.cycles += 3;
                            c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x38));
                            let zero = c.g[V1][0] == 0;
                            c.g[A3][0] = 0;
                            if !zero {
                                c.cycles += 2;
                                c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x34));
                                c.g[A3][0] =
                                    sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                            }
                            c.cycles += 1;
                            c.sw(frame.at(c, 0x848), c.g[A3][0]);
                        }
                        c.cycles += 7;
                        c.g[V0][0] = 0x1;
                        load_game_comm(c, V1);
                        c.g[S6][0] = c.g[V0][0];
                        c.g[S0][0] = c.g[V0][0];
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa0));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                        c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
                    }
                }
                {
                    c.cycles += 20;
                    if c.g[A0][0] == 0 {
                        c.g[S6][0] = 0;
                    }
                    if c.g[V0][0] == 0 {
                        c.g[S0][0] = 0;
                    }
                    c.sw(frame.at(c, 0x84c), c.g[V1][0]);
                    c.g[A0][0] = c.lw(frame.at(c, 0x820));
                    c.g[A3][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = REPORT_BUF_SIZE as u64;
                    c.g[A2][0] = sx(tag::WHEN);
                    c.sb(sp(c), 0);
                    callee::TAG_FIELD_SET_DATE.call(c, 0x0026_0030)?;
                    c.g[A3][0] = c.g[S2][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = REPORT_BUF_SIZE as u64;
                    c.g[A2][0] = sx(tag::REPT);
                    call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0026_0048)?;
                    c.g[V0][0] = c.lw(frame.at(c, 0x824));
                    let has_auth = c.g[V0][0] != 0;
                    c.g[V1][0] = c.lw(frame.at(c, 0x820));
                    if has_auth {
                        c.cycles += 6;
                        c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x9c));
                        c.g[A0][0] = c.g[SP][0];
                        c.g[A1][0] = REPORT_BUF_SIZE as u64;
                        c.g[A2][0] = sx(tag::AUTH);
                        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0026_006c)?;
                    }
                }
                // One 115-cycle charge covers the next 15 calls.
                c.cycles += 115;
                load_game_comm(c, V0);
                c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x30));
                c.g[V0][0] = c.lw(frame.at(c, 0x830));
                c.g[S1][0] = sx((c.g[S1][0] as u32) << 2);
                c.g[S3][0] = 0x1;
                c.g[S2][0] = sx((c.g[V0][0] as u32) << 2);
                set_number(c, tag::COMMERR, 0x0026_0098)?;
                c.sw(frame.at(c, 0x850), c.g[S2][0]);
                load_game_comm(c, V0);
                c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                set_number(c, tag::SCOMERR, 0x0026_00b8)?;
                c.sw(frame.at(c, 0x854), c.g[S1][0]);
                load_game_comm(c, V0);
                c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x9c));
                set_number(c, tag::PINGRSLT, 0x0026_00d8)?;
                load_game_comm(c, V1);
                c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xb4));
                set_number(c, tag::STALLCNT, 0x0026_00f4)?;
                load_game_comm(c, V1);
                c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                set_number(c, tag::CERRSTAT, 0x0026_0110)?;
                load_game_comm(c, V1);
                c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x20));
                set_number(c, tag::CERRFLGS, 0x0026_012c)?;
                c.g[A3][0] = c.g[S7][0];
                set_number(c, tag::DIDQUIT0, 0x0026_0144)?;
                c.g[A3][0] = c.g[S0][0];
                set_number(c, tag::DIDQUIT1, 0x0026_015c)?;
                c.g[A3][0] = c.g[FP][0];
                set_number(c, tag::FINISH0, 0x0026_0174)?;
                c.g[A3][0] = c.g[S6][0];
                set_number(c, tag::FINISH1, 0x0026_018c)?;
                c.g[S0][0] = 0x530000;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x66a8));
                c.g[A3][0] = 0;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[S0][0] as u32));
                c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                if c.g[V0][0] != 0 {
                    c.g[A3][0] = c.g[S3][0];
                }
                set_number(c, tag::DNF0, 0x0026_01b8)?;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                c.g[A3][0] = 0;
                if c.g[V0][0] != 0 {
                    c.g[A3][0] = c.g[S3][0];
                }
                set_number(c, tag::DNF1, 0x0026_01dc)?;
                c.g[A0][0] = c.lw(frame.at(c, 0x82c));
                c.g[A3][0] = 0;
                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x9c));
                if c.g[V1][0] != 0 {
                    c.g[A3][0] = c.g[S3][0];
                }
                set_number(c, tag::RSLTSLCK, 0x0026_0200)?;
                c.g[A0][0] = c.lw(frame.at(c, 0x828));
                callee::BE_NEW_RACE_INT_GET_TRACK.call(c, 0x0026_0208)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A3][0] = c.g[S0][0];
                set_number(c, tag::RACETRA0, 0x0026_0224)?;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0xe));
                c.g[V0][0] = 0x530000;
                c.g[S0][0] = (c.g[S0][0] < 0x3) as u64;
                c.g[S1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x5c12));
                if c.g[S0][0] != 0 {
                    c.cycles += 3;
                    c.g[V0][0] = 0x4;
                    let not_four = c.g[S1][0] != c.g[V0][0];
                    c.g[S1][0] = 0x1;
                    if !not_four {
                        c.cycles += 1;
                        c.g[S1][0] = 0;
                    }
                }
                // Rider 0 header.
                c.cycles += 48;
                c.g[A3][0] = c.g[S1][0];
                set_number(c, tag::RACEEVE0, 0x0026_0260)?;
                load_game_comm(c, V1);
                c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                set_number(c, tag::DESYNC, 0x0026_027c)?;
                c.g[V0][0] = c.lw(frame.at(c, 0x820));
                c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x90));
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = REPORT_BUF_SIZE as u64;
                c.g[A2][0] = sx(tag::NAME0);
                call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0026_0298)?;
                c.g[A3][0] = c.lw(frame.at(c, 0x834));
                set_number(c, tag::QUIT0, 0x0026_02b0)?;
                c.g[A3][0] = c.lw(frame.at(c, 0x83c));
                set_number(c, tag::CHEAT0, 0x0026_02c8)?;
                c.g[A3][0] = c.lw(frame.at(c, 0x838));
                set_number(c, tag::DISC0, 0x0026_02e0)?;
                c.g[A0][0] = 0x530000;
                c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4b30));
                c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x328));
                set_number(c, tag::CHARACTER0, 0x0026_0300)?;
                c.g[V1][0] = 0x530000;
                if c.g[S1][0] != 0 {
                    c.cycles += 11;
                    c.g[A0][0] = c.lw(frame.at(c, 0x850));
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6640));
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                    c.g[S2][0] = c.g[V1][0];
                    set_number(c, tag::SCORE0, 0x0026_0360)?;
                } else {
                    c.cycles += 12;
                    c.g[A0][0] = c.lw(frame.at(c, 0x850));
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6640));
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                    c.g[S2][0] = c.g[V1][0];
                    set_number(c, tag::RACETIM0, 0x0026_0330)?;
                }
                // Rider 0 stats, then rider 1's character.
                c.cycles += 241;
                report_rider_stats(c, S4, tag::STATS0_BASE, tag::POINTS0, &RIDER0_RETS)?;
                c.g[A3][0] = c.lw(frame.at(c, 0x840));
                set_number(c, tag::CHARACTER1, 0x0026_0720)?;
                c.g[A0][0] = c.lw(frame.at(c, 0x854));
                if c.g[S1][0] == 0 {
                    c.cycles += 11;
                    c.g[V1][0] = c.lw(frame.at(c, 0x854));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6640));
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                    set_number(c, tag::RACETIM1, 0x0026_074c)?;
                    c.g[V0][0] = c.lw(frame.at(c, 0x820));
                } else {
                    c.cycles += 9;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6640));
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                    set_number(c, tag::SCORE1, 0x0026_0774)?;
                    c.g[V0][0] = c.lw(frame.at(c, 0x820));
                }
                // Rider 1 header and stats, then send and queue the message.
                {
                    c.cycles += 294;
                    c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x94));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = REPORT_BUF_SIZE as u64;
                    c.g[A2][0] = sx(tag::NAME1);
                    c.g[S1][0] = 0x100;
                    call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0026_0794)?;
                    c.g[A3][0] = c.lw(frame.at(c, 0x844));
                    set_number(c, tag::QUIT1, 0x0026_07ac)?;
                    c.g[A3][0] = c.lw(frame.at(c, 0x84c));
                    set_number(c, tag::CHEAT1, 0x0026_07c4)?;
                    c.g[A3][0] = c.lw(frame.at(c, 0x848));
                    set_number(c, tag::DISC1, 0x0026_07dc)?;
                    report_rider_stats(c, S5, tag::STATS1_BASE, tag::POINTS1, &RIDER1_RETS)?;
                    c.g[V1][0] = c.lw(frame.at(c, 0x820));
                    c.g[T0][0] = 0x270000;
                    c.g[AT][0] = 0x41a00000;
                    c.mtc1(1, 12);
                    c.g[A2][0] = REQ_RANK as u64;
                    c.g[A1][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A3][0] = c.g[SP][0];
                    c.g[A0][0] = c.g[V1][0];
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7110));
                    callee::LOBBY_MAN_SEND_REQUEST.call(c, 0x0026_0bb0)?;
                    c.g[A1][0] = sx(NET_EVENT_TAG);
                    c.g[A0][0] = 0x8;
                    c.g[A2][0] = 0x20000000;
                    c.g[A3][0] = 0;
                    callee::EA_MEM_ALLOC_NAMED.call(c, 0x0026_0bc8)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.lw(frame.at(c, 0x820));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xf0));
                    c.g[V0][0] = sx(NET_EVENT_VTABLE);
                    c.sw(c.g[S0][0] as u32, c.g[S1][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.sw(frame.at(c, 0x810), c.g[V1][0]);
                    c.g[A1][0] = RODATA_PAGE;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
                    c.g[A0][0] = 0xc;
                    c.g[A2][0] = 0x20000000;
                    c.g[A3][0] = 0;
                    callee::EA_MEM_ALLOC_NAMED.call(c, 0x0026_0c00)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
                    if c.g[V0][0] != 0 {
                        c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[S0][0]);
                    }
                }
                c.cycles += 9;
                c.g[V0][0] = c.lw(frame.at(c, 0x810));
                c.sw(c.g[A1][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                c.sw(c.g[A0][0] as u32, c.g[A1][0]);
                c.g[V0][0] = c.lw(frame.at(c, 0x810));
                c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A1][0]);
                c.sw(frame.at(c, 0x800), c.g[A1][0]);
            }
        }
        c.cycles += 12;
        let frame = Frame { size: 0x900 };
        frame.restore(c, S0, 0x8f0);
        frame.restore(c, S1, 0x8e0);
        frame.restore(c, S2, 0x8d0);
        frame.restore(c, S3, 0x8c0);
        frame.restore(c, S4, 0x8b0);
        frame.restore(c, S5, 0x8a0);
        frame.restore(c, S6, 0x890);
        frame.restore(c, S7, 0x880);
        frame.restore(c, FP, 0x870);
        frame.restore_ra(c, 0x860);
        frame.close(c);
        Ok(())
    });
}

pub(crate) const RIDER1_RETS: RiderRets = RiderRets {
    ints: [
        0x0026_07f4,
        0x0026_080c,
        0x0026_0824,
        0x0026_083c,
        0x0026_0854,
        0x0026_086c,
        0x0026_0884,
        0x0026_089c,
        0x0026_08b4,
        0x0026_08cc,
        0x0026_08e4,
        0x0026_08fc,
        0x0026_0914,
        0x0026_092c,
    ],
    float_fix: [
        0x0026_093c,
        0x0026_0960,
        0x0026_0984,
        0x0026_09a8,
        0x0026_09cc,
        0x0026_09f0,
        0x0026_0a14,
        0x0026_0a38,
        0x0026_0a5c,
        0x0026_0a80,
    ],
    float_num: [
        0x0026_0950,
        0x0026_0974,
        0x0026_0998,
        0x0026_09bc,
        0x0026_09e0,
        0x0026_0a04,
        0x0026_0a28,
        0x0026_0a4c,
        0x0026_0a70,
        0x0026_0a94,
    ],
    tail: [
        0x0026_0aac,
        0x0026_0ac4,
        0x0026_0adc,
        0x0026_0af4,
        0x0026_0b0c,
        0x0026_0b24,
        0x0026_0b3c,
        0x0026_0b54,
        0x0026_0b6c,
        0x0026_0b84,
    ],
};

// ---------------------------------------------------------------------------
// NetEvent10D_Clone.

// ---------------------------------------------------------------------------
// LobbyMan_ListClear.

// ---------------------------------------------------------------------------
// cVoipMan_DebugPrintfStub.

// ---------------------------------------------------------------------------
// cUsbKeyboard_dtor.

// ---------------------------------------------------------------------------
// cSetupMan_SendQuit.

/// The `"StlBlock"` allocation name.
pub(crate) const STL_BLOCK_TAG: u32 = 0x0048_04a8;

// ---------------------------------------------------------------------------
// BuddyMan vector inserts.

// ---------------------------------------------------------------------------
// cSharedLoginMan_McMapError: match-pc dispatcher (value jump tables at
// 0x480fe0/0x481020/0x481040/0x481060, event heads listed in the doc).

// ---------------------------------------------------------------------------
// cSharedLoginMan_McPoll.

/// The `cPS2MemCard` object.
pub(crate) const MC_CARD_GP: i32 = 0x2e8;

/// The word McPoll stores as its result for table arms 0x2664e8..0x2664f8.
#[cfg(test)]
pub(crate) const MC_SAVED_RESULT_GP: i32 = 0x850;

// ---------------------------------------------------------------------------
// cSharedLoginMan_Update.

/// `cSharedLoginMan_Update`'s busy check: ask the card object (vtable slot
/// 0x58, `this` adjusted by the slot's delta) and leave its answer in `v0`.
fn card_busy(c: &mut Cpu, ret: u32) -> crate::call::Flow {
    c.cycles += 8;
    c.g[A1][0] = c.lw(gp_8(c, MC_CARD_GP));
    c.g[V1][0] = c.lw(c.g[A1][0] as u32);
    let m = VSlot::read(c, c.g[V1][0], 0x58);
    c.g[A0][0] = m.delta;
    c.g[V0][0] = m.func;
    c.g[A0][0] = m.this(c.g[A1][0]);
    call_ptr(c, m.func as u32, ret)
}

/// `void cSharedLoginMan_Update(cSharedLoginMan* self)` (0x265a68): advance
/// the shared-login state machine: call the card object's vtable slot 0x18,
/// then for states below 0x17 dispatch through the table at 0x480f40: the
/// Do* stages (load, update, create, delete, finish) run when the card is
/// not busy (slot 0x58), the poll stage stores `SLogin_Poll`'s result at
/// `+4` and steps the state, and the last stages pick the next state from
/// the card's answer and `gp+0x850`. No loops. Entries other than the
/// start go to the generated `__entries` twin (override stub).
pub fn c_shared_login_man_update(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x30);
        c.cycles += 14;
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_add(0x2e8)).lw(c);
        c.g[S0][0] = c.g[A0][0];
        c.g[V0][0] = Addr(c.g[A1][0] as u32).lw(c);
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x18)).lh(c);
        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x1c)).lw(c);
        let tgt = c.g[V1][0] as u32;
        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, tgt, 0x0026_5a90)?;
        c.g[V1][0] = Addr(c.g[S0][0] as u32).lw(c);
        c.g[V0][0] = (c.g[V1][0] < 0x17) as u64;
        let out_of_range = c.g[V0][0] == 0;
        Addr(frame.at(c, 0)).sw(c, 0);
        // How the chosen arm leaves: restore s0 here, store the new state
        // first, or the arm already restored s0 itself.
        #[derive(Clone, Copy, PartialEq)]
        enum After {
            RestoreExit,
            StoreExit,
            FullExit,
        }
        let mut after = After::RestoreExit;
        if !out_of_range {
            // The jump-table lookup (table at 0x480f40, indexed by state).
            c.cycles += 7;
            c.g[V0][0] = 0x48_0000;
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xf40));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[A0][0] = Addr(c.g[V1][0] as u32).lw(c);
            let t = c.g[A0][0] as u32;
            // One Do* arm: ask the manager object (slot +0x58); when it is
            // busy the arm ends, otherwise it runs its Do* stage.
            let do_arm = |c: &mut Cpu, stage: Callee, vret: u32, dret: u32| -> crate::call::Flow {
                card_busy(c, vret)?;
                if c.g[V0][0] != 0 {
                    frame.restore(c, S0, 0x20);
                    return Ok(());
                }
                c.cycles += 4;
                c.g[A0][0] = c.g[S0][0];
                stage.call(c, dret)?;
                frame.restore(c, S0, 0x20);
                Ok(())
            };
            after = match t {
                0x0026_5abc => {
                    do_arm(
                        c,
                        callee::SHARED_LOGIN_MAN_DO_LOAD,
                        0x0026_5ad4,
                        0x0026_5ae4,
                    )?;
                    After::FullExit
                }
                0x0026_5aec => {
                    do_arm(
                        c,
                        callee::SHARED_LOGIN_MAN_DO_UPDATE,
                        0x0026_5b04,
                        0x0026_5b14,
                    )?;
                    After::FullExit
                }
                0x0026_5b1c => {
                    do_arm(
                        c,
                        callee::SHARED_LOGIN_MAN_DO_CREATE,
                        0x0026_5b34,
                        0x0026_5b44,
                    )?;
                    After::FullExit
                }
                0x0026_5b4c => {
                    do_arm(
                        c,
                        callee::SHARED_LOGIN_MAN_DO_DELETE,
                        0x0026_5b64,
                        0x0026_5b74,
                    )?;
                    After::FullExit
                }
                0x0026_5b7c => {
                    do_arm(
                        c,
                        callee::SHARED_LOGIN_MAN_DO_FINISH,
                        0x0026_5b94,
                        0x0026_5ba4,
                    )?;
                    After::FullExit
                }
                0x0026_5bac => {
                    // Poll the async stage and store its result at self+4:
                    // non-zero steps the state by 2; zero with status 2 steps
                    // it by 1; zero with any other status leaves it.
                    c.cycles += 4;
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, callee::SLOGIN_POLL, 0x0026_5bb4)?;
                    let nz = c.g[V0][0] != 0;
                    Addr((c.g[S0][0] as u32).wrapping_add(0x4)).sw(c, c.g[V0][0]);
                    if nz {
                        c.cycles += 3;
                        c.g[V0][0] = Addr(c.g[S0][0] as u32).lw(c);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2));
                        After::StoreExit
                    } else {
                        c.cycles += 4;
                        c.g[V1][0] = Addr(frame.at(c, 0)).lw(c);
                        c.g[V0][0] = 0x2;
                        if c.g[V1][0] != c.g[V0][0] {
                            frame.restore(c, S0, 0x20);
                            After::FullExit
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = Addr(c.g[S0][0] as u32).lw(c);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                            After::StoreExit
                        }
                    }
                }
                0x0026_5be4 => {
                    card_busy(c, 0x0026_5bfc)?;
                    let nz = c.g[V0][0] != 0;
                    frame.restore(c, S0, 0x20);
                    if nz {
                        After::FullExit
                    } else {
                        c.cycles += 9;
                        c.g[A2][0] = Addr((c.g[GP][0] as u32).wrapping_add(0x2e8)).lw(c);
                        c.g[A1][0] = 0;
                        c.g[V0][0] = Addr(c.g[A2][0] as u32).lw(c);
                        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x28)).lh(c);
                        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x2c)).lw(c);
                        let tgt2 = c.g[V1][0] as u32;
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, tgt2, 0x0026_5c20)?;
                        frame.restore(c, S0, 0x20);
                        After::FullExit
                    }
                }
                0x0026_5c28 => {
                    card_busy(c, 0x0026_5c40)?;
                    if c.g[V0][0] != 0 {
                        frame.restore(c, S0, 0x20);
                        After::FullExit
                    } else {
                        c.cycles += 8;
                        c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_add(0x2e8)).lw(c);
                        c.g[V0][0] = Addr(c.g[A1][0] as u32).lw(c);
                        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x40)).lh(c);
                        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x44)).lw(c);
                        let tgt2 = c.g[V1][0] as u32;
                        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, tgt2, 0x0026_5c60)?;
                        c.g[V0][0] = 0x14;
                        After::StoreExit
                    }
                }
                0x0026_5c68 => {
                    card_busy(c, 0x0026_5c80)?;
                    if c.g[V0][0] != 0 {
                        frame.restore(c, S0, 0x20);
                        After::FullExit
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(0x850)).lw(c);
                        let nz = c.g[V0][0] != 0;
                        c.g[V0][0] = 0x16;
                        if !nz {
                            c.cycles += 1;
                            c.g[V0][0] = 0x15;
                        }
                        After::StoreExit
                    }
                }
                0x0026_5c9c => After::RestoreExit,
                _ => {
                    c.jump_out(t, 0x0026_5a68, 0x0026_5cac);
                    return Ok(());
                }
            };
        }
        if after == After::StoreExit {
            c.cycles += 1;
            Addr(c.g[S0][0] as u32).sw(c, c.g[V0][0]);
        }
        if after != After::FullExit {
            c.cycles += 1;
            frame.restore(c, S0, 0x20);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// Where a `cSetupMan_Update` stage goes next (the compiled code's shared
/// blocks; single-entry ones are inlined into their stage).
#[derive(Clone, Copy)]
enum UpdateStage {
    /// Receive and flush; states 5 and 10 run the handshake.
    Start,
    /// States 5 and 10: with the stats flag set, or in state 10, check the
    /// host flag; in state 5 with the stats flag clear (either role) go to
    /// state 7 and post a 0xf6 lobby message.
    Handshake,
    /// The host (flag set) goes to state 12 and sends packet 0xf.
    HostHandshake,
    /// `a0 = self`, then the pop.
    PopSelf,
    /// Pop one queued packet: 0xf completes the handshake (state 0xd; a
    /// client first replies from state 0xc), 0x10 copies the peer's info to
    /// the lobby manager and selects its character; other types by role.
    Pop,
    /// By the host flag and the state: the host before state 7 handles 1, 3
    /// and 5 here.
    ByRole,
    /// The host's type 3 (`cSetupMan_HostRecvConfirm`).
    HostConfirm,
    /// The host from state 7: types 7, 9, 11, 13, 0xf8 and (through
    /// `DropFa`) 0xfa.
    HostLate,
    /// A client before state 7: types 0-5.
    Client,
    /// Type 0xf8 (before state 7, either role).
    DropF8,
    /// Type 0xfa.
    DropFa,
    /// `v0 = 0xb` before the drop.
    DropState,
    /// State 0xb and the challenger drop (host or early copy).
    DropChallenger,
    /// A client from state 7: types 6, 7 and 10.
    ClientLate,
    /// A client from state 7: types 8 and 9.
    ClientLate8,
    /// A client from state 7: types 11-13, 0xf8 and 0xfa.
    ClientLate11,
    /// State 0xb and the challenger drop (the late client copy).
    ClientLateDrop,
}

/// How `cSetupMan_Update` leaves: which saved registers it still reloads.
#[derive(Clone, Copy, PartialEq)]
enum UpdateEnd {
    /// `s0`, `s1`, then the epilogue.
    RestoreS0,
    /// `s1` (s0 already reloaded), then the epilogue.
    RestoreS1,
    /// Both already reloaded.
    Epilogue,
}

/// `void cSetupMan_Update(cSetupMan* self)` (0x2642b8): the setup manager's
/// per-frame update: receive pending packets and flush the send queue, run
/// the handshake of states 5 and 10, then pop one queued packet and handle
/// it by type, role (host flag) and state (before 7 or not). The compiled
/// body is a tree of compare chains with no loops and no event checks; the
/// port walks its shared blocks as [`UpdateStage`]s.
pub fn c_setup_man_update(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x80);
        let mut stage = UpdateStage::Start;
        let end = loop {
            stage = match stage {
                UpdateStage::Start => {
                    c.cycles += 13;
                    frame.save(c, S1, 0x60);
                    frame.save(c, S0, 0x70);
                    frame.save(c, S2, 0x50);
                    frame.save_ra(c, 0x40);
                    c.g[S1][0] = c.g[A0][0];
                    callee::SETUP_MAN_RECEIVE_PACKETS.call(c, 0x0026_42d4)?;
                    c.g[A0][0] = c.g[S1][0];
                    callee::SETUP_MAN_FLUSH_SEND_QUEUE.call(c, 0x0026_42dc)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = 0x5;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0xa;
                    if t {
                        UpdateStage::Handshake
                    } else {
                        c.cycles += 2;
                        if c.g[V1][0] != c.g[V0][0] {
                            c.g[A0][0] = c.g[S1][0];
                            UpdateStage::Pop
                        } else {
                            UpdateStage::Handshake
                        }
                    }
                }
                UpdateStage::Handshake => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(SETUP_STATS_FLAG));
                    if c.g[V0][0] != 0 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(SETUP_HOST_FLAG));
                        UpdateStage::HostHandshake
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = 0xa;
                        let t = c.g[V1][0] != c.g[V0][0];
                        c.g[V0][0] = 0x7;
                        if t {
                            c.cycles += 26;
                            c.g[A1][0] = RODATA_PAGE;
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
                            c.g[S0][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
                            c.g[A0][0] = 0x8;
                            c.g[A2][0] = 0x2000_0000;
                            c.g[A3][0] = 0;
                            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_4364)?;
                            c.g[S2][0] = c.g[V0][0];
                            c.g[V1][0] = 0xf6;
                            c.g[V0][0] = RODATA_PAGE;
                            c.sw(c.g[S2][0] as u32, c.g[V1][0]);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12b0));
                            c.g[A1][0] = RODATA_PAGE;
                            c.sw((c.g[S2][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
                            c.g[A0][0] = 0xc;
                            c.g[A2][0] = 0x2000_0000;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xf0));
                            c.g[A3][0] = 0;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[V0][0]);
                            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_439c)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
                            if c.g[V0][0] != 0 {
                                c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[S2][0]);
                            }
                            c.cycles += 9;
                            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                            c.sw(c.g[A1][0] as u32, c.g[V0][0]);
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                            c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                            c.sw(c.g[A0][0] as u32, c.g[A1][0]);
                            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                            c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A1][0]);
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[A1][0]);
                            UpdateStage::PopSelf
                        } else {
                            c.cycles += 1;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(SETUP_HOST_FLAG));
                            UpdateStage::HostHandshake
                        }
                    }
                }
                UpdateStage::HostHandshake => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0;
                    c.g[V0][0] = 0xc;
                    if t {
                        UpdateStage::PopSelf
                    } else {
                        c.cycles += 11;
                        c.g[V1][0] = 0xf;
                        c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                        c.g[A0][0] = c.g[S1][0];
                        c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                        c.g[A1][0] = c.g[SP][0];
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x4), 0);
                        c.g[A2][0] = 0x14;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0);
                        callee::CSETUP_MAN_SEND_PACKET.call(c, 0x0026_433c)?;
                        c.g[A0][0] = c.g[S1][0];
                        UpdateStage::Pop
                    }
                }
                UpdateStage::PopSelf => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S1][0];
                    UpdateStage::Pop
                }
                UpdateStage::Pop => {
                    c.cycles += 5;
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0x14;
                    callee::SETUP_MAN_POP_PACKET.call(c, 0x0026_43e0)?;
                    let t = c.g[V0][0] == 0;
                    c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                    if t {
                        break UpdateEnd::RestoreS0;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = 0xf;
                        let t = c.g[V1][0] != c.g[V0][0];
                        c.g[V0][0] = 0x10;
                        if t {
                            c.cycles += 2;
                            if c.g[V1][0] != c.g[V0][0] {
                                c.g[V0][0] =
                                    c.lw((c.g[S1][0] as u32).wrapping_add(SETUP_HOST_FLAG));
                                UpdateStage::ByRole
                            } else {
                                c.cycles += 25;
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                c.g[A1][0] = 0x1;
                                c.g[V1][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
                                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x27));
                                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                                c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x2f));
                                c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x28));
                                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                                c.sdl(2, (c.g[V1][0] as u32).wrapping_add(0xd3));
                                c.sdr(2, (c.g[V1][0] as u32).wrapping_add(0xcc));
                                c.sdl(4, (c.g[V1][0] as u32).wrapping_add(0xdb));
                                c.sdr(4, (c.g[V1][0] as u32).wrapping_add(0xd4));
                                c.sw((c.g[V1][0] as u32).wrapping_add(0xdc), c.g[A2][0]);
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                                call_ptr(c, callee::BE_LIBRARY_GET_INTERFACE, 0x0026_447c)?;
                                c.g[A0][0] = c.g[V0][0];
                                c.g[A1][0] = 0;
                                call_ptr(
                                    c,
                                    callee::BE_NEW_PLAYER_INT_GET_CHARACTER_BY_SLOT,
                                    0x0026_4488,
                                )?;
                                c.g[A0][0] = c.g[S1][0];
                                c.g[A1][0] = c.g[V0][0];
                                callee::SETUP_MAN_SELECT_CHARACTER.call(c, 0x0026_4494)?;
                                frame.restore(c, S0, 0x70);
                                break UpdateEnd::RestoreS1;
                            }
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(SETUP_HOST_FLAG));
                            let t = c.g[V0][0] != 0;
                            c.g[V0][0] = 0xd;
                            if !t {
                                c.cycles += 10;
                                c.g[V0][0] = 0xc;
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V1][0]);
                                c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                                c.g[A0][0] = c.g[S1][0];
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x24), 0);
                                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x28), 0);
                                c.g[A2][0] = 0x14;
                                callee::CSETUP_MAN_SEND_PACKET.call(c, 0x0026_4424)?;
                                c.g[V0][0] = 0xd;
                            }
                            c.cycles += 2;
                            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                            break UpdateEnd::RestoreS0;
                        }
                    }
                }
                UpdateStage::ByRole => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    if t {
                        UpdateStage::Client
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[V0][0] as i64) < 7i64) as u64;
                        let t = c.g[V0][0] == 0;
                        c.g[V0][0] = 0x5;
                        if t {
                            UpdateStage::HostLate
                        } else {
                            c.cycles += 2;
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.g[V0][0] = (c.g[V1][0] < 0x6u64) as u64;
                            if t {
                                c.cycles += 4;
                                c.g[A0][0] = c.g[S1][0];
                                callee::SETUP_MAN_HOST_RECV_CANCEL.call(c, 0x0026_450c)?;
                                frame.restore(c, S0, 0x70);
                                break UpdateEnd::RestoreS1;
                            } else {
                                c.cycles += 2;
                                let t = c.g[V0][0] == 0;
                                c.g[V0][0] = 0x1;
                                if t {
                                    UpdateStage::DropF8
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[V1][0] == c.g[V0][0];
                                    c.g[V0][0] = 0x3;
                                    if t {
                                        c.cycles += 6;
                                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                        c.g[A0][0] = c.g[S1][0];
                                        c.g[A2][0] = c.g[SP][0] | 0xc;
                                        callee::SETUP_MAN_HOST_RECV_SELECT.call(c, 0x0026_44e8)?;
                                        frame.restore(c, S0, 0x70);
                                        break UpdateEnd::RestoreS1;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[V1][0] == c.g[V0][0];
                                        frame.restore(c, S0, 0x70);
                                        if t {
                                            UpdateStage::HostConfirm
                                        } else {
                                            c.cycles += 2;
                                            frame.restore(c, S1, 0x60);
                                            break UpdateEnd::Epilogue;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                UpdateStage::HostConfirm => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.g[S1][0];
                    callee::SETUP_MAN_HOST_RECV_CONFIRM.call(c, 0x0026_44fc)?;
                    frame.restore(c, S0, 0x70);
                    break UpdateEnd::RestoreS1;
                }
                UpdateStage::HostLate => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xb;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = (c.g[V1][0] < 0xcu64) as u64;
                    if t {
                        c.cycles += 4;
                        c.g[A0][0] = c.g[S1][0];
                        callee::SETUP_MAN_HOST_RECV_MSG11.call(c, 0x0026_4598)?;
                        frame.restore(c, S0, 0x70);
                        break UpdateEnd::RestoreS1;
                    } else {
                        c.cycles += 2;
                        let t = c.g[V0][0] == 0;
                        c.g[V0][0] = 0x7;
                        if t {
                            c.cycles += 3;
                            c.g[V0][0] = 0xf8;
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.g[V0][0] = (c.g[V1][0] < 0xf9u64) as u64;
                            if t {
                                UpdateStage::DropState
                            } else {
                                c.cycles += 2;
                                let t = c.g[V0][0] == 0;
                                c.g[V0][0] = 0xd;
                                if t {
                                    UpdateStage::DropFa
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[V1][0] == c.g[V0][0];
                                    frame.restore(c, S0, 0x70);
                                    if t {
                                        c.cycles += 4;
                                        c.g[A0][0] = c.g[S1][0];
                                        callee::SETUP_MAN_HOST_RECV_MSG13.call(c, 0x0026_45a8)?;
                                        frame.restore(c, S0, 0x70);
                                        break UpdateEnd::RestoreS1;
                                    } else {
                                        c.cycles += 2;
                                        frame.restore(c, S1, 0x60);
                                        break UpdateEnd::Epilogue;
                                    }
                                }
                            }
                        } else {
                            c.cycles += 2;
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.g[V0][0] = 0x9;
                            if t {
                                c.cycles += 5;
                                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                c.g[A0][0] = c.g[S1][0];
                                callee::SETUP_MAN_HOST_RECV_MSG7.call(c, 0x0026_4570)?;
                                frame.restore(c, S0, 0x70);
                                break UpdateEnd::RestoreS1;
                            } else {
                                c.cycles += 2;
                                let t = c.g[V1][0] == c.g[V0][0];
                                frame.restore(c, S0, 0x70);
                                if t {
                                    c.cycles += 6;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.g[A0][0] = c.g[S1][0];
                                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                    callee::SETUP_MAN_HOST_RECV_MSG9.call(c, 0x0026_4588)?;
                                    frame.restore(c, S0, 0x70);
                                    break UpdateEnd::RestoreS1;
                                } else {
                                    c.cycles += 2;
                                    frame.restore(c, S1, 0x60);
                                    break UpdateEnd::Epilogue;
                                }
                            }
                        }
                    }
                }
                UpdateStage::Client => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 7i64) as u64;
                    let t = c.g[V0][0] == 0;
                    c.g[V0][0] = 0x3;
                    if t {
                        UpdateStage::ClientLate
                    } else {
                        c.cycles += 2;
                        let t = c.g[V1][0] == c.g[V0][0];
                        c.g[V0][0] = (c.g[V1][0] < 0x4u64) as u64;
                        if t {
                            c.cycles += 6;
                            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                            c.g[A0][0] = c.g[S1][0];
                            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                            callee::SETUP_MAN_CLIENT_RECV_MSG3.call(c, 0x0026_4640)?;
                            frame.restore(c, S0, 0x70);
                            break UpdateEnd::RestoreS1;
                        } else {
                            c.cycles += 2;
                            let t = c.g[V0][0] == 0;
                            c.g[V0][0] = 0x1;
                            if t {
                                c.cycles += 3;
                                c.g[V0][0] = 0x5;
                                let t = c.g[V1][0] == c.g[V0][0];
                                c.g[V0][0] = (c.g[V1][0] < 0x5u64) as u64;
                                if t {
                                    c.cycles += 5;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.g[S1][0];
                                    callee::SETUP_MAN_CLIENT_RECV_MSG5.call(c, 0x0026_4654)?;
                                    frame.restore(c, S0, 0x70);
                                    break UpdateEnd::RestoreS1;
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[V0][0] != 0;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                    if t {
                                        c.cycles += 4;
                                        c.g[A0][0] = c.g[S1][0];
                                        callee::SETUP_MAN_CLIENT_RECV_MSG4.call(c, 0x0026_468c)?;
                                        frame.restore(c, S0, 0x70);
                                        break UpdateEnd::RestoreS1;
                                    } else {
                                        UpdateStage::DropF8
                                    }
                                }
                            } else {
                                c.cycles += 2;
                                let t = c.g[V1][0] == c.g[V0][0];
                                c.g[V0][0] = (c.g[V1][0] < 0x2u64) as u64;
                                if t {
                                    c.cycles += 6;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.g[A0][0] = c.g[S1][0];
                                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                    callee::SETUP_MAN_CLIENT_RECV_MSG1.call(c, 0x0026_4628)?;
                                    frame.restore(c, S0, 0x70);
                                    break UpdateEnd::RestoreS1;
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[V0][0] == 0;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                    if t {
                                        c.cycles += 5;
                                        c.g[A0][0] = c.g[S1][0];
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                        callee::SETUP_MAN_CLIENT_RECV_MSG2.call(c, 0x0026_467c)?;
                                        frame.restore(c, S0, 0x70);
                                        break UpdateEnd::RestoreS1;
                                    } else {
                                        c.cycles += 2;
                                        c.g[A0][0] = c.g[S1][0];
                                        c.cycles += 5;
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                        c.g[A3][0] = c.g[SP][0] | 0xc;
                                        callee::SETUP_MAN_CLIENT_RECV_MSG0.call(c, 0x0026_4668)?;
                                        frame.restore(c, S0, 0x70);
                                        break UpdateEnd::RestoreS1;
                                    }
                                }
                            }
                        }
                    }
                }
                UpdateStage::DropF8 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xf8;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0xb;
                    if t {
                        UpdateStage::DropChallenger
                    } else {
                        UpdateStage::DropFa
                    }
                }
                UpdateStage::DropFa => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xfa;
                    let t = c.g[V1][0] == c.g[V0][0];
                    frame.restore(c, S0, 0x70);
                    if t {
                        UpdateStage::DropState
                    } else {
                        c.cycles += 2;
                        frame.restore(c, S1, 0x60);
                        break UpdateEnd::Epilogue;
                    }
                }
                UpdateStage::DropState => {
                    c.cycles += 1;
                    c.g[V0][0] = 0xb;
                    UpdateStage::DropChallenger
                }
                UpdateStage::DropChallenger => {
                    c.cycles += 3;
                    setup_update_drop_challenger(
                        c,
                        [
                            0x0026_46ac,
                            0x0026_46b4,
                            0x0026_46c4,
                            0x0026_46d8,
                            0x0026_46e8,
                            0x0026_4700,
                            0x0026_4708,
                            0x0026_4718,
                            0x0026_472c,
                            0x0026_473c,
                            0x0026_4748,
                        ],
                        5,
                    )?;
                    frame.restore(c, S0, 0x70);
                    break UpdateEnd::RestoreS1;
                }
                UpdateStage::ClientLate => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xa;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = (c.g[V1][0] < 0xbu64) as u64;
                    if t {
                        c.cycles += 5;
                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                        c.g[A0][0] = c.g[S1][0];
                        callee::SETUP_MAN_CLIENT_RECV_MSG10.call(c, 0x0026_484c)?;
                        frame.restore(c, S0, 0x70);
                        break UpdateEnd::RestoreS1;
                    } else {
                        c.cycles += 2;
                        let t = c.g[V0][0] == 0;
                        c.g[V0][0] = 0x7;
                        if t {
                            UpdateStage::ClientLate11
                        } else {
                            c.cycles += 2;
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.g[V0][0] = (c.g[V1][0] < 0x8u64) as u64;
                            if t {
                                c.cycles += 5;
                                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                c.g[A0][0] = c.g[S1][0];
                                callee::SETUP_MAN_CLIENT_RECV_MSG7.call(c, 0x0026_4808)?;
                                frame.restore(c, S0, 0x70);
                                break UpdateEnd::RestoreS1;
                            } else {
                                c.cycles += 2;
                                let t = c.g[V0][0] == 0;
                                c.g[V0][0] = 0x6;
                                if t {
                                    UpdateStage::ClientLate8
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[V1][0] == c.g[V0][0];
                                    frame.restore(c, S0, 0x70);
                                    if t {
                                        c.cycles += 5;
                                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                        c.g[A0][0] = c.g[S1][0];
                                        callee::SETUP_MAN_CLIENT_RECV_MSG6.call(c, 0x0026_47f4)?;
                                        frame.restore(c, S0, 0x70);
                                        break UpdateEnd::RestoreS1;
                                    } else {
                                        c.cycles += 2;
                                        frame.restore(c, S1, 0x60);
                                        break UpdateEnd::Epilogue;
                                    }
                                }
                            }
                        }
                    }
                }
                UpdateStage::ClientLate8 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x8;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x9;
                    if t {
                        c.cycles += 6;
                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                        c.g[A0][0] = c.g[S1][0];
                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                        callee::SETUP_MAN_CLIENT_RECV_MSG8.call(c, 0x0026_4820)?;
                        frame.restore(c, S0, 0x70);
                        break UpdateEnd::RestoreS1;
                    } else {
                        c.cycles += 2;
                        let t = c.g[V1][0] == c.g[V0][0];
                        frame.restore(c, S0, 0x70);
                        if t {
                            c.cycles += 6;
                            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                            c.g[A0][0] = c.g[S1][0];
                            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                            callee::SETUP_MAN_CLIENT_RECV_MSG9.call(c, 0x0026_4838)?;
                            frame.restore(c, S0, 0x70);
                            break UpdateEnd::RestoreS1;
                        } else {
                            c.cycles += 2;
                            frame.restore(c, S1, 0x60);
                            break UpdateEnd::Epilogue;
                        }
                    }
                }
                UpdateStage::ClientLate11 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xd;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = (c.g[V1][0] < 0xeu64) as u64;
                    if t {
                        c.cycles += 5;
                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                        c.g[A0][0] = c.g[S1][0];
                        callee::SETUP_MAN_CLIENT_RECV_MSG13.call(c, 0x0026_4888)?;
                        frame.restore(c, S0, 0x70);
                        break UpdateEnd::RestoreS1;
                    } else {
                        c.cycles += 2;
                        let t = c.g[V0][0] == 0;
                        c.g[V0][0] = 0xb;
                        if t {
                            c.cycles += 3;
                            c.g[V0][0] = 0xf8;
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.g[V0][0] = 0xfa;
                            if t {
                                UpdateStage::ClientLateDrop
                            } else {
                                c.cycles += 2;
                                let t = c.g[V1][0] == c.g[V0][0];
                                frame.restore(c, S0, 0x70);
                                if t {
                                    UpdateStage::ClientLateDrop
                                } else {
                                    c.cycles += 2;
                                    frame.restore(c, S1, 0x60);
                                    break UpdateEnd::Epilogue;
                                }
                            }
                        } else {
                            c.cycles += 2;
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.g[V0][0] = 0xc;
                            if t {
                                c.cycles += 5;
                                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                c.g[A0][0] = c.g[S1][0];
                                callee::SETUP_MAN_CLIENT_RECV_MSG11.call(c, 0x0026_4860)?;
                                frame.restore(c, S0, 0x70);
                                break UpdateEnd::RestoreS1;
                            } else {
                                c.cycles += 2;
                                let t = c.g[V1][0] == c.g[V0][0];
                                frame.restore(c, S0, 0x70);
                                if t {
                                    c.cycles += 5;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.g[A0][0] = c.g[S1][0];
                                    callee::SETUP_MAN_CLIENT_RECV_MSG12.call(c, 0x0026_4874)?;
                                    frame.restore(c, S0, 0x70);
                                    break UpdateEnd::RestoreS1;
                                } else {
                                    c.cycles += 2;
                                    frame.restore(c, S1, 0x60);
                                    break UpdateEnd::Epilogue;
                                }
                            }
                        }
                    }
                }
                UpdateStage::ClientLateDrop => {
                    c.cycles += 4;
                    c.g[V0][0] = 0xb;
                    setup_update_drop_challenger(
                        c,
                        [
                            0x0026_48a8,
                            0x0026_48b0,
                            0x0026_48c0,
                            0x0026_48d4,
                            0x0026_48e4,
                            0x0026_48fc,
                            0x0026_4904,
                            0x0026_4914,
                            0x0026_4928,
                            0x0026_4938,
                            0x0026_4944,
                        ],
                        3,
                    )?;
                    break UpdateEnd::RestoreS0;
                }
            };
        };
        if end == UpdateEnd::RestoreS0 {
            c.cycles += 1;
            frame.restore(c, S0, 0x70);
        }
        if end != UpdateEnd::Epilogue {
            c.cycles += 1;
            frame.restore(c, S1, 0x60);
        }
        c.cycles += 4;
        frame.restore(c, S2, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// The 0xF8/0xFA ("challenger gone") tail both roles share: make sure the
/// buddy manager exists and is connected (create it, reconnect, or else
/// disconnect the lobby), and if the challenger is still listed do the same
/// again and remove it, then clear the lobby's challenge lock for the
/// packet's sender. `rets` are the return addresses in call order;
/// `lock_cycles` is the charge before the last call (3 or 5 in the two
/// copies).
fn setup_update_drop_challenger(c: &mut Cpu, rets: [u32; 11], lock_cycles: u64) -> Flow {
    c.g[V1][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
    let t = c.g[V1][0] != 0;
    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
    if !t {
        c.cycles += 2;
        call_ptr(c, callee::BUDDY_MAN_CREATE.addr, rets[0])?;
    }
    c.cycles += 4;
    c.g[A0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
    call_ptr(c, callee::BUDDY_MAN_IS_CONNECTED.addr, rets[1])?;
    let t = c.g[V0][0] != 0;
    c.g[V0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
    if !t {
        c.cycles += 3;
        c.g[A0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
        call_ptr(c, callee::BUDDY_MAN_RECONNECT.addr, rets[2])?;
        c.g[V0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
    }
    c.cycles += 2;
    let t = c.g[V0][0] != 0;
    c.g[V0][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
    if !t {
        c.cycles += 3;
        c.g[A0][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
        call_ptr(c, callee::LOBBY_MAN_DISCONNECT.addr, rets[3])?;
        c.g[V0][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
    }
    c.cycles += 5;
    c.g[A0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x98));
    callee::BUDDY_MAN_HAS_CHALLENGER.call(c, rets[4])?;
    let t = c.g[V0][0] == 0;
    c.g[V0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
    if !t {
        c.cycles += 2;
        let t = c.g[V0][0] != 0;
        if !t {
            c.cycles += 2;
            call_ptr(c, callee::BUDDY_MAN_CREATE.addr, rets[5])?;
        }
        c.cycles += 4;
        c.g[A0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
        call_ptr(c, callee::BUDDY_MAN_IS_CONNECTED.addr, rets[6])?;
        let t = c.g[V0][0] != 0;
        c.g[V0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
        if !t {
            c.cycles += 3;
            c.g[A0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
            call_ptr(c, callee::BUDDY_MAN_RECONNECT.addr, rets[7])?;
            c.g[V0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
        }
        c.cycles += 2;
        let t = c.g[V0][0] != 0;
        c.g[V0][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
        if !t {
            c.cycles += 3;
            c.g[A0][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
            call_ptr(c, callee::LOBBY_MAN_DISCONNECT.addr, rets[8])?;
            c.g[V0][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
        }
        c.cycles += 3;
        c.g[A0][0] = c.lw(gp_8(c, BUDDY_MAN_GP));
        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x98));
        callee::BUDDY_MAN_REMOVE_CHALLENGER.call(c, rets[9])?;
    }
    c.cycles += lock_cycles;
    c.g[A0][0] = c.lw(gp_8(c, LOBBY_INSTANCE_GP));
    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
    call_ptr(c, callee::LOBBY_MAN_CLEAR_CHALLENGE_LOCK, rets[10])?;
    Ok(())
}
// Field offsets of the cSetupMan object (one name per offset).
#[cfg(test)]
pub(crate) const SETUP_STATE: u32 = 0x0;

pub(crate) const SETUP_SEND_TAIL: u32 = 0x90;

#[cfg(test)]
pub(crate) const SETUP_SEND_HEAD: u32 = 0x94;

pub(crate) const SETUP_SEND_SLOTS: u32 = 0x98;

pub(crate) const SETUP_CHANNEL: u32 = 0x120;

pub(crate) const SETUP_HOST_FLAG: u32 = 0x124;

pub(crate) const SETUP_STATS_FLAG: u32 = 0x128;

/// Offset of the message-list head inside the globals struct at `gp-0xc8`.
#[cfg(test)]
pub(crate) const SETUP_LIST_HEAD: u32 = 0xf0;

/// `int cSetupMan_SendPacket(cSetupMan* self, void* msg, int size)`
/// (0x264be8): flush the send queue, wrap the message in a packet
/// header (kind/flags zero, size+4), try the channel send; on failure
/// copy the packet into a freshly allocated ring slot. Always
/// returns 1 in v0.
pub fn c_setup_man_send_packet(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        let frame = Frame::open(c, 0x130);
        frame.save(c, S2, 0x100);
        frame.save(c, S0, 0x120);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S1, 0x110);
        c.g[S0][0] = c.g[A2][0];
        frame.save_ra(c, 0xf0);
        c.g[S1][0] = c.g[A1][0];
        callee::SETUP_MAN_FLUSH_SEND_QUEUE.call(c, 0x0026_4c0c)?;
        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(4));
        c.g[A1][0] = c.g[S1][0];
        c.g[A2][0] = c.g[S0][0];
        c.g[A0][0] = c.g[SP][0] | 0x4;
        Addr(sp(c).wrapping_add(2)).sh(c, c.g[V0][0]);
        Addr(sp(c)).sb(c, 0);
        Addr(sp(c).wrapping_add(1)).sb(c, 0);
        call_ptr(c, callee::EA_MEM_COPY, 0x0026_4c2c)?;
        c.g[A3][0] = Addr(sp(c).wrapping_add(2)).lhu(c);
        c.g[A2][0] = c.g[SP][0];
        c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x238)).lw(c);
        c.g[A1][0] = Addr(c.g[S2][0] as u32).off(SETUP_CHANNEL).lw(c);
        call_ptr(c, callee::C_COMM_SYSTEM_CHANNEL_SEND.addr, 0x0026_4c40)?;
        let sent = c.g[V0][0] != 0;
        c.g[V0][0] = 0x1;
        if !sent {
            c.cycles += 22;
            c.g[A0][0] = c.g[S2][0];
            callee::SETUP_MAN_ALLOC_PACKET.call(c, 0x0026_4c50)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A2][0] = Addr(sp(c).wrapping_add(2)).lhu(c);
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[SP][0];
            call_ptr(c, callee::EA_MEM_COPY, 0x0026_4c64)?;
            c.g[A2][0] = Addr(c.g[S2][0] as u32).off(SETUP_SEND_TAIL).lw(c);
            c.g[A0][0] = 0xffff_ffff_ffff_ffff;
            c.g[V0][0] = 0x1;
            c.g[A1][0] = c.g[A2][0];
            c.g[A0][0] = ((c.g[A0][0] as i64) < (c.g[A1][0] as i64)) as u64;
            c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1f));
            if c.g[A0][0] != 0 {
                c.g[V1][0] = c.g[A1][0];
            }
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(1));
            c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 5) as u32);
            Addr(c.g[S2][0] as u32)
                .off(SETUP_SEND_TAIL)
                .sw(c, c.g[A2][0]);
            c.g[A0][0] = sx((c.g[V1][0] as u32) << 5);
            c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
            c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V1][0] as u32));
            Addr(c.g[V1][0] as u32)
                .off(SETUP_SEND_SLOTS)
                .sw(c, c.g[S0][0]);
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x120);
        frame.restore(c, S1, 0x110);
        frame.restore(c, S2, 0x100);
        frame.restore_ra(c, 0xf0);
        frame.close(c);
        Ok(())
    })
}

/// The game's empty string `""` (0x4a2f40): the default every `TagFieldGetString` call
/// passes, and the `SUBJ` of a sent buddy message.
pub(crate) const EMPTY_TEXT: u32 = 0x004a_2f40;

/// BuddyMan message vector object (`self + 0xa8`; begin/end/capacity follow).
pub(crate) const BUDDY_MESSAGES_VEC: u32 = 0xa8;

/// BuddyMan message vector begin (`self + 0xac`).
pub(crate) const BUDDY_MESSAGES_BEGIN: u32 = 0xac;

/// BuddyMan message vector end (`self + 0xb0`).
pub(crate) const BUDDY_MESSAGES_END: u32 = 0xb0;

/// BuddyMan message vector capacity end (`self + 0xb4`).
pub(crate) const BUDDY_MESSAGES_CAP: u32 = 0xb4;

/// BuddyMan challenger vector object (`self + 0xb8`).
pub(crate) const BUDDY_CHALLENGERS_VEC: u32 = 0xb8;

/// BuddyMan challenger vector begin (`self + 0xbc`).
pub(crate) const BUDDY_CHALLENGERS_BEGIN: u32 = 0xbc;

/// BuddyMan challenger vector end (`self + 0xc0`).
pub(crate) const BUDDY_CHALLENGERS_END: u32 = 0xc0;

/// BuddyMan challenger vector capacity end (`self + 0xc4`).
pub(crate) const BUDDY_CHALLENGERS_CAP: u32 = 0xc4;

/// BuddyMan session/api object (`self + 0xc8`).
pub(crate) const BUDDY_SESSION: u32 = 0xc8;

/// BuddyMan local name/id pointer (`self + 0xec`).
pub(crate) const BUDDY_NAME_PTR: u32 = 0xec;

/// The number `BuddyMan_SendMessage` sends under the `SECS` tag and passes
/// to `BuddyApi_Send` (`self + 0xa4`).
pub(crate) const BUDDY_SEND_SECS: u32 = 0xa4;

/// Flags word of a roster record (`record + 0xa8`; the record starts with the
/// name text): bit 2 buddy, bit 9 blocked, bit 20 temporary.
pub(crate) const BUDDY_ENTRY_FLAGS: u32 = 0xa8;

/// `"C"`, the `TYPE` value of a sent message.
pub(crate) const MSG_TYPE_C: u32 = 0x004a_3390;

/// `BuddyMan_OnRosterRemoveReplyThunk`, the reply callback `BuddyApi_Del` gets.
pub(crate) const ROSTER_REMOVE_REPLY_THUNK: u32 = 0x0026_8f90;

/// `BuddyMan_OnRosterAddReplyThunk`, the reply callback `BuddyApi_Add` gets.
pub(crate) const ROSTER_ADD_REPLY_THUNK: u32 = 0x0026_8fb8;

/// `BuddyMan_OnSendMessageReplyThunk`, the reply callback `BuddyApi_Send` gets.
pub(crate) const SEND_MESSAGE_REPLY_THUNK: u32 = 0x0026_8fe0;

/// `cChallenger` vtable, at `+0x3c` of a challenger record.
pub(crate) const CHALLENGER_VTABLE: u32 = 0x0048_10e0;

/// `cPrivateMessage` vtable, at `+0xc` of a stored message.
pub(crate) const MESSAGE_VTABLE: u32 = 0x0046_d8c0;

/// `"is playing SSX 3"`, the presence text `BuddyMan_SetPresence` sets.
pub(crate) const PRESENCE_TEXT: u32 = 0x0048_0ea8;

/// `"en"`, passed with [`PRESENCE_TEXT`].
pub(crate) const PRESENCE_LANG: u32 = 0x004a_2f18;

/// `void BuddyMan_SendMessage(BuddyMan* self, char* user, char* text)`
/// (0x262690): build a 0x1000-byte tag buffer on the stack (`TYPE` "C", an
/// empty `SUBJ`, `USER` = `user`, `BODY` = `text` escaped, `SECS` = the
/// `self + 0xa4` number) and send it with `BuddyApi_Send`.
pub fn buddy_man_send_message(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 54;
        let frame = Frame::open(c, 0x1040);
        frame.save(c, S2, 0x1010);
        frame.save(c, S0, 0x1030);
        frame.save(c, S1, 0x1020);
        frame.save_ra(c, 0x1000);
        c.g[S2][0] = c.g[A2][0];
        c.g[S0][0] = c.g[A0][0];
        c.g[S1][0] = c.g[A1][0];
        let buf = sp(c);
        c.g[A0][0] = sx(buf);
        Addr(buf).sb(c, 0);
        c.g[A2][0] = sx(tag::TYPE);
        c.g[A1][0] = 0x1000;
        c.g[A3][0] = sx(MSG_TYPE_C);
        call_ptr(c, table_callee::TAG_FIELD_SET_STRING, 0x0026_26d0)?;
        c.g[A0][0] = sx(buf);
        c.g[A2][0] = sx(tag::SUBJ);
        c.g[A3][0] = sx(EMPTY_TEXT);
        c.g[A1][0] = 0x1000;
        call_ptr(c, table_callee::TAG_FIELD_SET_STRING, 0x0026_26ec)?;
        c.g[A0][0] = sx(buf);
        c.g[A3][0] = c.g[S1][0];
        c.g[A2][0] = sx(tag::USER);
        c.g[A1][0] = 0x1000;
        call_ptr(c, table_callee::TAG_FIELD_SET_STRING, 0x0026_2704)?;
        c.g[A0][0] = sx(buf);
        c.g[A3][0] = c.g[S2][0];
        c.g[A2][0] = sx(tag::BODY);
        c.g[A1][0] = 0x1000;
        call_ptr(c, callee::TAG_FIELD_SET_STRING_ESCAPED, 0x0026_271c)?;
        let this = r32(c, S0);
        c.g[A3][0] = Addr(this).off(BUDDY_SEND_SECS).lw(c);
        c.g[A0][0] = sx(buf);
        c.g[A2][0] = sx(tag::SECS);
        c.g[A1][0] = 0x1000;
        call_ptr(c, callee::TAG_FIELD_SET_NUMBER.addr, 0x0026_2734)?;
        c.g[A3][0] = c.g[S0][0];
        c.g[A0][0] = Addr(this).off(BUDDY_SESSION).lw(c);
        c.g[T0][0] = Addr(r32(c, A3)).off(BUDDY_SEND_SECS).lw(c);
        c.g[A2][0] = sx(SEND_MESSAGE_REPLY_THUNK);
        c.g[A1][0] = sx(buf);
        call_ptr(c, callee::BUDDY_API_SEND, 0x0026_2750)?;
        frame.restore(c, S0, 0x1030);
        frame.restore(c, S1, 0x1020);
        frame.restore(c, S2, 0x1010);
        frame.restore_ra(c, 0x1000);
        frame.close(c);
        Ok(())
    })
}

/// `int BuddyMan_AddRosterEntry(BuddyMan* self, char* name, int kind,
/// int* err, Record* other)` (0x2620d8): add `name` to the roster through
/// `BuddyApi_Add` as a buddy (kind 0, flag 4), blocked (kind 1, 0x200) or
/// temporary entry (kind 2, 0x900000), with `*err` = 0. `*err` = 3 when `name`
/// is the lobby's own name (`lobby + 0x80`); `*err` = 1/1/2 for kind 0/1/2
/// when the permanent entries would reach 41 or the temporary ones 11
/// (`other`, the record being replaced, adds one to the class it is not in;
/// a null `other` to both). Other kinds register with the stack flags word
/// left as it was.
pub fn buddy_man_add_roster_entry(c: &mut Cpu) {
    guest(c, |c| {
        'epilogue: {
            'lobby_check: {
                c.cycles += 19;
                let frame = Frame::open(c, 0x140);
                frame.save(c, S0, 0x130);
                frame.save(c, S1, 0x120);
                frame.save(c, S2, 0x110);
                frame.save(c, S3, 0x100);
                frame.save(c, S6, 0xd0);
                frame.save(c, S4, 0xf0);
                frame.save(c, S5, 0xe0);
                frame.save_ra(c, 0xc0);
                c.g[S0][0] = c.g[T0][0];
                c.g[S1][0] = c.g[A2][0];
                c.g[S2][0] = c.g[A0][0];
                c.g[S3][0] = c.g[A3][0];
                c.g[S6][0] = c.g[A1][0];
                c.g[V0][0] = Addr(gp_8(c, LOBBY_INSTANCE_GP)).lw(c);
                c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x80)).lw(c);
                call_ptr(c, callee::STR_CASE_CMP.addr, 0x0026_211c)?;
                c.g[S4][0] = 0;
                if c.g[V0][0] != 0 {
                    break 'lobby_check;
                }
                c.cycles += 4;
                c.g[V1][0] = 3;
                c.g[V0][0] = 0;
                Addr(r32(c, S3)).sw(c, c.g[V1][0]);
                break 'epilogue;
            }
            // s4/s5: one more entry counted against the permanent/temporary
            // limit (both for a null `other`, else the class `other` is not).
            {
                c.cycles += 2;
                let has_other = c.g[S0][0] != 0;
                c.g[S5][0] = 0;
                if !has_other {
                    c.cycles += 2;
                    c.g[S4][0] = 1;
                    c.cycles += 1;
                    c.g[S5][0] = 1;
                } else {
                    c.cycles += 5;
                    c.g[V0][0] = Addr(r32(c, S0).wrapping_add(BUDDY_ENTRY_FLAGS)).lw(c);
                    c.g[V1][0] = 0x10_0000;
                    c.g[V0][0] &= c.g[V1][0];
                    if c.g[V0][0] == 0 {
                        c.g[S5][0] = 1;
                    } else {
                        c.cycles += 2;
                        c.g[S4][0] = 1;
                    }
                }
            }
            'register: {
                'store_flags: {
                    'temp_flags: {
                        'kind_two: {
                            'kind_one: {
                                'kind_zero: {
                                    c.cycles += 9;
                                    let buf = sp(c);
                                    c.g[A0][0] = sx(buf);
                                    c.g[A1][0] = c.g[S6][0];
                                    call_ptr(c, callee::STRCPY.addr, 0x0026_2170)?;
                                    c.g[S0][0] = 1;
                                    c.g[A1][0] =
                                        Addr(r32(c, S2).wrapping_add(BUDDY_NAME_PTR)).lw(c);
                                    c.g[A0][0] = sx(buf.wrapping_add(0x40));
                                    call_ptr(c, callee::STRCPY.addr, 0x0026_2180)?;
                                    let kind_is_one = c.g[S1][0] == c.g[S0][0];
                                    Addr(buf.wrapping_add(0x20)).sb(c, 0);
                                    if kind_is_one {
                                        break 'kind_one;
                                    }
                                    'kind_check: {
                                        c.cycles += 3;
                                        c.g[V0][0] = ((c.g[S1][0] as i64) < 2) as u64;
                                        let at_least_two = c.g[V0][0] == 0;
                                        c.g[V0][0] = 2;
                                        if at_least_two {
                                            break 'kind_check;
                                        }
                                        c.cycles += 2;
                                        if c.g[S1][0] == 0 {
                                            break 'kind_zero;
                                        }
                                        c.cycles += 2;
                                        Addr(r32(c, S3)).sw(c, 0);
                                        break 'register;
                                    }
                                    c.cycles += 2;
                                    if c.g[S1][0] == c.g[V0][0] {
                                        break 'kind_two;
                                    }
                                    c.cycles += 2;
                                    Addr(r32(c, S3)).sw(c, 0);
                                    break 'register;
                                }
                                // kind 0: permanent limit, buddy flag.
                                c.cycles += 6;
                                c.g[A0][0] = c.g[S2][0];
                                callee::BUDDY_MAN_COUNT_PERMANENT_ENTRIES.call(c, 0x0026_21bc)?;
                                c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, S4)));
                                c.g[V0][0] = ((c.g[V0][0] as i64) < 41) as u64;
                                let under = c.g[V0][0] != 0;
                                c.g[V0][0] = Addr(sp(c).wrapping_add(0xa8)).lw(c);
                                if !under {
                                    c.cycles += 3;
                                    Addr(r32(c, S3)).sw(c, c.g[S0][0]);
                                    c.g[V0][0] = 0;
                                    break 'epilogue;
                                }
                                c.cycles += 2;
                                c.g[V0][0] |= 4;
                                break 'store_flags;
                            }
                            // kind 1: permanent limit, blocked flag.
                            c.cycles += 6;
                            c.g[A0][0] = c.g[S2][0];
                            callee::BUDDY_MAN_COUNT_PERMANENT_ENTRIES.call(c, 0x0026_21e8)?;
                            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, S4)));
                            c.g[V0][0] = ((c.g[V0][0] as i64) < 41) as u64;
                            let full = c.g[V0][0] == 0;
                            c.g[V0][0] = Addr(sp(c).wrapping_add(0xa8)).lw(c);
                            if full {
                                c.cycles += 3;
                                Addr(r32(c, S3)).sw(c, c.g[S1][0]);
                                c.g[V0][0] = 0;
                                break 'epilogue;
                            }
                            c.cycles += 2;
                            c.g[V0][0] |= 0x200;
                            break 'store_flags;
                        }
                        // kind 2: temporary limit, temporary flags.
                        'temp_limit: {
                            c.cycles += 6;
                            c.g[A0][0] = c.g[S2][0];
                            callee::BUDDY_MAN_COUNT_TEMP_ENTRIES.call(c, 0x0026_2208)?;
                            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, S5)));
                            c.g[V0][0] = ((c.g[V0][0] as i64) < 11) as u64;
                            let under = c.g[V0][0] != 0;
                            c.g[V0][0] = Addr(sp(c).wrapping_add(0xa8)).lw(c);
                            if under {
                                break 'temp_flags;
                            }
                            break 'temp_limit;
                        }
                        c.cycles += 3;
                        Addr(r32(c, S3)).sw(c, c.g[S1][0]);
                        c.g[V0][0] = 0;
                        break 'epilogue;
                    }
                    c.cycles += 4;
                    c.g[V1][0] = 0x10_0000;
                    c.g[A0][0] = 0x80_0000;
                    c.g[V0][0] |= c.g[V1][0];
                    c.g[V0][0] |= c.g[A0][0];
                }
                c.cycles += 2;
                Addr(sp(c).wrapping_add(0xa8)).sw(c, c.g[V0][0]);
                Addr(r32(c, S3)).sw(c, 0);
            }
            c.cycles += 7;
            c.g[A3][0] = c.g[S2][0];
            c.g[A0][0] = Addr(r32(c, S2).wrapping_add(BUDDY_SESSION)).lw(c);
            c.g[A1][0] = sx(sp(c));
            c.g[A2][0] = sx(ROSTER_ADD_REPLY_THUNK);
            c.g[T0][0] = 0x258;
            call_ptr(c, callee::BUDDY_API_ADD, 0x0026_2258)?;
        }
        c.cycles += 10;
        // Restore through the current stack pointer (frame still open).
        let frame = Frame { size: 0x140 };
        frame.restore(c, S0, 0x130);
        frame.restore(c, S1, 0x120);
        frame.restore(c, S2, 0x110);
        frame.restore(c, S3, 0x100);
        frame.restore(c, S4, 0xf0);
        frame.restore(c, S5, 0xe0);
        frame.restore(c, S6, 0xd0);
        frame.restore_ra(c, 0xc0);
        frame.close(c);
        Ok(())
    })
}

/// `void BuddyMan_RemoveTempEntryAt(BuddyMan* self, int idx)` (0x262ec0):
/// when roster entry `idx` is temporary, delete it (`BuddyApi_Del`), delete
/// the stored messages from that name (compared case-insensitively, last
/// index first; loop head 0x262f50) and, when the name has a pending challenge,
/// decline it (`LobbyMan_SendDecline`) and drop it from the challenger vector.
pub fn buddy_man_remove_temp_entry_at(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x40);
        'epilogue: {
            c.cycles += 9;
            frame.save(c, S0, 0x30);
            frame.save(c, S1, 0x20);
            frame.save_ra(c, 0x10);
            c.g[S0][0] = c.g[A1][0];
            c.g[S1][0] = c.g[A0][0];
            callee::BUDDY_IS_TEMP_AT.call(c, 0x0026_2edc)?;
            if c.g[V0][0] == 0 {
                frame.restore(c, S0, 0x30);
                break 'epilogue;
            }
            'entry: {
                c.cycles += 6;
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = c.g[S1][0];
                callee::BUDDY_MAN_GET_ROSTER_ENTRY.call(c, 0x0026_2ef0)?;
                c.g[S0][0] = c.g[V0][0];
                let missing = c.g[S0][0] == 0;
                c.g[A0][0] = sx(sp(c));
                if missing {
                    break 'entry;
                }
                {
                    c.cycles += 14;
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0026_2f04)?;
                    c.g[A0][0] = Addr(r32(c, S1).wrapping_add(BUDDY_SESSION)).lw(c);
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A3][0] = c.g[S1][0];
                    c.g[T0][0] = 0x258;
                    c.g[A2][0] = sx(ROSTER_REMOVE_REPLY_THUNK);
                    call_ptr(c, callee::BUDDY_API_DEL, 0x0026_2f20)?;
                    c.g[A1][0] = Addr(sp(c)).lw(c);
                    c.g[A0][0] = c.g[S1][0];
                    callee::BUDDY_MAN_HAS_MESSAGE_FROM.call(c, 0x0026_2f2c)?;
                    let has_msg = c.g[V0][0] != 0;
                    c.g[A1][0] = Addr(sp(c)).lw(c);
                    if has_msg {
                        c.cycles += 5;
                        c.g[A0][0] = c.g[S1][0];
                        callee::BUDDY_MAN_GET_MESSAGE_COUNT.call(c, 0x0026_2f3c)?;
                        c.g[S0][0] = sx(r32(c, V0).wrapping_sub(1));
                        let negative = (c.g[S0][0] as i64) < 0;
                        c.g[A1][0] = Addr(sp(c)).lw(c);
                        if !negative {
                            c.cycles += 2;
                            c.g[A0][0] = c.g[S1][0];
                            loop {
                                c.cycles += 4;
                                c.g[A1][0] = c.g[S0][0];
                                callee::BUDDY_MAN_GET_MESSAGE.call(c, 0x0026_2f58)?;
                                if c.g[V0][0] == 0 {
                                    c.g[S0][0] = sx(r32(c, S0).wrapping_sub(1));
                                } else {
                                    c.cycles += 5;
                                    c.g[A0][0] = Addr(r32(c, V0)).lw(c);
                                    c.g[A1][0] = Addr(sp(c)).lw(c);
                                    call_ptr(c, callee::STR_CASE_CMP.addr, 0x0026_2f6c)?;
                                    if c.g[V0][0] != 0 {
                                        c.g[S0][0] = sx(r32(c, S0).wrapping_sub(1));
                                    } else {
                                        c.cycles += 4;
                                        c.g[A0][0] = c.g[S1][0];
                                        c.g[A1][0] = c.g[S0][0];
                                        callee::BUDDY_MAN_DELETE_MESSAGE_AT.call(c, 0x0026_2f80)?;
                                        c.g[S0][0] = sx(r32(c, S0).wrapping_sub(1));
                                    }
                                }
                                c.cycles += 2;
                                let more = (c.g[S0][0] as i64) >= 0;
                                c.g[A0][0] = c.g[S1][0];
                                if !more {
                                    c.cycles += 1;
                                    c.g[A1][0] = Addr(sp(c)).lw(c);
                                    break;
                                }
                                if event_due(c) {
                                    deliver_event_here(c, 0x0026_2f50);
                                }
                            }
                        }
                    }
                }
                {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S1][0];
                    callee::BUDDY_MAN_HAS_CHALLENGER.call(c, 0x0026_2f98)?;
                    let has_chal = c.g[V0][0] != 0;
                    c.g[A1][0] = Addr(sp(c)).lw(c);
                    if has_chal {
                        c.cycles += 12;
                        c.g[A0][0] = Addr(gp_8(c, LOBBY_INSTANCE_GP)).lw(c);
                        call_ptr(c, callee::LOBBY_MAN_SEND_DECLINE.addr, 0x0026_2fa8)?;
                        c.g[A1][0] = Addr(sp(c)).lw(c);
                        c.g[A0][0] = c.g[S1][0];
                        callee::BUDDY_MAN_FIND_CHALLENGER_INDEX.call(c, 0x0026_2fb4)?;
                        let this = r32(c, S1);
                        c.g[V1][0] = Addr(this).off(BUDDY_CHALLENGERS_BEGIN).lw(c);
                        c.g[V0][0] = sx(r32(c, V0) << 2);
                        c.g[A0][0] = Addr(this).off(BUDDY_CHALLENGERS_END).lw(c);
                        c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
                        c.g[V1][0] = sx(r32(c, V0).wrapping_add(4));
                        let at_end = c.g[V1][0] == c.g[A0][0];
                        c.g[A1][0] = sx(this.wrapping_add(BUDDY_CHALLENGERS_VEC));
                        if !at_end {
                            c.cycles += 7;
                            c.g[A2][0] = Addr(r32(c, A1).wrapping_add(8)).lw(c);
                            c.g[A0][0] = c.g[V0][0];
                            c.g[A1][0] = c.g[V1][0];
                            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(r32(c, V1)));
                            c.g[A2][0] = sx(((r32(c, A2) as i32) >> 2) as u32);
                            c.g[A2][0] = sx(r32(c, A2) << 2);
                            call_ptr(c, callee::MEM_MOVE, 0x0026_2fec)?;
                        }
                        c.cycles += 3;
                        c.g[V0][0] = Addr(this).off(BUDDY_CHALLENGERS_END).lw(c);
                        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(4));
                        Addr(this).off(BUDDY_CHALLENGERS_END).sw(c, c.g[V0][0]);
                    }
                }
                c.cycles += 3;
                c.g[A0][0] = sx(sp(c));
                c.g[A1][0] = 2;
                call_ptr(c, callee::C_BX_STRING_DTOR, 0x0026_3004)?;
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x30);
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `void BuddyMan_SetPresence(BuddyMan* self, int state, int locid, char* sz1,
/// char* sz2, char* sz3)` (0x262768): when a session exists, build a 0x50-byte
/// presence tag buffer (`S` = own name, `SSXID` 3, `LOCID` = `locid`, then
/// `SZ1`..`SZ3` up to the first null string), clear the session presence,
/// set the buffer, the "is playing SSX 3"/"en" text and the mapped `state`.
pub fn buddy_man_set_presence(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S0, 0xb0);
        frame.save(c, S1, 0xa0);
        frame.save(c, S2, 0x90);
        frame.save(c, S3, 0x80);
        frame.save(c, S4, 0x70);
        frame.save(c, S5, 0x60);
        frame.save_ra(c, 0x50);
        c.g[S0][0] = c.g[A3][0];
        c.g[S1][0] = c.g[A0][0];
        c.g[S2][0] = c.g[A2][0];
        c.g[S3][0] = c.g[T0][0];
        c.g[S4][0] = c.g[T1][0];
        let this = r32(c, S1);
        c.g[V0][0] = Addr(this).off(BUDDY_SESSION).lw(c);
        let has_session = c.g[V0][0] != 0;
        c.g[S5][0] = c.g[A1][0];
        if has_session {
            c.cycles += 21;
            let buf = sp(c);
            c.g[A3][0] = Addr(this).off(BUDDY_NAME_PTR).lw(c);
            c.g[A0][0] = sx(buf);
            Addr(buf).sb(c, 0);
            c.g[A2][0] = sx(tag::S);
            c.g[A1][0] = 0x50;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0026_27c4)?;
            c.g[A0][0] = sx(buf);
            c.g[A2][0] = sx(tag::SSXID);
            c.g[A1][0] = 0x50;
            c.g[A3][0] = 3;
            call_ptr(c, callee::TAG_FIELD_SET_NUMBER.addr, 0x0026_27dc)?;
            c.g[A3][0] = c.g[S2][0];
            c.g[A2][0] = sx(tag::LOCID);
            c.g[A0][0] = sx(buf);
            c.g[A1][0] = 0x50;
            call_ptr(c, callee::TAG_FIELD_SET_NUMBER.addr, 0x0026_27f4)?;
            c.g[A3][0] = c.g[S0][0];
            if c.g[S0][0] != 0 {
                c.cycles += 7;
                c.g[A2][0] = sx(tag::SZ1);
                c.g[A0][0] = sx(buf);
                c.g[A1][0] = 0x50;
                call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0026_2810)?;
                c.g[A3][0] = c.g[S3][0];
                if c.g[S3][0] != 0 {
                    c.cycles += 7;
                    c.g[A2][0] = sx(tag::SZ2);
                    c.g[A0][0] = sx(buf);
                    c.g[A1][0] = 0x50;
                    call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0026_282c)?;
                    c.g[A3][0] = c.g[S4][0];
                    if c.g[S4][0] != 0 {
                        c.cycles += 5;
                        c.g[A2][0] = sx(tag::SZ3);
                        c.g[A0][0] = sx(buf);
                        c.g[A1][0] = 0x50;
                        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0026_2848)?;
                    }
                }
            }
            c.cycles += 20;
            c.g[A0][0] = Addr(this).off(BUDDY_SESSION).lw(c);
            call_ptr(c, callee::BUDDY_API_CLEAR_PRESENCE, 0x0026_2850)?;
            c.g[A0][0] = Addr(this).off(BUDDY_SESSION).lw(c);
            c.g[A1][0] = sx(buf);
            call_ptr(c, callee::BUDDY_API_SET_PRESENCE_TEXT, 0x0026_285c)?;
            c.g[A0][0] = Addr(this).off(BUDDY_SESSION).lw(c);
            c.g[A1][0] = sx(PRESENCE_TEXT);
            c.g[A2][0] = sx(PRESENCE_LANG);
            call_ptr(c, callee::BUDDY_API_SET_PRESENCE_FIELD, 0x0026_2874)?;
            c.g[A1][0] = c.g[S5][0];
            c.g[S0][0] = Addr(this).off(BUDDY_NAME_PTR).lw(c);
            c.g[A0][0] = c.g[S1][0];
            callee::BUDDY_MAN_MAP_PRESENCE_STATE.call(c, 0x0026_2884)?;
            c.g[A0][0] = Addr(this).off(BUDDY_SESSION).lw(c);
            c.g[A1][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A3][0] = 0x7d0;
            call_ptr(c, callee::BUDDY_API_SET_PRESENCE, 0x0026_2898)?;
        }
        c.cycles += 9;
        frame.restore(c, S0, 0xb0);
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore(c, S5, 0x60);
        frame.restore_ra(c, 0x50);
        frame.close(c);
        Ok(())
    })
}

/// `void BuddyMan_OnChallengeReceived(BuddyMan* self, char* name, ...)`
/// (0x262af0): a challenge from `name`; the other arguments (twelve words and
/// the string in the third stack slot) go into the challenger record. Nothing
/// happens when `name` is the lobby's own name. Otherwise every pending
/// challenge from `name` is dropped; a `name` not on the roster is added as
/// temporary (when the temporary list is full: the first temporary entry is
/// removed, `name` added again and a 0x108 event posted to the lobby list at
/// `lobby + 0xf0`); a blocked roster entry ends here. Then a 0x40-byte
/// challenger record is appended to the challenger vector and a 0xec event
/// posted to the lobby list. Back edges 0x262b58 (challenge drain) and
/// 0x262bb8 (temporary scan) are resume heads.
pub fn buddy_man_on_challenge_received(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0026_2af0 => {
                    c.cycles += 24;
                    let frame = Frame::open(c, 0xd0);
                    frame.save(c, S2, 0xa0);
                    frame.save(c, S4, 0x80);
                    frame.save(c, S5, 0x70);
                    frame.save(c, S6, 0x60);
                    frame.save(c, S7, 0x50);
                    frame.save(c, FP, 0x40);
                    frame.save(c, S0, 0xc0);
                    frame.save(c, S1, 0xb0);
                    frame.save(c, S3, 0x90);
                    frame.save_ra(c, 0x30);
                    c.g[S2][0] = c.g[A0][0];
                    c.g[S4][0] = c.g[A1][0];
                    c.g[S5][0] = c.g[A3][0];
                    c.g[S6][0] = c.g[T0][0];
                    c.g[S7][0] = c.g[T1][0];
                    c.g[FP][0] = c.g[T2][0];
                    Addr(sp(c).wrapping_add(0x28)).sw(c, c.g[A2][0]);
                    c.g[V0][0] = Addr(gp_8(c, LOBBY_INSTANCE_GP)).lw(c);
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x80)).lw(c);
                    Addr(sp(c).wrapping_add(0x2c)).sw(c, c.g[T3][0]);
                    call_ptr(c, callee::STR_CASE_CMP.addr, 0x0026_2b48)?;
                    let own_name = c.g[V0][0] == 0;
                    c.g[A0][0] = c.g[S2][0];
                    pc = if own_name { 0x0026_2df0 } else { 0x0026_2b50 };
                }
                0x0026_2b50 => {
                    c.cycles += 2;
                    pc = 0x0026_2b64;
                }
                0x0026_2b58 => {
                    c.cycles += 3;
                    c.g[A1][0] = c.g[S4][0];
                    callee::BUDDY_MAN_REMOVE_CHALLENGER.call(c, 0x0026_2b60)?;
                    c.g[A0][0] = c.g[S2][0];
                    pc = 0x0026_2b64;
                }
                0x0026_2b64 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S4][0];
                    callee::BUDDY_MAN_HAS_CHALLENGER.call(c, 0x0026_2b6c)?;
                    let has = c.g[V0][0] != 0;
                    c.g[A0][0] = c.g[S2][0];
                    if has {
                        if back_edge_unwinds(c, 0x0026_2b58) {
                            return Ok(());
                        }
                        pc = 0x0026_2b58;
                    } else {
                        pc = 0x0026_2b74;
                    }
                }
                0x0026_2b74 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S4][0];
                    callee::BUDDY_FIND_ROSTER_ENTRY.call(c, 0x0026_2b7c)?;
                    let found = (c.g[V0][0] as i64) >= 0;
                    c.g[A1][0] = c.g[V0][0];
                    pc = if found { 0x0026_2c8c } else { 0x0026_2b84 };
                }
                0x0026_2b84 => {
                    c.cycles += 11;
                    c.g[A3][0] = sx(sp(c).wrapping_add(0x20));
                    c.g[A0][0] = c.g[S2][0];
                    c.g[S1][0] = c.g[A3][0];
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A2][0] = 2;
                    c.g[T0][0] = 0;
                    callee::BUDDY_MAN_ADD_ROSTER_ENTRY.call(c, 0x0026_2ba0)?;
                    c.g[V1][0] = Addr(sp(c).wrapping_add(0x20)).lw(c);
                    let not_full = c.g[V1][0] != 2;
                    c.g[V0][0] = 2;
                    c.g[A1][0] = RODATA_PAGE;
                    pc = if not_full { 0x0026_2ca0 } else { 0x0026_2bb0 };
                }
                0x0026_2bb0 => {
                    c.cycles += 2;
                    c.g[S0][0] = 0;
                    pc = 0x0026_2bbc;
                }
                0x0026_2bb8 => {
                    c.cycles += 1;
                    c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                    pc = 0x0026_2bbc;
                }
                0x0026_2bbc => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0];
                    callee::BUDDY_MAN_GET_ROSTER_COUNT.call(c, 0x0026_2bc4)?;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let done = c.g[V0][0] == 0;
                    c.g[A0][0] = c.g[S2][0];
                    pc = if done { 0x0026_2be8 } else { 0x0026_2bd0 };
                }
                0x0026_2bd0 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S0][0];
                    callee::BUDDY_IS_TEMP_AT.call(c, 0x0026_2bd8)?;
                    let not_temp = c.g[V0][0] == 0;
                    c.g[A1][0] = c.g[S0][0];
                    if not_temp {
                        if back_edge_unwinds(c, 0x0026_2bb8) {
                            return Ok(());
                        }
                        pc = 0x0026_2bb8;
                    } else {
                        pc = 0x0026_2be0;
                    }
                }
                0x0026_2be0 => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S2][0];
                    callee::BUDDY_MAN_REMOVE_TEMP_ENTRY_AT.call(c, 0x0026_2be8)?;
                    pc = 0x0026_2be8;
                }
                0x0026_2be8 => {
                    c.cycles += 31;
                    c.g[A3][0] = c.g[S1][0];
                    c.g[T0][0] = 0;
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A2][0] = 2;
                    c.g[S0][0] = 0x108;
                    callee::BUDDY_MAN_ADD_ROSTER_ENTRY.call(c, 0x0026_2c04)?;
                    c.g[S1][0] = Addr(gp_8(c, LOBBY_INSTANCE_GP)).lw(c);
                    c.g[A1][0] = sx(NET_EVENT_TAG);
                    c.g[A0][0] = 8;
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_2c20)?;
                    c.g[S3][0] = c.g[V0][0];
                    Addr(r32(c, S3)).sw(c, c.g[S0][0]);
                    c.g[V0][0] = sx(NET_EVENT_VTABLE);
                    c.g[A1][0] = sx(STL_BLOCK_TAG);
                    Addr(r32(c, S3).wrapping_add(4)).sw(c, c.g[V0][0]);
                    c.g[A0][0] = 0xc;
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    c.g[V0][0] = Addr(r32(c, S1).wrapping_add(LOBBY_MSG_LIST)).lw(c);
                    Addr(sp(c).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_2c54)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                    if c.g[V0][0] != 0 {
                        Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S3][0]);
                    }
                    pc = 0x0026_2c64;
                }
                0x0026_2c64 => {
                    c.cycles += 10;
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
                    Addr(r32(c, A1)).sw(c, c.g[V0][0]);
                    c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                    Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                    Addr(r32(c, A0)).sw(c, c.g[A1][0]);
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
                    Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
                    Addr(sp(c)).sw(c, c.g[A1][0]);
                    pc = 0x0026_2c9c;
                }
                0x0026_2c8c => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S2][0];
                    callee::BUDDY_IS_BLOCKED_AT.call(c, 0x0026_2c94)?;
                    let blocked = c.g[V0][0] != 0;
                    Frame { size: 0xd0 }.restore(c, S0, 0xc0);
                    if blocked {
                        pc = 0x0026_2df4;
                    } else {
                        pc = 0x0026_2c9c;
                    }
                }
                0x0026_2c9c => {
                    c.cycles += 1;
                    c.g[A1][0] = RODATA_PAGE;
                    pc = 0x0026_2ca0;
                }
                0x0026_2ca0 => {
                    c.cycles += 41;
                    c.g[A1][0] = sx(r32(c, A1).wrapping_add(0xec0));
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    c.g[A0][0] = 0x40;
                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_2cb4)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[V0][0] = sx(CHALLENGER_VTABLE);
                    Addr(r32(c, S0).wrapping_add(0x3c)).sw(c, c.g[V0][0]);
                    call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0026_2cd0)?;
                    c.g[A1][0] = Addr(sp(c).wrapping_add(0xe0)).lw(c);
                    c.g[A0][0] = sx(r32(c, S0).wrapping_add(4));
                    call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0026_2cdc)?;
                    c.g[A1][0] = Addr(r32(c, S2).wrapping_add(BUDDY_CHALLENGERS_END)).lw(c);
                    c.g[A3][0] = sx(r32(c, S2).wrapping_add(BUDDY_CHALLENGERS_VEC));
                    c.g[A0][0] = Addr(r32(c, S2).wrapping_add(BUDDY_CHALLENGERS_CAP)).lw(c);
                    c.g[A2][0] = sx(sp(c).wrapping_add(0x24));
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0x28)).lw(c);
                    Addr(r32(c, S0).wrapping_add(0xc)).sw(c, c.g[S5][0]);
                    Addr(r32(c, S0).wrapping_add(0x10)).sw(c, c.g[S6][0]);
                    Addr(r32(c, S0).wrapping_add(0x14)).sw(c, c.g[S7][0]);
                    Addr(r32(c, S0).wrapping_add(0x18)).sw(c, c.g[FP][0]);
                    Addr(r32(c, S0).wrapping_add(8)).sw(c, c.g[V0][0]);
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0x2c)).lw(c);
                    Addr(r32(c, S0).wrapping_add(0x1c)).sw(c, c.g[V0][0]);
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0xd0)).lw(c);
                    Addr(r32(c, S0).wrapping_add(0x20)).sw(c, c.g[V0][0]);
                    c.g[V1][0] = Addr(sp(c).wrapping_add(0xd8)).lw(c);
                    Addr(r32(c, S0).wrapping_add(0x24)).sw(c, c.g[V1][0]);
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0xe8)).lw(c);
                    Addr(r32(c, S0).wrapping_add(0x2c)).sw(c, c.g[V0][0]);
                    c.g[V1][0] = Addr(sp(c).wrapping_add(0xf0)).lw(c);
                    Addr(r32(c, S0).wrapping_add(0x30)).sw(c, c.g[V1][0]);
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0xf8)).lw(c);
                    Addr(r32(c, S0).wrapping_add(0x34)).sw(c, c.g[V0][0]);
                    c.g[V1][0] = Addr(sp(c).wrapping_add(0x100)).lw(c);
                    Addr(r32(c, S0).wrapping_add(0x28)).sw(c, c.g[V1][0]);
                    let at_cap = c.g[A1][0] == c.g[A0][0];
                    Addr(sp(c).wrapping_add(0x24)).sw(c, c.g[S0][0]);
                    pc = if at_cap { 0x0026_2d60 } else { 0x0026_2d44 };
                }
                0x0026_2d44 => {
                    c.cycles += 3;
                    c.g[A0][0] = Addr(r32(c, A3).wrapping_add(8)).lw(c);
                    if c.g[A0][0] != 0 {
                        Addr(r32(c, A0)).sw(c, c.g[S0][0]);
                    }
                    pc = 0x0026_2d50;
                }
                0x0026_2d50 => {
                    c.cycles += 4;
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(BUDDY_CHALLENGERS_END)).lw(c);
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(4));
                    Addr(r32(c, S2).wrapping_add(BUDDY_CHALLENGERS_END)).sw(c, c.g[V0][0]);
                    pc = 0x0026_2d68;
                }
                0x0026_2d60 => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[A3][0];
                    callee::BUDDY_MAN_CHALLENGER_VECTOR_INSERT.call(c, 0x0026_2d68)?;
                    pc = 0x0026_2d68;
                }
                0x0026_2d68 => {
                    c.cycles += 25;
                    c.g[S0][0] = Addr(gp_8(c, LOBBY_INSTANCE_GP)).lw(c);
                    c.g[A1][0] = sx(NET_EVENT_TAG);
                    c.g[A0][0] = 8;
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_2d84)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[V1][0] = 0xec;
                    Addr(r32(c, S1)).sw(c, c.g[V1][0]);
                    c.g[V0][0] = sx(NET_EVENT_VTABLE);
                    Addr(r32(c, S1).wrapping_add(4)).sw(c, c.g[V0][0]);
                    c.g[A1][0] = sx(STL_BLOCK_TAG);
                    c.g[A0][0] = 0xc;
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    c.g[V0][0] = Addr(r32(c, S0).wrapping_add(LOBBY_MSG_LIST)).lw(c);
                    Addr(sp(c).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_2dbc)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                    if c.g[V0][0] != 0 {
                        Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S1][0]);
                    }
                    pc = 0x0026_2dcc;
                }
                0x0026_2dcc => {
                    c.cycles += 9;
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
                    Addr(r32(c, A1)).sw(c, c.g[V0][0]);
                    c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                    Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                    Addr(r32(c, A0)).sw(c, c.g[A1][0]);
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
                    Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
                    Addr(sp(c)).sw(c, c.g[A1][0]);
                    pc = 0x0026_2df0;
                }
                0x0026_2df0 => {
                    c.cycles += 1;
                    let frame = Frame { size: 0xd0 };
                    frame.restore(c, S0, 0xc0);
                    pc = 0x0026_2df4;
                }
                0x0026_2df4 => {
                    c.cycles += 11;
                    let frame = Frame { size: 0xd0 };
                    frame.restore(c, S1, 0xb0);
                    frame.restore(c, S2, 0xa0);
                    frame.restore(c, S3, 0x90);
                    frame.restore(c, S4, 0x80);
                    frame.restore(c, S5, 0x70);
                    frame.restore(c, S6, 0x60);
                    frame.restore(c, S7, 0x50);
                    frame.restore(c, FP, 0x40);
                    frame.restore_ra(c, 0x30);
                    frame.close(c);
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0026_2af0, 0x0026_2e20);
                    return Ok(());
                }
            }
        }
    })
}

/// `void BuddyMan_AddMessage(BuddyMan* self, char* name, char* text,
/// char* date)` (0x261cd0): store a message from `name`. A sender that is not
/// a buddy, not blocked and not temporary is added as temporary; when the
/// temporary list is full the first temporary entry is removed, `name` added
/// again and a 0x108 event posted to the lobby list (`lobby + 0xf0`). Then a
/// 16-byte message record (`name`, `text`, `date`) is appended to the message
/// vector. The temporary scan's back edge 0x261d80 is a resume head.
pub fn buddy_man_add_message(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0026_1cd0 => {
                    c.cycles += 18;
                    let frame = Frame::open(c, 0xd0);
                    frame.save(c, S2, 0xa0);
                    frame.save(c, S5, 0x70);
                    frame.save(c, FP, 0x40);
                    frame.save(c, S4, 0x80);
                    frame.save(c, S0, 0xc0);
                    frame.save(c, S1, 0xb0);
                    frame.save(c, S3, 0x90);
                    frame.save(c, S6, 0x60);
                    frame.save(c, S7, 0x50);
                    frame.save_ra(c, 0x30);
                    c.g[S2][0] = c.g[A0][0];
                    c.g[S5][0] = c.g[A1][0];
                    c.g[FP][0] = c.g[A2][0];
                    Addr(sp(c).wrapping_add(0x28)).sw(c, c.g[A3][0]);
                    call_ptr(c, callee::BUDDY_MAN_IS_BUDDY, 0x0026_1d10)?;
                    let is_buddy = c.g[V0][0] != 0;
                    c.g[S4][0] = sx(sp(c).wrapping_add(0x24));
                    pc = if is_buddy { 0x0026_1e44 } else { 0x0026_1d18 };
                }
                0x0026_1d18 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[S5][0];
                    call_ptr(c, callee::BUDDY_MAN_IS_BLOCKED, 0x0026_1d24)?;
                    let blocked = c.g[V0][0] != 0;
                    c.g[V0][0] = RODATA_PAGE;
                    pc = if blocked { 0x0026_1e48 } else { 0x0026_1d2c };
                }
                0x0026_1d2c => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[S5][0];
                    call_ptr(c, callee::BUDDY_MAN_IS_TEMP.addr, 0x0026_1d38)?;
                    let temp = c.g[V0][0] != 0;
                    c.g[V0][0] = RODATA_PAGE;
                    pc = if temp { 0x0026_1e48 } else { 0x0026_1d40 };
                }
                0x0026_1d40 => {
                    c.cycles += 11;
                    c.g[A3][0] = sx(sp(c).wrapping_add(0x20));
                    c.g[A0][0] = c.g[S2][0];
                    c.g[S3][0] = c.g[A3][0];
                    c.g[A1][0] = c.g[S5][0];
                    c.g[A2][0] = 2;
                    c.g[T0][0] = 0;
                    callee::BUDDY_MAN_ADD_ROSTER_ENTRY.call(c, 0x0026_1d5c)?;
                    c.g[V1][0] = Addr(sp(c).wrapping_add(0x20)).lw(c);
                    let failed = c.g[V1][0] != 2;
                    c.g[V0][0] = RODATA_PAGE;
                    pc = if failed { 0x0026_1e48 } else { 0x0026_1d6c };
                }
                0x0026_1d6c => {
                    c.cycles += 5;
                    c.g[S0][0] = 0;
                    c.g[S1][0] = RODATA_PAGE;
                    c.g[S6][0] = RODATA_PAGE;
                    c.g[S7][0] = RODATA_PAGE;
                    pc = 0x0026_1d84;
                }
                0x0026_1d80 => {
                    c.cycles += 1;
                    c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                    pc = 0x0026_1d84;
                }
                0x0026_1d84 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0];
                    callee::BUDDY_MAN_GET_ROSTER_COUNT.call(c, 0x0026_1d8c)?;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let done = c.g[V0][0] == 0;
                    c.g[A0][0] = c.g[S2][0];
                    pc = if done { 0x0026_1db0 } else { 0x0026_1d98 };
                }
                0x0026_1d98 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, callee::BUDDY_IS_TEMP_AT.addr, 0x0026_1da0)?;
                    let not_temp = c.g[V0][0] == 0;
                    c.g[A1][0] = c.g[S0][0];
                    if not_temp {
                        if back_edge_unwinds(c, 0x0026_1d80) {
                            return Ok(());
                        }
                        pc = 0x0026_1d80;
                    } else {
                        pc = 0x0026_1da8;
                    }
                }
                0x0026_1da8 => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S2][0];
                    callee::BUDDY_MAN_REMOVE_TEMP_ENTRY_AT.call(c, 0x0026_1db0)?;
                    pc = 0x0026_1db0;
                }
                0x0026_1db0 => {
                    // s1/s6/s7 hold `RODATA_PAGE` (set at 0x261d6c).
                    c.cycles += 28;
                    c.g[A3][0] = c.g[S3][0];
                    c.g[T0][0] = 0;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[S5][0];
                    c.g[A2][0] = 2;
                    c.g[S0][0] = 0x108;
                    callee::BUDDY_MAN_ADD_ROSTER_ENTRY.call(c, 0x0026_1dcc)?;
                    c.g[A1][0] = sx(r32(c, S1).wrapping_add(0x488));
                    c.g[A0][0] = 8;
                    c.g[S1][0] = Addr(gp_8(c, LOBBY_INSTANCE_GP)).lw(c);
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_1de4)?;
                    c.g[S3][0] = c.g[V0][0];
                    c.g[A1][0] = sx(r32(c, S7).wrapping_add(0x4a8));
                    c.g[V0][0] = sx(r32(c, S6).wrapping_add(0x12b0));
                    Addr(r32(c, S3)).sw(c, c.g[S0][0]);
                    Addr(r32(c, S3).wrapping_add(4)).sw(c, c.g[V0][0]);
                    c.g[A0][0] = 0xc;
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    c.g[V0][0] = Addr(r32(c, S1).wrapping_add(LOBBY_MSG_LIST)).lw(c);
                    Addr(sp(c).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_1e10)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                    if c.g[V0][0] != 0 {
                        Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S3][0]);
                    }
                    pc = 0x0026_1e20;
                }
                0x0026_1e20 => {
                    c.cycles += 9;
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
                    Addr(r32(c, A1)).sw(c, c.g[V0][0]);
                    c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                    Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                    Addr(r32(c, A0)).sw(c, c.g[A1][0]);
                    c.g[V0][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
                    Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
                    Addr(sp(c)).sw(c, c.g[A1][0]);
                    pc = 0x0026_1e44;
                }
                0x0026_1e44 => {
                    c.cycles += 1;
                    c.g[V0][0] = RODATA_PAGE;
                    pc = 0x0026_1e48;
                }
                0x0026_1e48 => {
                    c.cycles += 23;
                    c.g[A1][0] = sx(r32(c, V0).wrapping_add(0xe98));
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    c.g[A0][0] = 0x10;
                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_1e5c)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V1][0] = 0x47_0000;
                    c.g[V0][0] = sx(MESSAGE_VTABLE);
                    c.g[A1][0] = c.g[S5][0];
                    c.g[A0][0] = c.g[S0][0];
                    Addr(r32(c, S0).wrapping_add(0xc)).sw(c, c.g[V0][0]);
                    call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0026_1e78)?;
                    c.g[A1][0] = c.g[FP][0];
                    c.g[A0][0] = sx(r32(c, S0).wrapping_add(4));
                    call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0026_1e84)?;
                    c.g[A1][0] = Addr(sp(c).wrapping_add(0x28)).lw(c);
                    c.g[A0][0] = sx(r32(c, S0).wrapping_add(8));
                    call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0026_1e90)?;
                    c.g[A1][0] = Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_END)).lw(c);
                    c.g[A0][0] = sx(r32(c, S2).wrapping_add(BUDDY_MESSAGES_VEC));
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_CAP)).lw(c);
                    let at_cap = c.g[A1][0] == c.g[V0][0];
                    Addr(sp(c).wrapping_add(0x24)).sw(c, c.g[S0][0]);
                    pc = if at_cap { 0x0026_1ec0 } else { 0x0026_1ea4 };
                }
                0x0026_1ea4 => {
                    c.cycles += 3;
                    c.g[A0][0] = Addr(r32(c, A0).wrapping_add(8)).lw(c);
                    if c.g[A0][0] != 0 {
                        Addr(r32(c, A0)).sw(c, c.g[S0][0]);
                    }
                    pc = 0x0026_1eb0;
                }
                0x0026_1eb0 => {
                    c.cycles += 4;
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_END)).lw(c);
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(4));
                    Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_END)).sw(c, c.g[V0][0]);
                    pc = 0x0026_1ec8;
                }
                0x0026_1ec0 => {
                    c.cycles += 2;
                    c.g[A2][0] = c.g[S4][0];
                    call_ptr(c, callee::BUDDY_MAN_MESSAGE_VECTOR_INSERT, 0x0026_1ec8)?;
                    pc = 0x0026_1ec8;
                }
                0x0026_1ec8 => {
                    c.cycles += 12;
                    let frame = Frame { size: 0xd0 };
                    frame.restore(c, S0, 0xc0);
                    frame.restore(c, S1, 0xb0);
                    frame.restore(c, S2, 0xa0);
                    frame.restore(c, S3, 0x90);
                    frame.restore(c, S4, 0x80);
                    frame.restore(c, S5, 0x70);
                    frame.restore(c, S6, 0x60);
                    frame.restore(c, S7, 0x50);
                    frame.restore(c, FP, 0x40);
                    frame.restore_ra(c, 0x30);
                    frame.close(c);
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0026_1cd0, 0x0026_1ef8);
                    return Ok(());
                }
            }
        }
    })
}

/// `BuddyMan_OnConnectEventThunk` (0x268f18): the connection callback
/// `BuddyMan_Connect` hands to `BuddyApi_Connect`.
pub(crate) const BUDDY_MAN_ON_CONNECT_EVENT_THUNK: u32 = 0x0026_8f18;

/// `void BuddyMan_Connect(BuddyMan* self, char* name, int idx, char* a3,
/// char* a4, char* a5)` (0x261248): create the buddy API if self+0xC8 is
/// empty, copy name/a3/a4 into the object, build the two BXStrings and
/// register with the session at self+0xC8. 16 (+11) + 68 cycles plus the
/// calls.
pub fn buddy_man_connect(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x90);
        'have_api: {
            c.cycles += 16;
            frame.save(c, S0, 0x80);
            frame.save(c, S1, 0x70);
            c.g[S0][0] = c.g[A3][0];
            frame.save(c, S2, 0x60);
            c.g[S1][0] = c.g[A0][0];
            frame.save(c, S3, 0x50);
            c.g[S2][0] = c.g[T1][0];
            frame.save(c, S4, 0x40);
            c.g[S3][0] = c.g[T0][0];
            frame.save(c, S5, 0x30);
            c.g[S4][0] = c.g[A2][0];
            frame.save_ra(c, 0x20);
            c.g[V0][0] = Addr(r32(c, S1).wrapping_add(0xc8)).lw(c);
            let has_api = c.g[V0][0] != 0;
            c.g[S5][0] = c.g[A1][0];
            if has_api {
                break 'have_api;
            }
            c.cycles += 11;
            c.g[A1][0] = c.g[S2][0];
            callee::BUDDY_MAN_CREATE_API.call(c, 0x0026_1290)?;
            callee::LOBBY_MAN_GET_LANGUAGE.call(c, 0x0026_1298)?;
            c.g[A2][0] = 0x7373_7833;
            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc8)).lw(c);
            c.g[A3][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S2][0];
            c.g[T0][0] = 0;
            call_ptr(c, callee::BUDDY_API_CONFIG, 0x0026_12b4)?;
        }
        c.cycles += 68;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[S5][0];
        call_ptr(c, callee::STRCPY_2, 0x0026_12c0)?;
        Addr(r32(c, S1).wrapping_add(0x40)).sw(c, c.g[S4][0]);
        c.g[A0][0] = sx(r32(c, S1).wrapping_add(0x44));
        c.g[A1][0] = c.g[S0][0];
        call_ptr(c, callee::STRCPY_2, 0x0026_12d0)?;
        c.g[A0][0] = sx(r32(c, S1).wrapping_add(0x64));
        c.g[A1][0] = c.g[S3][0];
        call_ptr(c, callee::STRCPY_2, 0x0026_12dc)?;
        c.g[V1][0] = Addr(r32(c, GP).wrapping_add(0xda0)).lw(c);
        c.g[V0][0] = 1;
        c.g[AT][0] = 0x41f0_0000;
        c.mtc1(1, 0);
        c.g[A0][0] = c.g[SP][0];
        Addr(r32(c, S1).wrapping_add(0xd0)).sw(c, 0);
        c.g[A1][0] = c.g[S0][0];
        Addr(r32(c, S1).wrapping_add(0xdc)).sw(c, 0);
        Addr(r32(c, S1).wrapping_add(0xe0)).sw(c, 0);
        Addr(frame.at(c, 0)).sw(c, c.g[V1][0]);
        c.swc1(0, r32(c, S1).wrapping_add(0xd4));
        Addr(r32(c, S1).wrapping_add(0xd8)).sw(c, c.g[V0][0]);
        call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0026_1310)?;
        c.g[A1][0] = sx(0x004a_3330);
        c.g[A0][0] = c.g[SP][0];
        call_ptr(c, callee::C_BX_STRING_APPEND_CSTR, 0x0026_1320)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = c.g[S3][0];
        call_ptr(c, callee::C_BX_STRING_APPEND_CSTR, 0x0026_132c)?;
        c.g[V1][0] = Addr(r32(c, GP).wrapping_add(0xda0)).lw(c);
        c.g[S0][0] = sx(frame.at(c, 0x10));
        c.g[A1][0] = sx(0x004a_3338);
        c.g[A0][0] = c.g[S0][0];
        Addr(frame.at(c, 0x10)).sw(c, c.g[V1][0]);
        call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0026_1348)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S2][0];
        call_ptr(c, callee::C_BX_STRING_APPEND_CSTR, 0x0026_1354)?;
        c.g[A1][0] = c.g[S2][0];
        c.g[A0][0] = sx(r32(c, S1).wrapping_add(0xec));
        call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0026_1360)?;
        c.g[T1][0] = Addr(frame.at(c, 0x10)).lw(c);
        c.g[T2][0] = sx(BUDDY_MAN_ON_CONNECT_EVENT_THUNK);
        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc8)).lw(c);
        c.g[T3][0] = c.g[S1][0];
        c.g[T0][0] = Addr(frame.at(c, 0)).lw(c);
        c.g[A2][0] = c.g[S4][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A3][0] = 0x1e;
        call_ptr(c, callee::BUDDY_API_CONNECT, 0x0026_1388)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = 2;
        call_ptr(c, callee::C_BX_STRING_DTOR, 0x0026_1394)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        call_ptr(c, callee::C_BX_STRING_DTOR, 0x0026_13a0)?;
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore(c, S5, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_ClearChallengeLock(LobbyMan* self, int type)` (0x25f740):
/// in state 0 (lobby down) return at once. In state 0x19 (challenge
/// locked) set the challenge timer at +0xE0 to 20.0f, build a `PERS=*`
/// tag string in a 0x100-byte stack buffer whose first byte is cleared
/// (`TagFieldSetString`),
/// send it as a `'chal'` request on the lobby API at +0x54
/// (`LobbyApi_Send`) and set the state to 1. Then, when `type` is
/// non-zero, post an 8-byte event of that kind to the list at +0xF0.
/// 9 (+3+19 / +2+22+9) + 6 cycles plus the calls.
pub fn lobby_man_clear_challenge_lock(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x140);
        'done: {
            c.cycles += 9;
            frame.save(c, S1, 0x120);
            frame.save(c, S2, 0x110);
            c.g[S1][0] = c.g[A0][0];
            frame.save(c, S0, 0x130);
            frame.save_ra(c, 0x100);
            c.g[V1][0] = Addr(r32(c, S1)).lw(c);
            let state_zero = c.g[V1][0] == 0;
            c.g[S2][0] = c.g[A1][0];
            if state_zero {
                break 'done;
            }
            'cleared: {
                c.cycles += 3;
                c.g[V0][0] = 0x19;
                let not_locked = c.g[V1][0] != c.g[V0][0];
                c.g[A2][0] = LOBBY_STRINGS_PAGE;
                if not_locked {
                    break 'cleared;
                }
                c.cycles += 19;
                c.g[AT][0] = 0x41a0_0000;
                c.mtc1(1, 0);
                c.g[A3][0] = sx(0x004a_3218);
                c.g[A0][0] = c.g[SP][0];
                c.swc1(0, r32(c, S1).wrapping_add(0xe0));
                c.g[A2][0] = sx(0x004a_3108);
                Addr(frame.at(c, 0)).sb(c, 0);
                c.g[A1][0] = 0x100;
                call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_f798)?;
                c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x54)).lw(c);
                c.g[A1][0] = 0x6368_616c;
                c.g[A2][0] = c.g[SP][0];
                c.g[A3][0] = 0;
                c.g[T0][0] = 0;
                call_ptr(c, callee::LOBBY_API_ADD_REQUEST, 0x0025_f7b4)?;
                c.g[V1][0] = 1;
                Addr(r32(c, S1)).sw(c, c.g[V1][0]);
            }
            c.cycles += 2;
            let no_type = c.g[S2][0] == 0;
            c.g[A1][0] = RODATA_PAGE;
            if no_type {
                break 'done;
            }
            {
                c.cycles += 22;
                c.g[A0][0] = 8;
                c.g[A1][0] = sx(NET_EVENT_TAG);
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_f7d8)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[V1][0] = Addr(r32(c, S1).wrapping_add(0xf0)).lw(c);
                c.g[V0][0] = RODATA_PAGE;
                Addr(r32(c, S0)).sw(c, c.g[S2][0]);
                c.g[V0][0] = sx(NET_EVENT_VTABLE);
                c.g[A1][0] = RODATA_PAGE;
                Addr(r32(c, S0).wrapping_add(4)).sw(c, c.g[V0][0]);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
                Addr(frame.at(c, 0x10)).sw(c, c.g[V1][0]);
                c.g[A0][0] = 0xc;
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_f80c)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                if c.g[V0][0] != 0 {
                    Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S0][0]);
                }
            }
            c.cycles += 9;
            c.g[V0][0] = Addr(frame.at(c, 0x10)).lw(c);
            Addr(r32(c, A1)).sw(c, c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A0)).sw(c, c.g[A1][0]);
            c.g[V0][0] = Addr(frame.at(c, 0x10)).lw(c);
            Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
            Addr(frame.at(c, 0)).sw(c, c.g[A1][0]);
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x130);
        frame.restore(c, S1, 0x120);
        frame.restore(c, S2, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_OnChalReply(LobbyMan* self, int* msg)` (0x25f8a0): the
/// reply to a challenge request. Read the `MODE` tag of the reply into a
/// 16-byte buffer. With an error code in msg[2]: in state 0x15 (challenge
/// sent) set the state to 1, send the abort (`LobbyMan_SendAbortChal`)
/// and post a kind-0x102 event carrying the code; in any other state do
/// nothing. With msg[2] == 0, by mode: `chal` in state 0x15 sends the lock
/// (`LobbyMan_SendLockChal(self, peer, 0x18)`, `peer` the name pointer at
/// self+0x98); `idle` does nothing;
/// `play` in state 0x15 locks the challenge (state 0x18, the timers at
/// +0xE0 and gp+0x2064 set to 20.0f); anything else does nothing.
/// 20 (+3+30 / +6+4+6 / +5+5+4+6) + 5 cycles plus the calls.
pub fn lobby_man_on_chal_reply(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x70);
        'out: {
            'mid: {
                'have_code: {
                    c.cycles += 20;
                    frame.save(c, S0, 0x60);
                    frame.save(c, S2, 0x40);
                    c.g[S0][0] = c.g[A0][0];
                    frame.save(c, S1, 0x50);
                    c.g[S2][0] = c.g[A1][0];
                    frame.save_ra(c, 0x30);
                    c.g[A1][0] = sx(0x004a_3220);
                    c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                    call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_f8cc)?;
                    c.g[A3][0] = sx(0x004a_2f40);
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0x10;
                    call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_f8e4)?;
                    c.g[V1][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                    let code_zero = c.g[V1][0] == 0;
                    c.g[V0][0] = 0x15;
                    if code_zero {
                        break 'have_code;
                    }
                    c.cycles += 3;
                    c.g[V1][0] = Addr(r32(c, S0)).lw(c);
                    if c.g[V1][0] != c.g[V0][0] {
                        break 'out;
                    }
                    {
                        c.cycles += 30;
                        c.g[V0][0] = 1;
                        c.g[A0][0] = c.g[S0][0];
                        Addr(r32(c, S0)).sw(c, c.g[V0][0]);
                        callee::LOBBY_MAN_SEND_ABORT_CHAL.call(c, 0x0025_f90c)?;
                        c.g[A1][0] = sx(NET_EVENT_TAG);
                        c.g[A0][0] = 0xc;
                        c.g[A2][0] = 0x2000_0000;
                        c.g[A3][0] = 0;
                        call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_f924)?;
                        c.g[S1][0] = c.g[V0][0];
                        c.g[A0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                        c.g[V0][0] = RODATA_PAGE;
                        c.g[A2][0] = Addr(r32(c, S0).wrapping_add(0xf0)).lw(c);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1290));
                        c.g[V1][0] = 0x102;
                        Addr(r32(c, S1).wrapping_add(8)).sw(c, c.g[A0][0]);
                        c.g[A1][0] = RODATA_PAGE;
                        Addr(r32(c, S1)).sw(c, c.g[V1][0]);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
                        Addr(r32(c, S1).wrapping_add(4)).sw(c, c.g[V0][0]);
                        c.g[A0][0] = 0xc;
                        Addr(frame.at(c, 0x20)).sw(c, c.g[A2][0]);
                        c.g[A3][0] = 0;
                        c.g[A2][0] = 0x2000_0000;
                        call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_f964)?;
                        c.g[A1][0] = c.g[V0][0];
                        c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                        if c.g[V0][0] != 0 {
                            Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S1][0]);
                        }
                    }
                    c.cycles += 10;
                    c.g[V0][0] = Addr(frame.at(c, 0x20)).lw(c);
                    Addr(r32(c, A1)).sw(c, c.g[V0][0]);
                    c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                    Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                    Addr(r32(c, A0)).sw(c, c.g[A1][0]);
                    c.g[V0][0] = Addr(frame.at(c, 0x20)).lw(c);
                    Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
                    Addr(frame.at(c, 0x10)).sw(c, c.g[A1][0]);
                    break 'mid;
                }
                'cmp1: {
                    c.cycles += 6;
                    c.g[A1][0] = sx(0x004a_3228);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, callee::STRCMP, 0x0025_f9ac)?;
                    if c.g[V0][0] != 0 {
                        c.g[A1][0] = LOBBY_STRINGS_PAGE;
                        break 'cmp1;
                    }
                    c.cycles += 4;
                    c.g[V1][0] = Addr(r32(c, S0)).lw(c);
                    c.g[V0][0] = 0x15;
                    if c.g[V1][0] != c.g[V0][0] {
                        break 'out;
                    }
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A2][0] = 0x18;
                    c.g[A1][0] = Addr(r32(c, A0).wrapping_add(0x98)).lw(c);
                    callee::LOBBY_MAN_SEND_LOCK_CHAL.call(c, 0x0025_f9d4)?;
                    break 'out;
                }
                c.cycles += 5;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3230));
                call_ptr(c, callee::STRCMP, 0x0025_f9e8)?;
                let second_equal = c.g[V0][0] == 0;
                c.g[A0][0] = c.g[SP][0];
                if second_equal {
                    break 'mid;
                }
                c.cycles += 5;
                c.g[A1][0] = sx(0x004a_3238);
                call_ptr(c, callee::STRCMP, 0x0025_f9fc)?;
                if c.g[V0][0] != 0 {
                    break 'out;
                }
                c.cycles += 4;
                c.g[V1][0] = Addr(r32(c, S0)).lw(c);
                c.g[V0][0] = 0x15;
                if c.g[V1][0] != c.g[V0][0] {
                    break 'out;
                }
                c.cycles += 6;
                c.g[AT][0] = 0x41a0_0000;
                c.mtc1(1, 0);
                c.g[V0][0] = 0x18;
                Addr(r32(c, S0)).sw(c, c.g[V0][0]);
                c.swc1(0, r32(c, S0).wrapping_add(0xe0));
                c.swc1(0, r32(c, GP).wrapping_add(0x2064));
            }
            c.cycles += 1;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// `void BuddyMan_OnMessageReceived(BuddyMan* self, int* msg)` (0x261a28):
/// a private message arrived. Read the `TYPE` and `USER` tags of the
/// message (default `"Not Present"`); if the sender is blocked
/// (`BuddyMan_IsBlocked`), drop the message. Otherwise read `SUBJ` and
/// `BODY` (joined into one text), format the `TIME` tag as
/// `"%02d/%02d/%02d, %02d:%02d GMT"`, store the message
/// (`BuddyMan_AddMessage`), and when 31 or more stored messages are from
/// that sender (`BuddyMan_CountMessagesFrom`) delete the first of them
/// (`BuddyMan_GetMessage`/`strcmp`/`BuddyMan_DeleteMessageAt`); then post
/// a kind-0x109 event to the lobby list. 38 (+60+6+2+…) + 21 + 10 + 10
/// cycles plus the calls; the scan checks events at its head 0x261BD0.
pub fn buddy_man_on_message_received(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x1230);
        'epilogue: {
            c.cycles += 38;
            frame.save(c, S0, 0x1220);
            frame.save(c, S2, 0x1200);
            c.g[S0][0] = c.g[A1][0];
            frame.save(c, S3, 0x11f0);
            c.g[S2][0] = c.g[A0][0];
            frame.save(c, S4, 0x11e0);
            c.g[A1][0] = sx(0x004a_3358);
            frame.save(c, S1, 0x1210);
            frame.save(c, S5, 0x11d0);
            frame.save(c, S6, 0x11c0);
            frame.save(c, S7, 0x11b0);
            frame.save_ra(c, 0x11a0);
            c.g[A0][0] = Addr(r32(c, S0).wrapping_add(0xc)).lw(c);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0026_1a68)?;
            c.g[V1][0] = RODATA_PAGE;
            c.g[A1][0] = sx(frame.at(c, 0x1150));
            c.g[S4][0] = sx(0x0048_0e68);
            c.g[A2][0] = 2;
            c.g[A3][0] = c.g[S4][0];
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0026_1a84)?;
            c.g[A0][0] = Addr(r32(c, S0).wrapping_add(0xc)).lw(c);
            c.g[A1][0] = sx(0x004a_3360);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0026_1a94)?;
            c.g[S3][0] = sx(frame.at(c, 0x10d0));
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S3][0];
            c.g[A2][0] = 0x40;
            c.g[A3][0] = c.g[S4][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0026_1aac)?;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = c.g[S3][0];
            call_ptr(c, callee::BUDDY_MAN_IS_BLOCKED, 0x0026_1ab8)?;
            if c.g[V0][0] != 0 {
                break 'epilogue;
            }
            'inner: {
                c.cycles += 60;
                c.g[A0][0] = Addr(r32(c, S0).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(0x004a_3368);
                c.g[S6][0] = RODATA_PAGE;
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0026_1ad4)?;
                c.g[S7][0] = RODATA_PAGE;
                c.g[S1][0] = sx(frame.at(c, 0x800));
                c.g[A3][0] = sx(0x004a_2ed0);
                c.g[A2][0] = 0x8cf;
                c.g[A1][0] = c.g[S1][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0026_1af4)?;
                c.g[S5][0] = RODATA_PAGE;
                c.g[A0][0] = Addr(r32(c, S0).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(0x004a_3370);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0026_1b08)?;
                c.g[A1][0] = c.g[SP][0];
                c.g[A3][0] = c.g[S4][0];
                c.g[A2][0] = 0x800;
                c.g[A0][0] = c.g[V0][0];
                callee::TAG_FIELD_GET_STRING_UNESCAPED.call(c, 0x0026_1b1c)?;
                c.g[A1][0] = c.g[SP][0];
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, callee::STRCAT, 0x0026_1b28)?;
                c.g[A0][0] = Addr(r32(c, S0).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(0x004a_3378);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0026_1b38)?;
                c.g[A1][0] = sx(frame.at(c, 0x1180));
                c.g[A2][0] = sx(frame.at(c, 0x1184));
                c.g[A3][0] = sx(frame.at(c, 0x1188));
                c.g[T0][0] = sx(frame.at(c, 0x118c));
                c.g[T1][0] = sx(frame.at(c, 0x1190));
                c.g[T2][0] = sx(frame.at(c, 0x1194));
                c.g[T3][0] = 0;
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_DATE_YMDHMS, 0x0026_1b5c)?;
                c.g[S0][0] = sx(frame.at(c, 0x1110));
                c.g[A2][0] = Addr(frame.at(c, 0x1184)).lw(c);
                c.g[A3][0] = Addr(frame.at(c, 0x1188)).lw(c);
                c.g[A1][0] = sx(0x0048_0e78);
                c.g[T0][0] = Addr(frame.at(c, 0x1180)).lw(c);
                c.g[T1][0] = Addr(frame.at(c, 0x118c)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.g[T2][0] = Addr(frame.at(c, 0x1190)).lw(c);
                call_ptr(c, callee::SPRINTF_2, 0x0026_1b84)?;
                c.g[A2][0] = c.g[S1][0];
                c.g[A3][0] = c.g[S0][0];
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = c.g[S3][0];
                callee::BUDDY_MAN_ADD_MESSAGE.call(c, 0x0026_1b98)?;
                c.g[A1][0] = c.g[S3][0];
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, callee::BUDDY_MAN_COUNT_MESSAGES_FROM, 0x0026_1ba4)?;
                c.g[V0][0] = ((c.g[V0][0] as i64) < 31) as u64;
                let index_small = c.g[V0][0] != 0;
                c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x488));
                if index_small {
                    break 'inner;
                }
                c.cycles += 6;
                c.g[V0][0] = Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_END)).lw(c);
                c.g[V1][0] = Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_BEGIN)).lw(c);
                c.g[V0][0] = sx(r32(c, V0).wrapping_sub(r32(c, V1)));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 2) as u32);
                let vec_empty = c.g[V0][0] == 0;
                c.g[S0][0] = 0;
                if vec_empty {
                    break 'inner;
                }
                c.cycles += 2;
                c.g[A0][0] = c.g[S2][0];
                'scan: loop {
                    'iter: {
                        c.cycles += 4;
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, callee::BUDDY_MAN_GET_MESSAGE.addr, 0x0026_1bd8)?;
                        if c.g[V0][0] == 0 {
                            c.g[V0][0] = Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_END)).lw(c);
                            break 'iter;
                        }
                        c.cycles += 5;
                        c.g[A0][0] = Addr(r32(c, V0)).lw(c);
                        c.g[A1][0] = sx(frame.at(c, 0x10d0));
                        call_ptr(c, callee::STRCMP, 0x0026_1bec)?;
                        if c.g[V0][0] != 0 {
                            c.g[V0][0] = Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_END)).lw(c);
                            break 'iter;
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.g[S2][0];
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, callee::BUDDY_MAN_DELETE_MESSAGE_AT.addr, 0x0026_1c00)?;
                        c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x488));
                        break 'inner;
                    }
                    c.cycles += 7;
                    c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                    c.g[V1][0] = Addr(r32(c, S2).wrapping_add(BUDDY_MESSAGES_BEGIN)).lw(c);
                    c.g[V0][0] = sx(r32(c, V0).wrapping_sub(r32(c, V1)));
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 2) as u32);
                    c.g[V0][0] = (c.g[S0][0] < c.g[V0][0]) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[A0][0] = c.g[S2][0];
                    if more {
                        if event_due(c) {
                            deliver_event_here(c, 0x0026_1bd0);
                        }
                        continue 'scan;
                    }
                    c.cycles += 1;
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x488));
                    break 'inner;
                }
            }
            {
                c.cycles += 21;
                c.g[S1][0] = Addr(gp_8(c, LOBBY_INSTANCE_GP)).lw(c);
                c.g[A0][0] = 8;
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                c.g[S0][0] = 0x109;
                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_1c40)?;
                c.g[S2][0] = c.g[V0][0];
                c.g[A1][0] = sx((c.g[S5][0] as u32).wrapping_add(0x4a8));
                c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_add(0x12b0));
                Addr(r32(c, S2)).sw(c, c.g[S0][0]);
                Addr(r32(c, S2).wrapping_add(4)).sw(c, c.g[V0][0]);
                c.g[A0][0] = 0xc;
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                c.g[V0][0] = Addr(r32(c, S1).wrapping_add(0xf0)).lw(c);
                Addr(frame.at(c, 0x1170)).sw(c, c.g[V0][0]);
                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0026_1c6c)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                if c.g[V0][0] != 0 {
                    Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S2][0]);
                }
            }
            c.cycles += 10;
            c.g[V0][0] = Addr(frame.at(c, 0x1170)).lw(c);
            Addr(r32(c, A1)).sw(c, c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A0)).sw(c, c.g[A1][0]);
            c.g[V0][0] = Addr(frame.at(c, 0x1170)).lw(c);
            Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
            Addr(frame.at(c, 0x1160)).sw(c, c.g[A1][0]);
        }
        c.cycles += 10;
        frame.restore(c, S0, 0x1220);
        frame.restore(c, S1, 0x1210);
        frame.restore(c, S2, 0x1200);
        frame.restore(c, S3, 0x11f0);
        frame.restore(c, S4, 0x11e0);
        frame.restore(c, S5, 0x11d0);
        frame.restore(c, S6, 0x11c0);
        frame.restore(c, S7, 0x11b0);
        frame.restore_ra(c, 0x11a0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Lobby manager (`LobbyMan`) field offsets: one name per offset, shared by
// every port and fixture in this module (the same offsets the merged unit
// `game/dirtysock/tagsunk.rs` uses).

/// Outstanding request handle returned by the lobby API (`+0x40`).
pub(crate) const LOBBY_REQUEST: u32 = 0x40;

/// Lookup-in-progress flag (`+0x44`).
pub(crate) const LOBBY_LOOKUP_PENDING: u32 = 0x44;

/// Lobby API object (`+0x54`).
pub(crate) const LOBBY_API: u32 = 0x54;

/// The room list (`+0x60`): the kind-1 `Lobby_List*`, with the
/// `LobbyMan_OnRoomListChanged` callback, sorted by `LobbyMan_CompareRoomNames`.
pub(crate) const LOBBY_ROOM_LIST: u32 = 0x60;

/// The selected persona's name string (`+0x80`), compared by `LobbyMan_LookupUser`.
pub(crate) const LOBBY_PERSONA_NAME: u32 = 0x80;

/// A float timer (`+0xe0`): `LobbyMan_Update` compares it, `LobbyMan_CancelQuickPlay` clears it.
pub(crate) const LOBBY_TIMER: u32 = 0xe0;

/// Head node of the outbound message list (`+0xf0`).
pub(crate) const LOBBY_MSG_LIST: u32 = 0xf0;

// ---------------------------------------------------------------------------
// Challenge send / cancel.

/// `void LobbyMan_SendChallenge(LobbyMan* self, char* name, int id)`
/// (0x25f4c0): challenge `name`. Records the opponent's name at
/// `self + 0x98`, `id` at `self + 0xa4` and a challenge flag at `+0xb4`,
/// formats "challenge" with the selected track, three option bits of the
/// word at 0x5308d0, the word at 0x534b34, three fields of the local
/// profile at 0x535bc8, the comm version tag and the four words at
/// `self + 0xb8..0xc4`, sends that text as a private message to the
/// opponent and moves the manager to state 0x16. Does nothing while the
/// lobby is down (`*self == 0`).
pub fn lobby_man_send_challenge(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x120);
        frame.save(c, S0, 0x110);
        frame.save(c, FP, 0x90);
        frame.save(c, S1, 0x100);
        let self_ = r32(c, A0);
        c.g[FP][0] = c.g[A0][0];
        frame.save(c, S2, 0xf0);
        frame.save(c, S3, 0xe0);
        frame.save(c, S4, 0xd0);
        frame.save(c, S5, 0xc0);
        frame.save(c, S6, 0xb0);
        frame.save(c, S7, 0xa0);
        frame.save_ra(c, 0x80);
        let state = Addr(self_).lw(c);
        c.g[V0][0] = state;
        c.g[S0][0] = c.g[A2][0];
        if state != 0 {
            c.cycles += 63;
            c.g[V0][0] = 1;
            Addr(self_).off(0xb4).sw(c, 1);
            c.g[A0][0] = sx(self_.wrapping_add(0x98));
            call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0025_f50c)?;
            Addr(self_).off(0xa4).sw(c, c.g[S0][0]);
            c.g[A1][0] = 7;
            let world = (c.g[GP][0] as u32).wrapping_sub(0x848);
            let world = Addr(world).lw(c);
            c.g[V0][0] = world;
            c.g[A0][0] = Addr((world as u32).wrapping_add(0x78)).lw(c);
            call_ptr(c, callee::BE_GET_INTERFACE, 0x0025_f520)?;
            call_ptr(c, callee::BE_GET_BE, 0x0025_f528)?;
            c.g[A1][0] = 0;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::BE_GET_INTERFACE, 0x0025_f534)?;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::BE_NEW_RACE_INT_GET_TRACK.addr, 0x0025_f53c)?;
            let track = c.g[V0][0];
            c.g[A0][0] = 0x530000;
            let flags = Addr(0x0053_08d0).lw(c);
            c.g[S0][0] = flags;
            // The local profile, addressed through `v1`.
            c.g[V1][0] = sx(0x0053_5bc8);
            let profile = r32(c, V1);
            c.g[S2][0] = sx(((flags as u32) as i32 >> 7) as u32);
            c.g[S1][0] = sx(((flags as u32) as i32 >> 6) as u32);
            c.g[A1][0] = 0x530000;
            let comm = Addr((c.g[GP][0] as u32).wrapping_sub(0x238)).lw(c);
            c.g[A0][0] = comm;
            c.g[S6][0] = Addr(0x0053_4b34).lw(c);
            c.g[S5][0] = track;
            c.g[S7][0] = Addr(profile.wrapping_add(0x3c)).lw(c);
            c.g[S0][0] = sx(((flags as u32) as i32 >> 8) as u32);
            c.g[S4][0] = Addr(profile.wrapping_add(0x48)).lb(c);
            c.g[S1][0] &= 1;
            c.g[S3][0] = Addr(profile.wrapping_add(0x4a)).lb(c);
            c.g[S0][0] &= 1;
            callee::C_COMM_SYSTEM_GET_VERSION_TAG.call(c, 0x0025_f580)?;
            let version = c.g[V0][0];
            c.g[S2][0] &= 1;
            let buf = frame.at(c, 0x40);
            c.g[T6][0] = Addr(self_).off(0xbc).lw(c);
            c.g[T5][0] = Addr(self_).off(0xc0).lw(c);
            c.g[T4][0] = Addr(self_).off(0xc4).lw(c);
            c.g[V1][0] = Addr(self_).off(0xb8).lw(c);
            c.g[A0][0] = sx(buf);
            c.g[A3][0] = c.g[S5][0];
            c.g[T0][0] = c.g[S4][0];
            c.g[T1][0] = c.g[S3][0];
            c.g[T2][0] = c.g[S6][0];
            c.g[T3][0] = c.g[S1][0];
            Addr(frame.at(c, 0)).sw(c, c.g[S0][0]);
            Addr(frame.at(c, 8)).sw(c, c.g[S7][0]);
            Addr(frame.at(c, 0x10)).sw(c, c.g[S2][0]);
            Addr(frame.at(c, 0x18)).sw(c, version);
            Addr(frame.at(c, 0x20)).sw(c, c.g[T6][0]);
            Addr(frame.at(c, 0x28)).sw(c, c.g[T5][0]);
            Addr(frame.at(c, 0x30)).sw(c, c.g[T4][0]);
            Addr(frame.at(c, 0x38)).sw(c, c.g[V1][0]);
            c.g[A1][0] = sx(0x0048_08e0);
            c.g[A2][0] = sx(0x0048_0610);
            call_ptr(c, callee::SPRINTF_2, 0x0025_f5e0)?;
            c.g[A1][0] = Addr(self_).off(0x98).lw(c);
            c.g[A0][0] = c.g[FP][0];
            c.g[A2][0] = sx(buf);
            callee::LOBBY_MAN_SEND_PRIVATE_MESSAGE.call(c, 0x0025_f5f0)?;
            Addr(self_).sw(c, 0x16);
            c.g[V0][0] = 0x16;
        }
        c.cycles += 12;
        frame.restore(c, S0, 0x110);
        frame.restore(c, S1, 0x100);
        frame.restore(c, S2, 0xf0);
        frame.restore(c, S3, 0xe0);
        frame.restore(c, S4, 0xd0);
        frame.restore(c, S5, 0xc0);
        frame.restore(c, S6, 0xb0);
        frame.restore(c, S7, 0xa0);
        frame.restore(c, FP, 0x90);
        frame.restore_ra(c, 0x80);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Rank list and room-user accessors.

/// `void LobbyMan_GetRoomUserStats(LobbyMan* self, int index, void* out)`
/// (0x25f288): fill `out` for the room user at `index`: `out + 0` gets the
/// user's word at `+0x34`, `out + 0x10` the `atoi` of its text at `+0x28`,
/// and `out + 4`, `+8`, `+0xc` the first word, the sum of the first three
/// words and the fifth word of the binary stat record (tag text at `+0x38`).
/// With no live session nothing is written; with no user the two fields are
/// zeroed and the stats parse runs on no record.
pub fn lobby_man_get_room_user_stats(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S0, 0x60);
        frame.save(c, S1, 0x50);
        frame.save_ra(c, 0x40);
        let self_ = r32(c, A0);
        c.g[S0][0] = c.g[A2][0];
        let out = r32(c, A2);
        let state = Addr(self_).lw(c);
        c.g[V0][0] = state;
        if state != 0 {
            c.cycles += 5;
            c.g[A0][0] = Addr(self_).off(LOBBY_ROOM_LIST).lw(c);
            call_ptr(c, callee::LOBBY_LIST_GET_AT_3, 0x0025_f2ac)?;
            let entry = c.g[V0][0];
            c.g[A0][0] = entry;
            // The stats record is the tag text at `entry + 0x38`; a null
            // entry, or one whose record address wraps to 0, has none.
            let mut record = sx((entry as u32).wrapping_add(0x38));
            c.g[V1][0] = record;
            let has_record = if entry == 0 {
                false
            } else {
                c.cycles += 2;
                c.g[S1][0] = c.g[V1][0];
                record != 0
            };
            if !has_record {
                c.cycles += 3;
                Addr(out).sw(c, 0);
                c.g[S1][0] = 0;
                Addr(out).off(0x10).sw(c, 0);
                record = 0;
            } else {
                c.cycles += 6;
                let addr_word = Addr((entry as u32).wrapping_add(0x34)).lw(c);
                c.g[V0][0] = addr_word;
                Addr(out).sw(c, addr_word);
                c.g[A0][0] = sx((entry as u32).wrapping_add(0x28));
                call_ptr(c, callee::ATOI.addr, 0x0025_f2d0)?;
                Addr(out).off(0x10).sw(c, c.g[V0][0]);
            }
            c.cycles += 15;
            c.g[A0][0] = record;
            c.g[A1][0] = sx(frame.at(c, 0));
            c.g[A2][0] = 0x40;
            c.g[A3][0] = sx(0x004a_2f30);
            call_ptr(c, callee::TAG_FIELD_GET_BINARY.addr, 0x0025_f2fc)?;
            let first = Addr(frame.at(c, 8)).lw(c);
            let second = Addr(frame.at(c, 0xc)).lw(c);
            let third = Addr(frame.at(c, 0x10)).lw(c);
            let sixth = Addr(frame.at(c, 0x18)).lw(c);
            c.g[A1][0] = first;
            c.g[V0][0] = sx((first as u32).wrapping_add(second as u32));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(third as u32));
            c.g[V1][0] = third;
            c.g[A0][0] = sixth;
            Addr(out).off(4).sw(c, first);
            Addr(out).off(0xc).sw(c, sixth);
            Addr(out).off(8).sw(c, c.g[V0][0]);
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Quick play.

/// `void LobbyMan_CancelQuickPlay(LobbyMan* self)` (0x25eed8): cancel a
/// quick-play search. From state 0x19 an active game setup is aborted with
/// code 2; from any other live state except idle (1) a "quik" lobby request
/// is sent and the reply timer is armed at 20 seconds. The manager returns
/// to state 1 and a 0xE7 notice is posted to the message list.
pub fn lobby_man_cancel_quick_play(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x140);
        frame.save(c, S1, 0x120);
        frame.save(c, S0, 0x130);
        frame.save(c, S2, 0x110);
        frame.save_ra(c, 0x100);
        let self_ = r32(c, A0);
        c.g[S1][0] = c.g[A0][0];
        let state = Addr(self_).lw(c);
        c.g[V1][0] = state;
        c.g[V0][0] = 0x19;
        if state != 0 {
            if state == 0x19 {
                c.cycles += 2;
                c.g[V0][0] = 1;
                c.cycles += 5;
                callee::NET_GET_GAME_SETUP.call(c, 0x0025_ef0c)?;
                let setup = c.g[V0][0];
                let setup_state = Addr(setup as u32).lw(c);
                c.g[V1][0] = setup_state;
                c.g[V0][0] = 1;
                if setup_state != 0 {
                    c.cycles += 7;
                    callee::NET_GET_GAME_SETUP.call(c, 0x0025_ef20)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 2;
                    call_ptr(c, callee::NET_ABORT_GAME_SETUP.addr, 0x0025_ef2c)?;
                    c.g[V0][0] = 1;
                }
            } else if state == 1 {
                c.cycles += 2;
                c.g[V0][0] = 1;
                c.cycles += 2;
                c.g[A2][0] = LOBBY_STRINGS_PAGE;
                c.cycles += 1;
                c.g[V0][0] = 1;
            } else {
                c.cycles += 2;
                c.g[V0][0] = 1;
                c.cycles += 2;
                c.cycles += 19;
                let buf = frame.at(c, 0);
                Addr(buf).sb(c, 0);
                c.g[A0][0] = sx(buf);
                c.g[A1][0] = 0x100;
                c.g[A2][0] = sx(0x004a_3200);
                c.g[A3][0] = sx(0x004a_3218);
                call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_ef58)?;
                c.g[AT][0] = 0x41a0_0000;
                c.mtc1(1, 0);
                // `swc1 f0`: the generated body stores 20.0f here.
                c.swc1(0, self_.wrapping_add(LOBBY_TIMER));
                c.g[A0][0] = Addr(self_).off(LOBBY_API).lw(c);
                c.g[A1][0] = 0x7175_696b;
                c.g[A2][0] = sx(buf);
                c.g[A3][0] = sx(0x0026_8e78);
                c.g[T0][0] = c.g[S1][0];
                call_ptr(c, callee::LOBBY_API_ADD_REQUEST, 0x0025_ef84)?;
                Addr(self_).off(LOBBY_REQUEST).sw(c, c.g[V0][0]);
                c.cycles += 1;
                c.g[V0][0] = 1;
            }
            c.cycles += 25;
            Addr(self_).sw(c, c.g[V0][0]);
            c.g[A0][0] = 8;
            c.g[A1][0] = sx(NET_EVENT_TAG);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            c.g[S0][0] = 0xe7;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_efac)?;
            let msg = c.g[V0][0];
            c.g[S2][0] = msg;
            let head = Addr(self_).off(LOBBY_MSG_LIST).lw(c);
            c.g[V1][0] = head;
            Addr(msg as u32).sw(c, c.g[S0][0]);
            c.g[V0][0] = sx(NET_EVENT_VTABLE);
            Addr((msg as u32).wrapping_add(4)).sw(c, c.g[V0][0]);
            Addr(frame.at(c, 0x10)).sw(c, head);
            c.g[A0][0] = 0xc;
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_efe0)?;
            let node = c.g[V0][0];
            c.g[A1][0] = node;
            c.g[V0][0] = sx((node as u32).wrapping_add(8));
            if (node as u32).wrapping_add(8) != 0 {
                Addr((node as u32).wrapping_add(8)).sw(c, msg);
            }
            c.cycles += 9;
            let head = Addr(frame.at(c, 0x10)).lw(c);
            c.g[V0][0] = head;
            Addr(node as u32).sw(c, head);
            let prev = Addr((head as u32).wrapping_add(4)).lw(c);
            c.g[V1][0] = prev;
            Addr((node as u32).wrapping_add(4)).sw(c, prev);
            let prev2 = Addr((head as u32).wrapping_add(4)).lw(c);
            c.g[A0][0] = prev2;
            Addr(prev2 as u32).sw(c, node);
            let head = Addr(frame.at(c, 0x10)).lw(c);
            c.g[V0][0] = head;
            Addr((head as u32).wrapping_add(4)).sw(c, node);
            Addr(frame.at(c, 0)).sw(c, node);
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x130);
        frame.restore(c, S1, 0x120);
        frame.restore(c, S2, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// User stats and lookup-user request/reply pairs.

/// `void LobbyMan_OnUserStatsReply(LobbyMan* self, void* msg)` (0x25eb00):
/// handle a user-stats reply. A reply with no type code carries a tagged
/// user record: its name fields, counts and stat structure are parsed into
/// a 0x10D message posted to the list at `self + 0xf0`. Any other type
/// except `uusr` (0x75757372) becomes a bare 0x102 error message; `uusr`
/// itself is ignored.
pub fn lobby_man_on_user_stats_reply(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x430);
        frame.save(c, S6, 0x3c0);
        frame.save(c, S7, 0x3b0);
        let msg = r32(c, A1);
        c.g[S6][0] = c.g[A1][0];
        frame.save(c, S0, 0x420);
        frame.save(c, S2, 0x400);
        frame.save(c, S3, 0x3f0);
        frame.save(c, S4, 0x3e0);
        frame.save(c, S5, 0x3d0);
        frame.save_ra(c, 0x3a0);
        frame.save(c, S1, 0x410);
        let self_ = r32(c, A0);
        c.g[S7][0] = c.g[A0][0];
        let reply_type = Addr(msg).off(8).lw(c);
        c.g[S1][0] = reply_type;
        if reply_type == 0 {
            c.cycles += 127;
            // Three name strings, two counts, the raw stat string, a third
            // count, then the parsed structure; the record pointer is
            // reloaded from `msg + 0xc` before every lookup.
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_31d8);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_eb48)?;
            c.g[S0][0] = sx(0x004a_2f40);
            c.g[A1][0] = sx(frame.at(c, 0));
            c.g[A2][0] = 0x100;
            c.g[A3][0] = c.g[S0][0];
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_eb64)?;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_2f38);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_eb74)?;
            let s2 = frame.at(c, 0x100);
            c.g[S5][0] = sx(s2);
            c.g[A3][0] = c.g[S0][0];
            c.g[A2][0] = 0x100;
            c.g[A1][0] = sx(s2);
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_eb8c)?;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_31e0);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_eb9c)?;
            let s3 = frame.at(c, 0x200);
            c.g[S4][0] = sx(s3);
            c.g[A3][0] = c.g[S0][0];
            c.g[A2][0] = 0x100;
            c.g[A1][0] = sx(s3);
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_ebb4)?;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_31e8);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_ebc4)?;
            c.g[A1][0] = u64::MAX;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_ebd0)?;
            let count1 = c.g[V0][0];
            c.g[S2][0] = count1;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_31f0);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_ebe4)?;
            c.g[A1][0] = u64::MAX;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_ebf0)?;
            let count2 = c.g[V0][0];
            c.g[S3][0] = count2;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_31f8);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_ec04)?;
            let raw = frame.at(c, 0x300);
            c.g[S1][0] = sx(raw);
            c.g[A3][0] = c.g[S0][0];
            c.g[A2][0] = 0x14;
            c.g[A1][0] = sx(raw);
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_ec1c)?;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_3130);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_ec2c)?;
            c.g[A1][0] = 0;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_ec38)?;
            let count3 = c.g[V0][0];
            c.g[S0][0] = count3;
            let stats = frame.at(c, 0x320);
            c.g[A3][0] = sx(0x004a_2f30);
            c.g[A1][0] = sx(stats);
            c.g[A0][0] = sx(raw);
            c.g[A2][0] = 0x40;
            call_ptr(c, callee::TAG_FIELD_GET_BINARY.addr, 0x0025_ec54)?;
            let st2 = Addr(frame.at(c, 0x328)).lw(c);
            let st3 = Addr(frame.at(c, 0x32c)).lw(c);
            let st4 = Addr(frame.at(c, 0x330)).lw(c);
            let st6 = Addr(frame.at(c, 0x338)).lw(c);
            c.g[T0][0] = st2;
            c.g[V0][0] = sx((st2 as u32).wrapping_add(st3 as u32));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(st4 as u32));
            c.g[V1][0] = st4;
            Addr(frame.at(c, 0x360)).sw(c, count3);
            Addr(frame.at(c, 0x36c)).sw(c, st6);
            Addr(frame.at(c, 0x368)).sw(c, c.g[V0][0]);
            Addr(frame.at(c, 0x364)).sw(c, st2);
            Addr(frame.at(c, 0x370)).sw(c, count1);
            c.g[A0][0] = 0x164;
            c.g[A1][0] = sx(NET_EVENT_TAG);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_ec98)?;
            let out_msg = c.g[V0][0] as u32;
            c.g[S0][0] = c.g[V0][0];
            c.g[V1][0] = sx(0x0048_1110);
            c.g[V0][0] = 0x10d;
            Addr(out_msg).off(4).sw(c, c.g[V1][0]);
            Addr(out_msg).sw(c, c.g[V0][0]);
            Addr(out_msg).off(0x148).sw(c, count2);
            Addr(out_msg).off(0x14c).sw(c, count1);
            c.g[A0][0] = sx(out_msg.wrapping_add(8));
            c.g[A1][0] = sx(frame.at(c, 0));
            call_ptr(c, callee::STRCPY_2, 0x0025_ecc4)?;
            c.g[A0][0] = sx(out_msg.wrapping_add(0x28));
            c.g[A1][0] = c.g[S5][0];
            call_ptr(c, callee::STRCPY_2, 0x0025_ecd0)?;
            c.g[A0][0] = sx(out_msg.wrapping_add(0x48));
            c.g[A1][0] = c.g[S4][0];
            call_ptr(c, callee::STRCPY_2, 0x0025_ecdc)?;
            let head = Addr(self_).off(LOBBY_MSG_LIST).lw(c);
            c.g[V1][0] = head;
            // Copy the five-word stat block (frame +0x360) to `msg + 0x150`,
            // with the generated body's unaligned `ldl/ldr` pair (through
            // v0/a0, which stay clobbered exactly as generated).
            c.ldl(2, frame.at(c, 0x367));
            c.ldr(2, frame.at(c, 0x360));
            c.ldl(4, frame.at(c, 0x36f));
            c.ldr(4, frame.at(c, 0x368));
            c.g[A2][0] = Addr(frame.at(c, 0x370)).lw(c);
            c.sdl(2, out_msg.wrapping_add(0x157));
            c.sdr(2, out_msg.wrapping_add(0x150));
            c.sdl(4, out_msg.wrapping_add(0x15f));
            c.sdr(4, out_msg.wrapping_add(0x158));
            Addr(out_msg).off(0x160).sw(c, c.g[A2][0]);
            Addr(frame.at(c, 0x390)).sw(c, head);
            c.g[A0][0] = 0xc;
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_ed24)?;
            let node = c.g[V0][0];
            c.g[A1][0] = node;
            c.g[V0][0] = sx((node as u32).wrapping_add(8));
            if (node as u32).wrapping_add(8) != 0 {
                Addr((node as u32).wrapping_add(8)).sw(c, c.g[S0][0]);
            }
            c.cycles += 10;
            let head = Addr(frame.at(c, 0x390)).lw(c);
            c.g[V0][0] = head;
            Addr(node as u32).sw(c, head);
            let prev = Addr((head as u32).wrapping_add(4)).lw(c);
            c.g[V1][0] = prev;
            Addr((node as u32).wrapping_add(4)).sw(c, prev);
            let prev2 = Addr((head as u32).wrapping_add(4)).lw(c);
            c.g[A0][0] = prev2;
            Addr(prev2 as u32).sw(c, node);
            let head = Addr(frame.at(c, 0x390)).lw(c);
            c.g[V0][0] = head;
            Addr((head as u32).wrapping_add(4)).sw(c, node);
            Addr(frame.at(c, 0x380)).sw(c, node);
        } else {
            c.cycles += 4;
            c.g[V0][0] = 0x7575_7372;
            c.g[A1][0] = RODATA_PAGE;
            if reply_type != 0x7575_7372 {
                c.cycles += 24;
                c.g[A0][0] = 0xc;
                c.g[A1][0] = sx(NET_EVENT_TAG);
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_ed80)?;
                let err_msg = c.g[V0][0];
                c.g[S0][0] = err_msg;
                let head = Addr(self_).off(LOBBY_MSG_LIST).lw(c);
                c.g[A3][0] = head;
                c.g[V1][0] = 0x102;
                c.g[V0][0] = sx(0x0048_1290);
                Addr(err_msg as u32).sw(c, c.g[V1][0]);
                Addr((err_msg as u32).wrapping_add(4)).sw(c, c.g[V0][0]);
                Addr((err_msg as u32).wrapping_add(8)).sw(c, reply_type);
                Addr(frame.at(c, 0x10)).sw(c, head);
                c.g[A0][0] = 0xc;
                c.g[A1][0] = sx(STL_BLOCK_TAG);
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_edbc)?;
                let node = c.g[V0][0];
                c.g[A1][0] = node;
                c.g[V0][0] = sx((node as u32).wrapping_add(8));
                if (node as u32).wrapping_add(8) != 0 {
                    Addr((node as u32).wrapping_add(8)).sw(c, err_msg);
                }
                c.cycles += 9;
                let head = Addr(frame.at(c, 0x10)).lw(c);
                c.g[V0][0] = head;
                Addr(node as u32).sw(c, head);
                let prev = Addr((head as u32).wrapping_add(4)).lw(c);
                c.g[V1][0] = prev;
                Addr((node as u32).wrapping_add(4)).sw(c, prev);
                let prev2 = Addr((head as u32).wrapping_add(4)).lw(c);
                c.g[A0][0] = prev2;
                Addr(prev2 as u32).sw(c, node);
                let head = Addr(frame.at(c, 0x10)).lw(c);
                c.g[V0][0] = head;
                Addr((head as u32).wrapping_add(4)).sw(c, node);
                Addr(frame.at(c, 0)).sw(c, node);
            }
        }
        c.cycles += 11;
        frame.restore(c, S0, 0x420);
        frame.restore(c, S1, 0x410);
        frame.restore(c, S2, 0x400);
        frame.restore(c, S3, 0x3f0);
        frame.restore(c, S4, 0x3e0);
        frame.restore(c, S5, 0x3d0);
        frame.restore(c, S6, 0x3c0);
        frame.restore(c, S7, 0x3b0);
        frame.restore_ra(c, 0x3a0);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_QueryUserStats(LobbyMan* self, char* name)` (0x25eaa0):
/// ask the lobby service for `name`'s stats (an "onln" request carrying
/// the name as a tagged string).
pub fn lobby_man_query_user_stats(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 23;
        let frame = Frame::open(c, 0x120);
        frame.save(c, S0, 0x110);
        frame.save_ra(c, 0x100);
        let self_ = r32(c, A0);
        c.g[S0][0] = c.g[A0][0];
        let name = c.g[A1][0];
        c.g[A3][0] = name;
        let buf = frame.at(c, 0);
        Addr(buf).sb(c, 0);
        c.g[A0][0] = sx(buf);
        c.g[A1][0] = 0x100;
        c.g[A2][0] = sx(0x004a_3108);
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_eacc)?;
        c.g[A0][0] = Addr(self_).off(LOBBY_API).lw(c);
        c.g[A1][0] = 0x6f6e_6c6e;
        c.g[A2][0] = sx(buf);
        c.g[A3][0] = sx(0x0026_8e50);
        c.g[T0][0] = c.g[S0][0];
        call_ptr(c, callee::LOBBY_API_ADD_REQUEST, 0x0025_eaec)?;
        frame.restore(c, S0, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_OnLookupUserReply(LobbyMan* self, void* msg)` (0x25e7f0):
/// handle a lookup-user reply. The pending flag is cleared; a successful
/// reply's tagged record (name, stat structure, counts and text) becomes a
/// 0xE3 message on the list at `self + 0xf0`, any error code becomes a
/// bare 0x102 message carrying the code.
pub fn lobby_man_on_lookup_user_reply(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x3e0);
        frame.save(c, S4, 0x390);
        frame.save(c, S2, 0x3b0);
        let self_ = r32(c, A0);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S0, 0x3d0);
        let msg = r32(c, A1);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S1, 0x3c0);
        frame.save(c, S3, 0x3a0);
        frame.save_ra(c, 0x380);
        Addr(self_).off(LOBBY_LOOKUP_PENDING).sw(c, 0);
        let err = Addr(msg).off(8).lw(c);
        c.g[S1][0] = err;
        if err == 0 {
            c.cycles += 107;
            // The record pointer is reloaded from `msg + 0xc` before every
            // lookup.
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_3108);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e834)?;
            c.g[S1][0] = sx(0x004a_2f40);
            let fmt = c.g[S1][0];
            c.g[A1][0] = sx(frame.at(c, 0));
            c.g[A2][0] = 0x100;
            c.g[A3][0] = fmt;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_e850)?;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_3128);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e860)?;
            let stat_text = frame.at(c, 0x220);
            c.g[S0][0] = sx(stat_text);
            c.g[A3][0] = fmt;
            c.g[A1][0] = sx(stat_text);
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_e878)?;
            let stats = frame.at(c, 0x320);
            c.g[A3][0] = sx(0x004a_2f30);
            c.g[A1][0] = sx(stats);
            c.g[A0][0] = sx(stat_text);
            c.g[A2][0] = 0x40;
            call_ptr(c, callee::TAG_FIELD_GET_BINARY.addr, 0x0025_e890)?;
            let st2 = Addr(frame.at(c, 0x328)).lw(c);
            let st3 = Addr(frame.at(c, 0x32c)).lw(c);
            let st4 = Addr(frame.at(c, 0x330)).lw(c);
            let st6 = Addr(frame.at(c, 0x338)).lw(c);
            c.g[A3][0] = st2;
            c.g[V0][0] = sx((st2 as u32).wrapping_add(st3 as u32));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(st4 as u32));
            c.g[V1][0] = st4;
            c.g[A2][0] = st6;
            Addr(frame.at(c, 0x20c)).sw(c, st6);
            Addr(frame.at(c, 0x204)).sw(c, st2);
            Addr(frame.at(c, 0x208)).sw(c, c.g[V0][0]);
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_31c0);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e8c4)?;
            c.g[A1][0] = u64::MAX;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_e8d0)?;
            let rec_id = c.g[V0][0];
            Addr(frame.at(c, 0x210)).sw(c, u64::MAX);
            Addr(frame.at(c, 0x200)).sw(c, rec_id);
            c.g[V1][0] = u64::MAX;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(tag::ADDR);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e8ec)?;
            c.g[A1][0] = 0;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_e8f8)?;
            let count = c.g[V0][0];
            c.g[S2][0] = count;
            c.g[A0][0] = Addr(msg).off(0xc).lw(c);
            c.g[A1][0] = sx(0x004a_31c8);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e90c)?;
            let online = ((count as i64) > 0) as u64;
            c.g[S3][0] = online;
            let text = frame.at(c, 0x100);
            c.g[S0][0] = sx(text);
            c.g[A3][0] = fmt;
            c.g[A1][0] = sx(text);
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_e928)?;
            c.g[A0][0] = 0x2c;
            c.g[A1][0] = sx(NET_EVENT_TAG);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_e940)?;
            let out_msg = c.g[V0][0] as u32;
            c.g[S1][0] = c.g[V0][0];
            c.g[V1][0] = sx(0x0048_1190);
            c.g[V0][0] = 0xe3;
            Addr(out_msg).off(4).sw(c, c.g[V1][0]);
            Addr(out_msg).sw(c, c.g[V0][0]);
            c.g[A0][0] = sx(out_msg.wrapping_add(8));
            c.g[A1][0] = sx(frame.at(c, 0));
            call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0025_e964)?;
            c.g[A0][0] = sx(out_msg.wrapping_add(0xc));
            c.g[A1][0] = sx(text);
            call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0025_e970)?;
            Addr(out_msg).off(0x10).sw(c, online);
            Addr(out_msg).off(0x14).sw(c, count);
            // The five-word record (frame +0x200) to `msg + 0x18`, again
            // through the generated `ldl/ldr` registers (v1/a2).
            c.ldl(3, frame.at(c, 0x207));
            c.ldr(3, frame.at(c, 0x200));
            c.ldl(6, frame.at(c, 0x20f));
            c.ldr(6, frame.at(c, 0x208));
            c.g[A3][0] = Addr(frame.at(c, 0x210)).lw(c);
            c.sdl(3, out_msg.wrapping_add(0x1f));
            c.sdr(3, out_msg.wrapping_add(0x18));
            c.sdl(6, out_msg.wrapping_add(0x27));
            c.sdr(6, out_msg.wrapping_add(0x20));
            Addr(out_msg).off(0x28).sw(c, c.g[A3][0]);
            let head = Addr(self_).off(LOBBY_MSG_LIST).lw(c);
            c.g[V0][0] = head;
            Addr(frame.at(c, 0x370)).sw(c, head);
            c.g[A0][0] = 0xc;
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_e9c0)?;
            let node = c.g[V0][0];
            c.g[A1][0] = node;
            c.g[V0][0] = sx((node as u32).wrapping_add(8));
            if (node as u32).wrapping_add(8) != 0 {
                Addr((node as u32).wrapping_add(8)).sw(c, c.g[S1][0]);
            }
            c.cycles += 10;
            let head = Addr(frame.at(c, 0x370)).lw(c);
            c.g[V0][0] = head;
            Addr(node as u32).sw(c, head);
            let prev = Addr((head as u32).wrapping_add(4)).lw(c);
            c.g[V1][0] = prev;
            Addr((node as u32).wrapping_add(4)).sw(c, prev);
            let prev2 = Addr((head as u32).wrapping_add(4)).lw(c);
            c.g[A0][0] = prev2;
            Addr(prev2 as u32).sw(c, node);
            let head = Addr(frame.at(c, 0x370)).lw(c);
            c.g[V0][0] = head;
            Addr((head as u32).wrapping_add(4)).sw(c, node);
            Addr(frame.at(c, 0x360)).sw(c, node);
        } else {
            c.cycles += 24;
            c.g[A0][0] = 0xc;
            c.g[A1][0] = sx(NET_EVENT_TAG);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_ea0c)?;
            let err_msg = c.g[V0][0];
            c.g[S0][0] = err_msg;
            let head = Addr(self_).off(LOBBY_MSG_LIST).lw(c);
            c.g[A3][0] = head;
            c.g[V1][0] = 0x102;
            c.g[V0][0] = sx(0x0048_1290);
            Addr(err_msg as u32).sw(c, c.g[V1][0]);
            Addr((err_msg as u32).wrapping_add(4)).sw(c, c.g[V0][0]);
            Addr((err_msg as u32).wrapping_add(8)).sw(c, err);
            Addr(frame.at(c, 0x10)).sw(c, head);
            c.g[A0][0] = 0xc;
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_ea48)?;
            let node = c.g[V0][0];
            c.g[A1][0] = node;
            c.g[V0][0] = sx((node as u32).wrapping_add(8));
            if (node as u32).wrapping_add(8) != 0 {
                Addr((node as u32).wrapping_add(8)).sw(c, err_msg);
            }
            c.cycles += 9;
            let head = Addr(frame.at(c, 0x10)).lw(c);
            c.g[V0][0] = head;
            Addr(node as u32).sw(c, head);
            let prev = Addr((head as u32).wrapping_add(4)).lw(c);
            c.g[V1][0] = prev;
            Addr((node as u32).wrapping_add(4)).sw(c, prev);
            let prev2 = Addr((head as u32).wrapping_add(4)).lw(c);
            c.g[A0][0] = prev2;
            Addr(prev2 as u32).sw(c, node);
            let head = Addr(frame.at(c, 0x10)).lw(c);
            c.g[V0][0] = head;
            Addr((head as u32).wrapping_add(4)).sw(c, node);
            Addr(frame.at(c, 0)).sw(c, node);
        }
        c.cycles += 8;
        frame.restore(c, S0, 0x3d0);
        frame.restore(c, S1, 0x3c0);
        frame.restore(c, S2, 0x3b0);
        frame.restore(c, S3, 0x3a0);
        frame.restore(c, S4, 0x390);
        frame.restore_ra(c, 0x380);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_LookupUser(LobbyMan* self, char* name)` (0x25e6d0): look
/// a user up by name. A name equal (`strcasecmp`) to the selected persona's
/// name at `self + 0x80` just posts a 0x10E notice; any other name is sent
/// as a "user" lobby request (20 second timeout) and the lookup flag at
/// `self + 0x44` is set. Does nothing while the lobby is down.
pub fn lobby_man_lookup_user(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x160);
        frame.save(c, S1, 0x140);
        frame.save(c, S2, 0x130);
        frame.save(c, S0, 0x150);
        frame.save_ra(c, 0x120);
        let self_ = r32(c, A0);
        c.g[S2][0] = c.g[A0][0];
        let name = c.g[A1][0];
        c.g[S1][0] = name;
        let state = Addr(self_).lw(c);
        c.g[V0][0] = state;
        if state != 0 {
            c.cycles += 4;
            c.g[A0][0] = Addr(self_).off(LOBBY_PERSONA_NAME).lw(c);
            c.g[A1][0] = name;
            call_ptr(c, callee::STR_CASE_CMP.addr, 0x0025_e6fc)?;
            let buf = frame.at(c, 0x20);
            c.g[S0][0] = sx(buf);
            if c.g[V0][0] == 0 {
                c.cycles += 24;
                c.g[A0][0] = 8;
                c.g[A1][0] = sx(NET_EVENT_TAG);
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                c.g[S0][0] = 0x10e;
                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_e720)?;
                let msg = c.g[V0][0];
                c.g[S1][0] = msg;
                let head = Addr(self_).off(LOBBY_MSG_LIST).lw(c);
                c.g[V1][0] = head;
                Addr(msg as u32).sw(c, 0x10e);
                c.g[V0][0] = sx(NET_EVENT_VTABLE);
                Addr((msg as u32).wrapping_add(4)).sw(c, c.g[V0][0]);
                Addr(frame.at(c, 0x10)).sw(c, head);
                c.g[A0][0] = 0xc;
                c.g[A1][0] = sx(STL_BLOCK_TAG);
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_e754)?;
                let node = c.g[V0][0];
                c.g[A1][0] = node;
                c.g[V0][0] = sx((node as u32).wrapping_add(8));
                if (node as u32).wrapping_add(8) != 0 {
                    Addr((node as u32).wrapping_add(8)).sw(c, msg);
                }
                c.cycles += 10;
                let head = Addr(frame.at(c, 0x10)).lw(c);
                c.g[V0][0] = head;
                Addr(node as u32).sw(c, head);
                let prev = Addr((head as u32).wrapping_add(4)).lw(c);
                c.g[V1][0] = prev;
                Addr((node as u32).wrapping_add(4)).sw(c, prev);
                let prev2 = Addr((head as u32).wrapping_add(4)).lw(c);
                c.g[A0][0] = prev2;
                Addr(prev2 as u32).sw(c, node);
                let head = Addr(frame.at(c, 0x10)).lw(c);
                c.g[V0][0] = head;
                Addr((head as u32).wrapping_add(4)).sw(c, node);
                Addr(frame.at(c, 0)).sw(c, node);
            } else {
                c.cycles += 19;
                Addr(buf).sb(c, 0);
                c.g[A0][0] = sx(buf);
                c.g[A1][0] = 0x100;
                c.g[A2][0] = sx(0x004a_3108);
                c.g[A3][0] = name;
                call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_e7a8)?;
                Addr(self_).off(LOBBY_LOOKUP_PENDING).sw(c, 1);
                c.g[V1][0] = 1;
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = Addr(self_).lw(c);
                c.g[A2][0] = 0x7573_6572;
                c.g[A3][0] = sx(buf);
                c.g[T0][0] = sx(0x0026_8e28);
                c.g[AT][0] = 0x41a0_0000;
                c.mtc1(1, 12);
                callee::LOBBY_MAN_SEND_REQUEST_2.call(c, 0x0025_e7d8)?;
            }
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x150);
        frame.restore(c, S1, 0x140);
        frame.restore(c, S2, 0x130);
        frame.restore_ra(c, 0x120);
        frame.close(c);
        Ok(())
    })
}

/// Splice `node` (in `a1`) into the pending-message list whose head pointer
/// was saved at `temp_off(sp)`, mirroring the generated insert sequence;
/// the iterator copy lands at `out_off(sp)`. Reads guest state via `c`.
pub(crate) fn msg_list_insert_splice(c: &mut Cpu, temp_off: u32, out_off: u32) {
    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(temp_off));
    c.sw(c.g[A1][0] as u32, c.g[V0][0]);
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(4));
    c.sw((c.g[A1][0] as u32).wrapping_add(4), c.g[V1][0]);
    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(4));
    c.sw(c.g[A0][0] as u32, c.g[A1][0]);
    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(temp_off));
    c.sw((c.g[V0][0] as u32).wrapping_add(4), c.g[A1][0]);
    c.sw((c.g[SP][0] as u32).wrapping_add(out_off), c.g[A1][0]);
}

/// `void LobbyMan_SendSnapshot(LobbyMan *self, int start, int range, int prev)`
/// (0x25e420): when the lobby is active, create the current slot's list
/// (`self+0x1ec+4*slot`) on first use, build a "snap" request with the INDEX,
/// CHAN, START, RANGE and SEQN tags, cancel the request recorded for slot
/// `prev` (`self+0x178+4*prev`, `LobbyApi_CancelRequest`), send the new one
/// and record its handle for the current slot.
pub fn lobby_man_send_snapshot(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x160);
        frame.save(c, S1, 0x140);
        frame.save(c, S2, 0x130);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S3, 0x120);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S4, 0x110);
        c.g[S3][0] = c.g[A2][0];
        frame.save(c, S0, 0x150);
        frame.save_ra(c, 0x100);
        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
        let inactive = c.g[V0][0] == 0;
        c.g[S4][0] = c.g[A3][0];
        if !inactive {
            c.cycles += 7;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xf8));
            c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1ec));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[V1][0] = c.lw(c.g[V0][0] as u32);
            if c.g[V1][0] != 0 {
                c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xf8));
            } else {
                c.cycles += 11;
                c.g[A2][0] = 0x270000;
                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x7520));
                c.g[A1][0] = 0x4;
                c.g[A3][0] = c.g[S1][0];
                call_ptr(c, callee::LOBBY_API_CREATE_LIST.addr, 0x0025_e488)?;
                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xf8));
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xf8));
            }
            c.cycles += 52;
            let buf = c.g[SP][0];
            c.g[A2][0] = sx(0x004a_3188);
            c.g[A0][0] = buf;
            Addr(buf as u32).sb(c, 0);
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_NUMBER.addr, 0x0025_e4b4)?;
            c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x178));
            c.g[A3][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x90));
            c.g[A2][0] = sx(0x004a_3190);
            c.g[A0][0] = buf;
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(4));
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_NUMBER.addr, 0x0025_e4d4)?;
            c.g[A2][0] = sx(0x004a_3198);
            c.g[A0][0] = buf;
            c.g[A3][0] = c.g[S2][0];
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_NUMBER.addr, 0x0025_e4ec)?;
            c.g[A2][0] = sx(0x004a_31a0);
            c.g[A0][0] = buf;
            c.g[A3][0] = c.g[S3][0];
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_NUMBER.addr, 0x0025_e504)?;
            c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xf8));
            c.g[A2][0] = sx(0x004a_31a8);
            c.g[A0][0] = buf;
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_NUMBER.addr, 0x0025_e51c)?;
            c.g[V1][0] = sx((c.g[S4][0] as u32) << 2);
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
            c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[A1][0] = c.lw(c.g[V1][0] as u32);
            call_ptr(c, callee::LOBBY_API_CANCEL_REQUEST, 0x0025_e530)?;
            c.g[T0][0] = 0x270000;
            c.g[A1][0] = c.lw(c.g[S1][0] as u32);
            c.g[A2][0] = 0x736e0000;
            c.g[AT][0] = 0x41a00000;
            c.mtc1(AT, 12);
            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7200));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] |= 0x6170;
            c.g[A3][0] = buf;
            callee::LOBBY_MAN_SEND_REQUEST_2.call(c, 0x0025_e558)?;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xf8));
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
        }
        c.cycles += 8;
        frame.restore(c, S0, 0x150);
        frame.restore(c, S1, 0x140);
        frame.restore(c, S2, 0x130);
        frame.restore(c, S3, 0x120);
        frame.restore(c, S4, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_OnNewsReply(LobbyMan *self, Msg *msg)` (0x25e138): mark
/// the lobby active; on "new1" queue a 0xe2 message with the news text; on
/// "new0" set `self+0xc`, connect the buddy manager when it is not connected
/// with BUDDYSERVERNAME, BUDDYPORT and BUDDYRESOURCE from the reply (its
/// BUDDYMSGTIMEOUT goes to the manager's +0xA4) and queue a 0x111 message;
/// ignore other replies.
pub fn lobby_man_on_news_reply(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x280);
        c.g[A2][0] = 0x1;
        frame.save(c, S4, 0x230);
        c.g[V0][0] = 0x6e650000;
        frame.save(c, S3, 0x240);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S0, 0x270);
        c.g[S3][0] = c.g[A1][0];
        frame.save(c, S1, 0x260);
        c.g[V0][0] |= 0x7731;
        frame.save(c, S2, 0x250);
        frame.save_ra(c, 0x220);
        c.sw(c.g[S4][0] as u32, c.g[A2][0]);
        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
        let not_news_text = c.g[V1][0] != c.g[V0][0];
        c.g[V0][0] = 0x6e650000;
        if !not_news_text {
            c.cycles += 21;
            c.g[A1][0] = RODATA_PAGE;
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
            c.g[A0][0] = 0xc;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_e190)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0xc));
            c.g[V0][0] = RODATA_PAGE;
            c.g[V1][0] = 0xe2;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1210));
            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
            call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0025_e1b4)?;
            c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xf0));
            c.g[A1][0] = RODATA_PAGE;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
            c.g[A0][0] = 0xc;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
        } else {
            c.cycles += 3;
            c.g[V0][0] |= 0x7730;
            let not_news_connect = c.g[V1][0] != c.g[V0][0];
            frame.restore(c, S0, 0x270);
            if not_news_connect {
                c.cycles += 7;
                frame.restore(c, S1, 0x260);
                frame.restore(c, S2, 0x250);
                frame.restore(c, S3, 0x240);
                frame.restore(c, S4, 0x230);
                frame.restore_ra(c, 0x220);
                frame.close(c);
                return Ok(());
            }
            c.cycles += 5;
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x238));
            c.sw((c.g[S4][0] as u32).wrapping_add(0xc), c.g[A2][0]);
            callee::BUDDY_MAN_IS_CONNECTED.call(c, 0x0025_e1e4)?;
            if c.g[V0][0] != 0 {
                c.g[A1][0] = RODATA_PAGE;
            } else {
                c.cycles += 47;
                let msg = c.g[S3][0] as u32;
                c.g[A0][0] = c.lw(msg.wrapping_add(0xc));
                c.g[A1][0] = RODATA_PAGE;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x890));
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e1fc)?;
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[A3][0] = LOBBY_STRINGS_PAGE;
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f40));
                c.g[A2][0] = 0x100;
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_e218)?;
                c.g[A0][0] = c.lw(msg.wrapping_add(0xc));
                c.g[A1][0] = RODATA_PAGE;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8a0));
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e228)?;
                c.g[A1][0] = 0x34c1;
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_e234)?;
                c.g[A0][0] = c.lw(msg.wrapping_add(0xc));
                c.g[A1][0] = RODATA_PAGE;
                c.g[S1][0] = c.g[V0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8b0));
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e248)?;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x120));
                c.g[A3][0] = RODATA_PAGE;
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x13a0));
                c.g[A2][0] = 0x100;
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_e264)?;
                c.g[A0][0] = c.lw(msg.wrapping_add(0xc));
                c.g[A1][0] = RODATA_PAGE;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8c0));
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_e274)?;
                c.g[A1][0] = 0xd0000;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] |= 0x2f00;
                call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_e284)?;
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x238));
                c.g[A1][0] = c.g[S2][0];
                c.g[A2][0] = c.g[S1][0];
                c.g[T1][0] = c.g[S0][0];
                c.sw((c.g[A0][0] as u32).wrapping_add(0xa4), c.g[V0][0]);
                c.g[A3][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x80));
                c.g[T0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4c));
                callee::BUDDY_MAN_CONNECT.call(c, 0x0025_e2a4)?;
                c.g[A1][0] = RODATA_PAGE;
            }
            c.cycles += 16;
            c.g[A2][0] = 0x20000000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
            c.g[A0][0] = 0x8;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_e2bc)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A2][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xf0));
            c.g[V0][0] = RODATA_PAGE;
            c.g[V1][0] = 0x111;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12b0));
            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
            c.sw((c.g[S0][0] as u32).wrapping_add(4), c.g[V0][0]);
            c.g[A1][0] = RODATA_PAGE;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A2][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
            c.g[A0][0] = 0xc;
        }
        c.cycles += 7;
        c.g[A2][0] = 0x20000000;
        c.g[A3][0] = 0;
        call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_e2f4)?;
        c.g[A1][0] = c.g[V0][0];
        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(8));
        if c.g[V0][0] != 0 {
            c.sw((c.g[A1][0] as u32).wrapping_add(8), c.g[S0][0]);
        }
        c.cycles += 10;
        msg_list_insert_splice(c, 0x10, 0);
        frame.restore(c, S0, 0x270);
        c.cycles += 7;
        frame.restore(c, S1, 0x260);
        frame.restore(c, S2, 0x250);
        frame.restore(c, S3, 0x240);
        frame.restore(c, S4, 0x230);
        frame.restore_ra(c, 0x220);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_ReportUser(LobbyMan *self, const char *name)` (0x25df00):
/// tag the reported user's name and language, then send the report request.
pub fn lobby_man_report_user(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x130);
        frame.save(c, S1, 0x110);
        frame.save(c, S0, 0x120);
        frame.save_ra(c, 0x100);
        c.g[S1][0] = c.g[A0][0];
        let name = c.g[A1][0];
        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
        c.g[A2][0] = LOBBY_STRINGS_PAGE;
        if c.g[V0][0] != 0 {
            c.cycles += 24;
            c.g[A3][0] = name;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3108));
            Addr(c.g[SP][0] as u32).sb(c, 0);
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_df38)?;
            c.g[S0][0] = LOBBY_STRINGS_PAGE;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2fe0));
            callee::LOBBY_MAN_GET_LANGUAGE.call(c, 0x0025_df44)?;
            c.g[A2][0] = c.g[S0][0];
            c.g[A3][0] = c.g[V0][0];
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_df58)?;
            c.g[T0][0] = 0x270000;
            c.g[A2][0] = 0x72650000;
            c.g[AT][0] = 0x41a00000;
            c.mtc1(AT, 12);
            c.g[A0][0] = c.g[S1][0];
            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7250));
            c.g[A1][0] = 0x10;
            c.g[A2][0] |= 0x7074;
            c.g[A3][0] = c.g[SP][0];
            callee::LOBBY_MAN_SEND_REQUEST_2.call(c, 0x0025_df80)?;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x120);
        frame.restore(c, S1, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_OnPingReply(LobbyMan *self, Msg *msg)` (0x25dde0): queue
/// a 0xe5 message with the reply's NAME and its PING time (0x7f90 on an error
/// reply).
pub fn lobby_man_on_ping_reply(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S0, 0x70);
        frame.save(c, S2, 0x50);
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S1, 0x60);
        c.g[S2][0] = c.g[A0][0];
        frame.save_ra(c, 0x40);
        let msg = c.g[S0][0] as u32;
        c.g[A1][0] = sx(tag::NAME);
        c.g[A0][0] = c.lw(msg.wrapping_add(0xc));
        call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_de0c)?;
        c.g[A3][0] = LOBBY_STRINGS_PAGE;
        c.g[A0][0] = c.g[V0][0];
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f40));
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = 0x20;
        call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_de24)?;
        c.g[V1][0] = c.lw(msg.wrapping_add(0x8));
        let is_error = c.g[V1][0] != 0;
        c.g[S1][0] = 0x7f90;
        if !is_error {
            c.cycles += 8;
            c.g[A0][0] = c.lw(msg.wrapping_add(0xc));
            c.g[A1][0] = sx(0x004a_3168);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_de40)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0;
            call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_de4c)?;
            c.g[S1][0] = c.g[V0][0];
        }
        c.cycles += 28;
        c.g[A1][0] = RODATA_PAGE;
        c.g[A2][0] = 0x20000000;
        c.g[A3][0] = 0;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
        c.g[A0][0] = 0x10;
        call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_de68)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[V1][0] = RODATA_PAGE;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1170));
        c.g[V0][0] = 0xe5;
        c.g[A1][0] = c.g[SP][0];
        c.sw((c.g[S0][0] as u32).wrapping_add(4), c.g[V1][0]);
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(8));
        c.sw(c.g[S0][0] as u32, c.g[V0][0]);
        call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0025_de8c)?;
        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xf0));
        c.g[A1][0] = RODATA_PAGE;
        c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[S1][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[V1][0]);
        c.g[A0][0] = 0xc;
        c.g[A2][0] = 0x20000000;
        c.g[A3][0] = 0;
        call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_deb0)?;
        c.g[A1][0] = c.g[V0][0];
        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(8));
        if c.g[V0][0] != 0 {
            c.sw((c.g[A1][0] as u32).wrapping_add(8), c.g[S0][0]);
        }
        c.cycles += 15;
        msg_list_insert_splice(c, 0x30, 0x20);
        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_OnCreateRoomReply(LobbyMan *self, Msg *msg)` (0x25db80):
/// mark the lobby active and queue the create-room outcome, adopting the
/// room name on success.
pub fn lobby_man_on_create_room_reply(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x160);
        c.g[V0][0] = 0x1;
        frame.save(c, S2, 0x130);
        frame.save(c, S0, 0x150);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S1, 0x140);
        frame.save_ra(c, 0x120);
        c.sw(c.g[S2][0] as u32, c.g[V0][0]);
        c.g[S1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
        let is_error = c.g[S1][0] != 0;
        if !is_error {
            c.cycles += 37;
            let msg = c.g[A1][0] as u32;
            c.g[A0][0] = c.lw(msg.wrapping_add(0xc));
            c.g[S0][0] = 0xe4;
            c.g[A1][0] = sx(tag::NAME);
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_dbc0)?;
            c.g[A3][0] = LOBBY_STRINGS_PAGE;
            c.g[A1][0] = c.g[SP][0];
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f40));
            c.g[A2][0] = 0x100;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_dbd8)?;
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x84));
            call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0025_dbe4)?;
            c.g[A1][0] = RODATA_PAGE;
            c.g[A0][0] = 0x8;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_dbfc)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xf0));
            c.g[V0][0] = RODATA_PAGE;
            c.sw(c.g[S1][0] as u32, c.g[S0][0]);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12b0));
            c.g[A1][0] = RODATA_PAGE;
            c.sw((c.g[S1][0] as u32).wrapping_add(4), c.g[V0][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x110), c.g[V1][0]);
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_dc30)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(8));
            if c.g[V0][0] != 0 {
                c.sw((c.g[A1][0] as u32).wrapping_add(8), c.g[S1][0]);
            }
            c.cycles += 10;
            msg_list_insert_splice(c, 0x110, 0x100);
        } else {
            c.g[A1][0] = RODATA_PAGE;
            c.cycles += 24;
            c.g[A3][0] = 0;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x20000000;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_dc7c)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A3][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xf0));
            c.g[V0][0] = RODATA_PAGE;
            c.g[V1][0] = 0x102;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1290));
            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
            c.sw((c.g[S0][0] as u32).wrapping_add(4), c.g[V0][0]);
            c.g[A1][0] = RODATA_PAGE;
            c.sw((c.g[S0][0] as u32).wrapping_add(8), c.g[S1][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A3][0]);
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_dcb8)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(8));
            if c.g[V0][0] != 0 {
                c.sw((c.g[A1][0] as u32).wrapping_add(8), c.g[S0][0]);
            }
            c.cycles += 9;
            msg_list_insert_splice(c, 0x10, 0);
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x150);
        frame.restore(c, S1, 0x140);
        frame.restore(c, S2, 0x130);
        frame.restore_ra(c, 0x120);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_OnMoveToRoomReply(LobbyMan *self, Msg *msg)` (0x25d8f8):
/// mark the lobby active and queue the move outcome, adopting the room
/// name on success and clearing it on failure.
pub fn lobby_man_on_move_to_room_reply(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x160);
        c.g[V0][0] = 0x1;
        frame.save(c, S2, 0x130);
        frame.save(c, S0, 0x150);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S1, 0x140);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0x120);
        c.sw(c.g[S2][0] as u32, c.g[V0][0]);
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
        let is_error = c.g[V0][0] != 0;
        c.g[A1][0] = LOBBY_STRINGS_PAGE;
        if !is_error {
            c.cycles += 36;
            let msg = c.g[S0][0] as u32;
            c.g[A0][0] = c.lw(msg.wrapping_add(0xc));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2f58));
            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_d934)?;
            c.g[A3][0] = LOBBY_STRINGS_PAGE;
            c.g[A1][0] = c.g[SP][0];
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f40));
            c.g[A2][0] = 0x100;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_d94c)?;
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x84));
            call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0025_d958)?;
            c.g[A1][0] = RODATA_PAGE;
            c.g[A2][0] = 0x20000000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
            c.g[A0][0] = 0x8;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_d970)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xf0));
            c.g[V0][0] = RODATA_PAGE;
            c.g[V1][0] = 0xdc;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12b0));
            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
            c.sw((c.g[S0][0] as u32).wrapping_add(4), c.g[V0][0]);
            c.g[A1][0] = RODATA_PAGE;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x110), c.g[A2][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_d9a8)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(8));
            if c.g[V0][0] != 0 {
                c.sw((c.g[A1][0] as u32).wrapping_add(8), c.g[S0][0]);
            }
            c.cycles += 10;
            msg_list_insert_splice(c, 0x110, 0x100);
        } else {
            c.cycles += 28;
            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x84));
            call_ptr(c, callee::C_BX_STRING_RELEASE, 0x0025_d9e8)?;
            c.g[A1][0] = RODATA_PAGE;
            c.g[A0][0] = 0xc;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_da00)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
            c.g[V0][0] = RODATA_PAGE;
            c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xf0));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1290));
            c.g[V1][0] = 0x102;
            c.sw((c.g[S1][0] as u32).wrapping_add(8), c.g[A0][0]);
            c.g[A1][0] = RODATA_PAGE;
            c.sw(c.g[S1][0] as u32, c.g[V1][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
            c.sw((c.g[S1][0] as u32).wrapping_add(4), c.g[V0][0]);
            c.g[A0][0] = 0xc;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A2][0]);
            c.g[A3][0] = 0;
            c.g[A2][0] = 0x20000000;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_da40)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(8));
            if c.g[V0][0] != 0 {
                c.sw((c.g[A1][0] as u32).wrapping_add(8), c.g[S1][0]);
            }
            c.cycles += 9;
            msg_list_insert_splice(c, 0x10, 0);
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x150);
        frame.restore(c, S1, 0x140);
        frame.restore(c, S2, 0x130);
        frame.restore_ra(c, 0x120);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_MoveToRoom(LobbyMan* self, const char* room, const char* password)`
/// (0x25d860): when connected (self+0 non-zero), tag the room as NAME and,
/// when given, the room password as PASS, and send them as request 0xc
/// ("move").
pub fn lobby_man_move_to_room(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x130);
        frame.save(c, S0, 0x120);
        frame.save(c, S1, 0x110);
        frame.save_ra(c, 0x100);
        c.g[S1][0] = c.g[A0][0];
        c.g[V0][0] = Addr(r32(c, S1)).lw(c);
        let no_net = c.g[V0][0] == 0;
        c.g[S0][0] = c.g[A2][0];
        if !no_net {
            c.cycles += 9;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A3][0] = c.g[A1][0];
            c.g[A2][0] = sx(tag::NAME);
            Addr(sp(c)).sb(c, 0);
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x100;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_d89c)?;
            let has_name = c.g[S0][0] != 0;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            if has_name {
                c.cycles += 5;
                c.g[A3][0] = c.g[S0][0];
                c.g[A2][0] = sx(0x004a_3040);
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = 0x100;
                call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_d8b8)?;
            }
            c.cycles += 10;
            c.g[T0][0] = 0x270000;
            c.g[A2][0] = 0x6d6f0000;
            c.g[AT][0] = 0x41a00000;
            c.mtc1(AT, 12);
            c.g[A0][0] = c.g[S1][0];
            c.g[T0][0] = sx(0x0026_8d38);
            c.g[A1][0] = 0xc;
            c.g[A2][0] = c.g[A2][0] | 0x7665;
            c.g[A3][0] = c.g[SP][0];
            callee::LOBBY_MAN_SEND_REQUEST.call(c, 0x0025_d8e0)?;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x120);
        frame.restore(c, S1, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_DeletePersona(LobbyMan* self, int idx)` (0x25d428): send
/// request 0xb ("dper") naming persona `idx`, remember `idx` at self+0x50,
/// and post the 0xd7 notice.
pub fn lobby_man_delete_persona(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x260);
        frame.save(c, S1, 0x240);
        frame.save(c, S2, 0x230);
        frame.save(c, S0, 0x250);
        c.g[S2][0] = c.g[A0][0];
        frame.save_ra(c, 0x220);
        c.g[V0][0] = Addr(r32(c, S2)).lw(c);
        let no_net = c.g[V0][0] == 0;
        c.g[S1][0] = c.g[A1][0];
        if !no_net {
            c.cycles += 44;
            Addr(sp(c)).sb(c, 0);
            c.g[V0][0] = sx(r32(c, S1) << 2);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, S2)));
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A3][0] = Addr(r32(c, V0).wrapping_add(0x70)).lw(c);
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx(0x004a_3108);
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_d470)?;
            c.g[S0][0] = 0xd7;
            c.g[AT][0] = 0x41a00000;
            c.mtc1(AT, 12);
            c.g[T0][0] = 0x270000;
            c.g[A2][0] = 0x64700000;
            c.g[A3][0] = c.g[SP][0];
            c.g[T0][0] = sx(0x0026_8d10);
            c.g[A1][0] = 0xb;
            c.g[A0][0] = c.g[S2][0];
            c.g[A2][0] = c.g[A2][0] | 0x6572;
            callee::LOBBY_MAN_SEND_REQUEST.call(c, 0x0025_d49c)?;
            Addr(r32(c, S2).wrapping_add(0x50)).sw(c, c.g[S1][0]);
            c.g[A1][0] = RODATA_PAGE;
            c.g[A1][0] = sx(NET_EVENT_TAG);
            c.g[A0][0] = 0x8;
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_d4b8)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[V1][0] = Addr(r32(c, S2).wrapping_add(LOBBY_MSG_LIST)).lw(c);
            c.g[V0][0] = RODATA_PAGE;
            Addr(r32(c, S1)).sw(c, c.g[S0][0]);
            c.g[V0][0] = sx(NET_EVENT_VTABLE);
            c.g[A1][0] = RODATA_PAGE;
            Addr(r32(c, S1).wrapping_add(4)).sw(c, c.g[V0][0]);
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            Addr(frame.at(c, 0x210)).sw(c, c.g[V1][0]);
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_d4ec)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
            if c.g[V0][0] != 0 {
                Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S1][0]);
            }
            c.cycles += 9;
            c.g[V0][0] = Addr(frame.at(c, 0x210)).lw(c);
            Addr(r32(c, A1)).sw(c, c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A0)).sw(c, c.g[A1][0]);
            c.g[V0][0] = Addr(frame.at(c, 0x210)).lw(c);
            Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
            Addr(frame.at(c, 0x200)).sw(c, c.g[A1][0]);
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x250);
        frame.restore(c, S1, 0x240);
        frame.restore(c, S2, 0x230);
        frame.restore_ra(c, 0x220);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_CreatePersona(LobbyMan* self, const char* name)` (0x25d1b8):
/// when connected, send request 0xa ("cper") with PERS = `name`, store `name`
/// in the persona slot at the current count (the reply bumps the count), and
/// post the 0xd5 notice.
pub fn lobby_man_create_persona(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x260);
        frame.save(c, S1, 0x240);
        frame.save(c, S2, 0x230);
        frame.save(c, S0, 0x250);
        c.g[S2][0] = c.g[A0][0];
        frame.save_ra(c, 0x220);
        c.g[V0][0] = Addr(r32(c, S2)).lw(c);
        let no_net = c.g[V0][0] == 0;
        c.g[S1][0] = c.g[A1][0];
        if !no_net {
            c.cycles += 47;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            Addr(sp(c)).sb(c, 0);
            c.g[A3][0] = c.g[S1][0];
            c.g[A2][0] = sx(0x004a_3108);
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_d1f8)?;
            c.g[S0][0] = 0xd5;
            c.g[AT][0] = 0x41a00000;
            c.mtc1(AT, 12);
            c.g[T0][0] = 0x270000;
            c.g[A2][0] = 0x63700000;
            c.g[A3][0] = c.g[SP][0];
            c.g[T0][0] = sx(0x0026_8ce8);
            c.g[A2][0] = c.g[A2][0] | 0x6572;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = 0xa;
            callee::LOBBY_MAN_SEND_REQUEST.call(c, 0x0025_d224)?;
            c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0x6c)).lw(c);
            c.g[A1][0] = c.g[S1][0];
            c.g[A0][0] = sx(r32(c, A0) << 2);
            c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x70));
            c.g[A0][0] = sx(r32(c, S2).wrapping_add(r32(c, A0)));
            callee::C_BX_STRING_ASSIGN_CSTR.call(c, 0x0025_d23c)?;
            c.g[A1][0] = RODATA_PAGE;
            c.g[A0][0] = 0x8;
            c.g[A1][0] = sx(NET_EVENT_TAG);
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_d254)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[V1][0] = Addr(r32(c, S2).wrapping_add(LOBBY_MSG_LIST)).lw(c);
            c.g[V0][0] = RODATA_PAGE;
            Addr(r32(c, S1)).sw(c, c.g[S0][0]);
            c.g[V0][0] = sx(NET_EVENT_VTABLE);
            c.g[A1][0] = RODATA_PAGE;
            Addr(r32(c, S1).wrapping_add(4)).sw(c, c.g[V0][0]);
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            Addr(frame.at(c, 0x210)).sw(c, c.g[V1][0]);
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_d288)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
            if c.g[V0][0] != 0 {
                Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S1][0]);
            }
            c.cycles += 9;
            c.g[V0][0] = Addr(frame.at(c, 0x210)).lw(c);
            Addr(r32(c, A1)).sw(c, c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A0)).sw(c, c.g[A1][0]);
            c.g[V0][0] = Addr(frame.at(c, 0x210)).lw(c);
            Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
            Addr(frame.at(c, 0x200)).sw(c, c.g[A1][0]);
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x250);
        frame.restore(c, S1, 0x240);
        frame.restore(c, S2, 0x230);
        frame.restore_ra(c, 0x220);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_OnOwnStatsReply(LobbyMan* self, sMessage* msg)` (0x25d048):
/// on success decode the STAT record (format "l*") and store its first word
/// at self+0xbc, the sum of its first three at +0xc0 and its fifth at +0xc4,
/// store the R number at self+0xb8 and -1 at self+0xc8, and request the news;
/// otherwise post the 0x102 failure.
pub fn lobby_man_on_own_stats_reply(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x180);
        c.cycles += 12;
        c.g[V0][0] = 0x1;
        frame.save(c, S0, 0x170);
        frame.save(c, S2, 0x150);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x160);
        c.g[S2][0] = c.g[A1][0];
        frame.save_ra(c, 0x140);
        Addr(r32(c, S0)).sw(c, c.g[V0][0]);
        c.g[V0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
        let failed = c.g[V0][0] != 0;
        c.g[A1][0] = RODATA_PAGE;
        if !failed {
            c.cycles += 40;
            c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
            c.g[A1][0] = LOBBY_STRINGS_PAGE;
            c.g[A1][0] = sx(0x004a_3128);
            callee::TAG_FIELD_FIND.call(c, 0x0025_d088)?;
            c.g[A3][0] = LOBBY_STRINGS_PAGE;
            c.g[A1][0] = c.g[SP][0];
            c.g[A3][0] = sx(0x004a_2f40);
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = 0x100;
            callee::TAG_FIELD_GET_STRING.call(c, 0x0025_d0a0)?;
            c.g[A3][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = sx(sp(c).wrapping_add(0x100));
            c.g[A2][0] = 0x40;
            c.g[A3][0] = sx(0x004a_2f30);
            callee::TAG_FIELD_GET_BINARY.call(c, 0x0025_d0b8)?;
            c.g[A2][0] = Addr(sp(c).wrapping_add(0x108)).lw(c);
            c.g[A1][0] = LOBBY_STRINGS_PAGE;
            c.g[V0][0] = Addr(sp(c).wrapping_add(0x10c)).lw(c);
            c.g[A1][0] = sx(0x004a_3130);
            c.g[V1][0] = Addr(sp(c).wrapping_add(0x110)).lw(c);
            c.g[A0][0] = Addr(sp(c).wrapping_add(0x118)).lw(c);
            c.g[V0][0] = sx(r32(c, A2).wrapping_add(r32(c, V0)));
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
            Addr(r32(c, S0).wrapping_add(0xbc)).sw(c, c.g[A2][0]);
            Addr(r32(c, S0).wrapping_add(0xc0)).sw(c, c.g[V0][0]);
            Addr(r32(c, S0).wrapping_add(0xc4)).sw(c, c.g[A0][0]);
            c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
            callee::TAG_FIELD_FIND.call(c, 0x0025_d0ec)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0;
            callee::TAG_FIELD_GET_NUMBER.call(c, 0x0025_d0f8)?;
            c.g[V1][0] = u64::MAX;
            Addr(r32(c, S0).wrapping_add(0xb8)).sw(c, c.g[V0][0]);
            Addr(r32(c, S0).wrapping_add(0xc8)).sw(c, c.g[V1][0]);
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = 0;
            callee::LOBBY_MAN_REQUEST_NEWS.call(c, 0x0025_d110)?;
            frame.restore(c, S0, 0x170);
        } else {
            c.cycles += 25;
            c.g[A0][0] = 0xc;
            c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x488));
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_d12c)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[A0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
            c.g[V0][0] = RODATA_PAGE;
            c.g[A2][0] = Addr(r32(c, S0).wrapping_add(LOBBY_MSG_LIST)).lw(c);
            c.g[V0][0] = sx(0x0048_1290);
            c.g[V1][0] = 0x102;
            Addr(r32(c, S1).wrapping_add(8)).sw(c, c.g[A0][0]);
            c.g[A1][0] = RODATA_PAGE;
            Addr(r32(c, S1)).sw(c, c.g[V1][0]);
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            Addr(r32(c, S1).wrapping_add(4)).sw(c, c.g[V0][0]);
            c.g[A0][0] = 0xc;
            Addr(frame.at(c, 0x10)).sw(c, c.g[A2][0]);
            c.g[A3][0] = 0;
            c.g[A2][0] = 0x20000000;
            callee::EA_MEM_ALLOC.call(c, 0x0025_d16c)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
            if c.g[V0][0] != 0 {
                Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S1][0]);
            }
            c.cycles += 10;
            c.g[V0][0] = Addr(frame.at(c, 0x10)).lw(c);
            Addr(r32(c, A1)).sw(c, c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A0)).sw(c, c.g[A1][0]);
            c.g[V0][0] = Addr(frame.at(c, 0x10)).lw(c);
            Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
            Addr(sp(c)).sw(c, c.g[A1][0]);
            frame.restore(c, S0, 0x170);
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x160);
        frame.restore(c, S2, 0x150);
        frame.restore_ra(c, 0x140);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_SelectPersona(LobbyMan* self, const char* name)` (0x25cd50):
/// store `name` at self+0x80, tag PERS = `name`, MID = `NetConnMAC()`,
/// PID = "SSX-PS2-2004" and, when the CPAT hash is set (self+0x18), CDEV =
/// the hash at self+0x1c; send request 9 ("pers") and post the 0xd9 notice.
pub fn lobby_man_select_persona(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 34;
        let frame = Frame::open(c, 0x260);
        frame.save(c, S0, 0x250);
        frame.save(c, S2, 0x230);
        c.g[S0][0] = c.g[A1][0];
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S1, 0x240);
        frame.save_ra(c, 0x220);
        c.g[A0][0] = sx(r32(c, S2).wrapping_add(0x80));
        callee::C_BX_STRING_ASSIGN_CSTR.call(c, 0x0025_cd74)?;
        c.g[A2][0] = LOBBY_STRINGS_PAGE;
        c.g[A0][0] = c.g[SP][0];
        c.g[A3][0] = c.g[S0][0];
        Addr(sp(c)).sb(c, 0);
        c.g[A2][0] = sx(0x004a_3108);
        c.g[A1][0] = 0x200;
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_cd90)?;
        c.g[S0][0] = LOBBY_STRINGS_PAGE;
        c.g[S0][0] = sx(0x004a_30c8);
        callee::NET_CONN_MAC.call(c, 0x0025_cd9c)?;
        c.g[A2][0] = c.g[S0][0];
        c.g[A3][0] = c.g[V0][0];
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x200;
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_cdb0)?;
        c.g[A2][0] = LOBBY_STRINGS_PAGE;
        c.g[A3][0] = RODATA_PAGE;
        c.g[A2][0] = sx(0x004a_30d0);
        c.g[A3][0] = sx(0x0048_13a0);
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x200;
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_cdcc)?;
        c.g[V1][0] = Addr(r32(c, S2).wrapping_add(0x18)).lw(c);
        let has_flag = c.g[V1][0] != 0;
        c.g[A0][0] = c.g[SP][0];
        if has_flag {
            c.cycles += 5;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A2][0] = sx(0x004a_3110);
            c.g[A1][0] = 0x200;
            c.g[A3][0] = sx(r32(c, S2).wrapping_add(0x1c));
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_cdec)?;
        }
        c.cycles += 34;
        c.g[AT][0] = 0x41a00000;
        c.mtc1(AT, 12);
        c.g[T0][0] = 0x270000;
        c.g[A2][0] = 0x70650000;
        c.g[A3][0] = c.g[SP][0];
        c.g[T0][0] = sx(0x0026_8c98);
        c.g[A1][0] = 0x9;
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = c.g[A2][0] | 0x7273;
        callee::LOBBY_MAN_SEND_REQUEST.call(c, 0x0025_ce14)?;
        c.g[S0][0] = 0xd9;
        c.g[A1][0] = RODATA_PAGE;
        c.g[A0][0] = 0x8;
        c.g[A1][0] = sx(NET_EVENT_TAG);
        c.g[A2][0] = 0x20000000;
        c.g[A3][0] = 0;
        callee::EA_MEM_ALLOC.call(c, 0x0025_ce30)?;
        c.g[S1][0] = c.g[V0][0];
        c.g[V1][0] = Addr(r32(c, S2).wrapping_add(LOBBY_MSG_LIST)).lw(c);
        c.g[V0][0] = RODATA_PAGE;
        Addr(r32(c, S1)).sw(c, c.g[S0][0]);
        c.g[V0][0] = sx(NET_EVENT_VTABLE);
        c.g[A1][0] = RODATA_PAGE;
        Addr(r32(c, S1).wrapping_add(4)).sw(c, c.g[V0][0]);
        c.g[A1][0] = sx(STL_BLOCK_TAG);
        Addr(frame.at(c, 0x210)).sw(c, c.g[V1][0]);
        c.g[A0][0] = 0xc;
        c.g[A2][0] = 0x20000000;
        c.g[A3][0] = 0;
        callee::EA_MEM_ALLOC.call(c, 0x0025_ce64)?;
        c.g[A1][0] = c.g[V0][0];
        c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
        if c.g[V0][0] != 0 {
            Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S1][0]);
        }
        c.cycles += 15;
        c.g[V0][0] = Addr(frame.at(c, 0x210)).lw(c);
        frame.restore(c, S0, 0x250);
        Addr(r32(c, A1)).sw(c, c.g[V0][0]);
        frame.restore(c, S1, 0x240);
        c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
        frame.restore(c, S2, 0x230);
        Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
        frame.restore_ra(c, 0x220);
        c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
        Addr(r32(c, A0)).sw(c, c.g[A1][0]);
        c.g[V0][0] = Addr(frame.at(c, 0x210)).lw(c);
        Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
        Addr(frame.at(c, 0x200)).sw(c, c.g[A1][0]);
        frame.close(c);
        Ok(())
    })
}

/// `void LobbyMan_OnLoginReply(LobbyMan* self, sMessage* msg)` (0x25c8a8,
/// 1152 B): on success split PERSONAS (comma-separated, at most four names)
/// into the persona slots self+0x70.. (count at self+0x6c), store MAIL at
/// self+0x2bc and the two SPAM flags ('Y') at self+0x2e8/0x2ec, copy self+0x48
/// to self+0x2b0 and self+0x4c to self+0x2b4 and self+0x2b8, hash CPAT into
/// self+0x1c (self+0x18 = 1, or 0 without CPAT), set self+8 and post 0xd4.
/// A "lock" error posts a 0x102 event carrying the DATE and INTRO strings;
/// any other error the plain 0x102 failure.
pub fn lobby_man_on_login_reply(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x3c0);
        c.cycles += 18;
        c.g[V0][0] = 0x1;
        frame.save(c, S2, 0x390);
        frame.save(c, S1, 0x3a0);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S0, 0x3b0);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S3, 0x380);
        frame.save(c, S4, 0x370);
        frame.save(c, S5, 0x360);
        frame.save(c, S6, 0x350);
        frame.save(c, S7, 0x340);
        frame.save(c, FP, 0x330);
        frame.save_ra(c, 0x320);
        Addr(r32(c, S2)).sw(c, c.g[V0][0]);
        c.g[S3][0] = Addr(r32(c, S1).wrapping_add(8)).lw(c);
        let failed = c.g[S3][0] != 0;
        c.g[V0][0] = 0x6c6f0000;
        if !failed {
            // --- success: persona list -------------------------------------
            c.cycles += 27;
            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
            c.g[A1][0] = RODATA_PAGE;
            c.g[A1][0] = sx(0x0048_0880);
            c.g[S0][0] = LOBBY_STRINGS_PAGE;
            callee::TAG_FIELD_FIND.call(c, 0x0025_c904)?;
            c.g[S6][0] = sx(r32(c, S2).wrapping_add(0x2bc));
            c.g[A3][0] = sx(0x004a_2f40);
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = 0x100;
            callee::TAG_FIELD_GET_STRING.call(c, 0x0025_c91c)?;
            c.g[S7][0] = sx(r32(c, S2).wrapping_add(0x2b0));
            c.g[V0][0] = sx(sp(c).wrapping_add(0x200));
            c.g[V1][0] = sx(r32(c, S2).wrapping_add(0x2b4));
            Addr(frame.at(c, 0x31c)).sw(c, c.g[V0][0]);
            c.g[S4][0] = sx(sp(c).wrapping_add(0x100));
            c.g[V0][0] = Addr(sp(c)).lb(c);
            c.g[S0][0] = c.g[SP][0];
            Addr(r32(c, S2).wrapping_add(0x6c)).sw(c, 0);
            c.g[FP][0] = sx(r32(c, S2).wrapping_add(0x48));
            Addr(frame.at(c, 0x310)).sw(c, c.g[V1][0]);
            c.g[S5][0] = sx(r32(c, S2).wrapping_add(0x4c));
            c.g[V1][0] = sx(r32(c, S2).wrapping_add(0x2b8));
            Addr(frame.at(c, 0x314)).sw(c, c.g[V1][0]);
            c.g[V1][0] = sx(r32(c, S2).wrapping_add(0xec));
            let empty_list = c.g[V0][0] == 0;
            Addr(frame.at(c, 0x318)).sw(c, c.g[V1][0]);
            // The empty-list and four-names exits charge one more cycle and
            // reload the tag; the exit at the list's NUL has the tag in a0.
            let mut tail = true;
            if !empty_list {
                c.cycles += 3;
                c.g[S3][0] = 0x2c;
                c.g[V0][0] = Addr(r32(c, S0)).lb(c);
                // Outer loop head 0x25c968: one persona name per iteration.
                loop {
                    // Find the end of the name at s0 (a1). `true` when the
                    // list's NUL ends it: straight to the append. `false`
                    // when it ends at a ',' (stored as NUL, s0 past it) or at
                    // a NUL at the head: one more cycle first.
                    let at_nul = 'scan: {
                        c.cycles += 2;
                        let at_end = c.g[V0][0] == 0;
                        c.g[A1][0] = c.g[S0][0];
                        if at_end {
                            break 'scan false;
                        }
                        'comma: {
                            c.cycles += 2;
                            let at_comma = c.g[V0][0] == c.g[S3][0];
                            c.g[V1][0] = 0x2c;
                            if at_comma {
                                break 'comma;
                            }
                            c.cycles += 2;
                            c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                            // Inner head 0x25c980: scan to ',' or NUL.
                            loop {
                                c.cycles += 3;
                                c.g[V0][0] = Addr(r32(c, S0)).lb(c);
                                if c.g[V0][0] == 0 {
                                    break 'scan true;
                                }
                                c.cycles += 2;
                                if c.g[V0][0] == c.g[V1][0] {
                                    break 'comma;
                                }
                                c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                                if event_due(c) {
                                    deliver_event_here(c, 0x0025_c980);
                                }
                            }
                        }
                        // At a ',' (0x25c994): end the name there.
                        c.cycles += 3;
                        c.g[V0][0] = Addr(r32(c, S0)).lb(c);
                        if c.g[V0][0] == 0 {
                            break 'scan true;
                        }
                        c.cycles += 2;
                        Addr(r32(c, S0)).sb(c, 0);
                        c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                        false
                    };
                    if !at_nul {
                        c.cycles += 1;
                    }
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(0x6c)).lw(c);
                    // Append this name and advance.
                    c.cycles += 9;
                    c.g[A0][0] = sx(r32(c, V0) << 2);
                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x70));
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(1));
                    Addr(r32(c, S2).wrapping_add(0x6c)).sw(c, c.g[V0][0]);
                    c.g[A0][0] = sx(r32(c, S2).wrapping_add(r32(c, A0)));
                    callee::C_BX_STRING_ASSIGN_CSTR.call(c, 0x0025_c9c4)?;
                    c.g[V1][0] = Addr(r32(c, S0)).lb(c);
                    if c.g[V1][0] == 0 {
                        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
                        tail = false;
                        break;
                    }
                    c.cycles += 4;
                    c.g[V0][0] = Addr(r32(c, S2).wrapping_add(0x6c)).lw(c);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 4) as u64;
                    if c.g[V0][0] == 0 {
                        break;
                    }
                    c.g[V0][0] = Addr(r32(c, S0)).lb(c);
                    if event_due(c) {
                        deliver_event_here(c, 0x0025_c968);
                    }
                }
            }
            if tail {
                c.cycles += 1;
                c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
            }
            // --- account fields --------------------------------------------
            c.cycles += 45;
            c.g[V0][0] = LOBBY_STRINGS_PAGE;
            c.g[A1][0] = LOBBY_STRINGS_PAGE;
            c.g[S3][0] = sx(0x004a_2f40);
            c.g[A1][0] = sx(0x004a_3050);
            callee::TAG_FIELD_FIND.call(c, 0x0025_c9f8)?;
            c.g[A2][0] = 0x100;
            c.g[A3][0] = c.g[S3][0];
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S4][0];
            callee::TAG_FIELD_GET_STRING.call(c, 0x0025_ca0c)?;
            c.g[A1][0] = c.g[S4][0];
            c.g[A0][0] = c.g[S6][0];
            callee::C_BX_STRING_ASSIGN_CSTR.call(c, 0x0025_ca18)?;
            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
            c.g[A1][0] = LOBBY_STRINGS_PAGE;
            c.g[A1][0] = sx(0x004a_3048);
            callee::TAG_FIELD_FIND.call(c, 0x0025_ca28)?;
            c.g[A1][0] = Addr(frame.at(c, 0x31c)).lw(c);
            c.g[A2][0] = 0x3;
            c.g[A3][0] = c.g[S3][0];
            c.g[A0][0] = c.g[V0][0];
            callee::TAG_FIELD_GET_STRING.call(c, 0x0025_ca3c)?;
            c.g[V1][0] = Addr(sp(c).wrapping_add(0x200)).lb(c);
            c.g[A0][0] = c.g[S7][0];
            c.g[V0][0] = Addr(sp(c).wrapping_add(0x201)).lb(c);
            c.g[A1][0] = c.g[FP][0];
            c.g[V1][0] = c.g[V1][0] ^ 0x59;
            c.g[V0][0] = c.g[V0][0] ^ 0x59;
            c.g[V1][0] = (c.g[V1][0] < 1) as u64;
            c.g[V0][0] = (c.g[V0][0] < 1) as u64;
            Addr(r32(c, S2).wrapping_add(0x2e8)).sw(c, c.g[V1][0]);
            Addr(r32(c, S2).wrapping_add(0x2ec)).sw(c, c.g[V0][0]);
            callee::C_BX_STRING_ASSIGN.call(c, 0x0025_ca68)?;
            c.g[A0][0] = Addr(frame.at(c, 0x310)).lw(c);
            c.g[A1][0] = c.g[S5][0];
            callee::C_BX_STRING_ASSIGN.call(c, 0x0025_ca74)?;
            c.g[A0][0] = Addr(frame.at(c, 0x314)).lw(c);
            c.g[A1][0] = c.g[S5][0];
            callee::C_BX_STRING_ASSIGN.call(c, 0x0025_ca80)?;
            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
            c.g[A1][0] = LOBBY_STRINGS_PAGE;
            c.g[A1][0] = sx(0x004a_30f0);
            callee::TAG_FIELD_FIND.call(c, 0x0025_ca90)?;
            let no_persona = c.g[V0][0] == 0;
            c.g[S0][0] = sx(sp(c).wrapping_add(0x210));
            if no_persona {
                c.cycles += 2;
                Addr(r32(c, S2).wrapping_add(0x18)).sw(c, 0);
                c.g[V0][0] = 0x1;
            } else {
                c.cycles += 15;
                c.g[A3][0] = c.g[S3][0];
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = 0x100;
                c.g[A0][0] = c.g[V0][0];
                callee::TAG_FIELD_GET_STRING.call(c, 0x0025_caac)?;
                c.g[A0][0] = c.g[S0][0];
                callee::STRLEN.call(c, 0x0025_cab4)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[A2][0] = sx(r32(c, S2).wrapping_add(0x1c));
                c.g[A3][0] = 0x21;
                callee::LOBBY_HASH_MEMORY_RANGES.call(c, 0x0025_cac8)?;
                c.g[V0][0] = 0x1;
                Addr(r32(c, S2).wrapping_add(0x18)).sw(c, c.g[V0][0]);
            }
            // --- post 0xd4 --------------------------------------------------
            c.cycles += 26;
            c.g[A1][0] = RODATA_PAGE;
            c.g[A1][0] = sx(NET_EVENT_TAG);
            c.g[A2][0] = 0x20000000;
            c.g[A0][0] = 0x8;
            c.g[A3][0] = 0;
            Addr(r32(c, S2).wrapping_add(8)).sw(c, c.g[V0][0]);
            callee::EA_MEM_ALLOC.call(c, 0x0025_caf8)?;
            c.g[V1][0] = Addr(frame.at(c, 0x318)).lw(c);
            c.g[S0][0] = c.g[V0][0];
            c.g[V0][0] = RODATA_PAGE;
            c.g[A1][0] = RODATA_PAGE;
            c.g[A2][0] = Addr(r32(c, V1).wrapping_add(4)).lw(c);
            c.g[V0][0] = sx(NET_EVENT_VTABLE);
            c.g[V1][0] = 0xd4;
            Addr(r32(c, S0).wrapping_add(4)).sw(c, c.g[V0][0]);
            Addr(r32(c, S0)).sw(c, c.g[V1][0]);
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            Addr(frame.at(c, 0x220)).sw(c, c.g[A2][0]);
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x20000000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_cb34)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
            if c.g[V0][0] != 0 {
                Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S0][0]);
            }
            c.cycles += 10;
            c.g[V0][0] = Addr(frame.at(c, 0x220)).lw(c);
            Addr(r32(c, A1)).sw(c, c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A0)).sw(c, c.g[A1][0]);
            c.g[V0][0] = Addr(frame.at(c, 0x220)).lw(c);
            Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
            Addr(frame.at(c, 0x210)).sw(c, c.g[A1][0]);
        } else {
            // --- failure ----------------------------------------------------
            c.cycles += 3;
            c.g[V0][0] = c.g[V0][0] | 0x636b;
            let is_lock = c.g[S3][0] == c.g[V0][0];
            if is_lock {
                c.cycles += 52;
                c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = LOBBY_STRINGS_PAGE;
                c.g[A1][0] = sx(0x004a_30f8);
                callee::TAG_FIELD_FIND.call(c, 0x0025_cb88)?;
                c.g[S0][0] = LOBBY_STRINGS_PAGE;
                c.g[A1][0] = c.g[SP][0];
                c.g[S0][0] = sx(0x004a_2f40);
                c.g[A2][0] = 0x100;
                c.g[A3][0] = c.g[S0][0];
                c.g[A0][0] = c.g[V0][0];
                callee::TAG_FIELD_GET_STRING.call(c, 0x0025_cba4)?;
                c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = LOBBY_STRINGS_PAGE;
                c.g[A1][0] = sx(0x004a_3100);
                callee::TAG_FIELD_FIND.call(c, 0x0025_cbb4)?;
                c.g[S1][0] = sx(sp(c).wrapping_add(0x100));
                c.g[A3][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S1][0];
                c.g[A0][0] = c.g[V0][0];
                c.g[A2][0] = 0x100;
                callee::TAG_FIELD_GET_STRING.call(c, 0x0025_cbcc)?;
                c.g[A1][0] = RODATA_PAGE;
                c.g[A2][0] = 0x20000000;
                c.g[A3][0] = 0;
                c.g[A1][0] = sx(NET_EVENT_TAG);
                c.g[A0][0] = 0x14;
                callee::EA_MEM_ALLOC.call(c, 0x0025_cbe4)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[V1][0] = RODATA_PAGE;
                c.g[V1][0] = sx(0x0048_11d0);
                c.g[V0][0] = 0x102;
                c.g[A1][0] = c.g[SP][0];
                Addr(r32(c, S0).wrapping_add(4)).sw(c, c.g[V1][0]);
                c.g[A0][0] = sx(r32(c, S0).wrapping_add(0xc));
                Addr(r32(c, S0)).sw(c, c.g[V0][0]);
                Addr(r32(c, S0).wrapping_add(8)).sw(c, c.g[S3][0]);
                callee::C_BX_STRING_CTOR_CSTR.call(c, 0x0025_cc0c)?;
                c.g[A1][0] = c.g[S1][0];
                c.g[A0][0] = sx(r32(c, S0).wrapping_add(0x10));
                callee::C_BX_STRING_CTOR_CSTR.call(c, 0x0025_cc18)?;
                c.g[V1][0] = Addr(r32(c, S2).wrapping_add(LOBBY_MSG_LIST)).lw(c);
                c.g[A1][0] = RODATA_PAGE;
                c.g[A1][0] = sx(STL_BLOCK_TAG);
                c.g[A0][0] = 0xc;
                Addr(frame.at(c, 0x210)).sw(c, c.g[V1][0]);
                c.g[A2][0] = 0x20000000;
                c.g[A3][0] = 0;
                callee::EA_MEM_ALLOC.call(c, 0x0025_cc38)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                if c.g[V0][0] != 0 {
                    Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S0][0]);
                }
                c.cycles += 10;
                c.g[V0][0] = Addr(frame.at(c, 0x210)).lw(c);
                Addr(r32(c, A1)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
                c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                Addr(r32(c, A0)).sw(c, c.g[A1][0]);
                c.g[V0][0] = Addr(frame.at(c, 0x210)).lw(c);
                Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
                Addr(frame.at(c, 0x200)).sw(c, c.g[A1][0]);
            } else {
                c.g[A1][0] = RODATA_PAGE;
                c.cycles += 25;
                c.g[A0][0] = 0xc;
                c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x488));
                c.g[A2][0] = 0x20000000;
                c.g[A3][0] = 0;
                callee::EA_MEM_ALLOC.call(c, 0x0025_cc84)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A0][0] = Addr(r32(c, S1).wrapping_add(8)).lw(c);
                c.g[V0][0] = RODATA_PAGE;
                c.g[A2][0] = Addr(r32(c, S2).wrapping_add(LOBBY_MSG_LIST)).lw(c);
                c.g[V0][0] = sx(0x0048_1290);
                c.g[V1][0] = 0x102;
                Addr(r32(c, S0).wrapping_add(8)).sw(c, c.g[A0][0]);
                c.g[A1][0] = RODATA_PAGE;
                Addr(r32(c, S0)).sw(c, c.g[V1][0]);
                c.g[A1][0] = sx(STL_BLOCK_TAG);
                Addr(r32(c, S0).wrapping_add(4)).sw(c, c.g[V0][0]);
                c.g[A0][0] = 0xc;
                Addr(frame.at(c, 0x10)).sw(c, c.g[A2][0]);
                c.g[A3][0] = 0;
                c.g[A2][0] = 0x20000000;
                callee::EA_MEM_ALLOC.call(c, 0x0025_ccc4)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                if c.g[V0][0] != 0 {
                    Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S0][0]);
                }
                c.cycles += 9;
                c.g[V0][0] = Addr(frame.at(c, 0x10)).lw(c);
                Addr(r32(c, A1)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
                c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                Addr(r32(c, A0)).sw(c, c.g[A1][0]);
                c.g[V0][0] = Addr(frame.at(c, 0x10)).lw(c);
                Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
                Addr(sp(c)).sw(c, c.g[A1][0]);
            }
        }
        c.cycles += 12;
        frame.restore(c, S0, 0x3b0);
        frame.restore(c, S1, 0x3a0);
        frame.restore(c, S2, 0x390);
        frame.restore(c, S3, 0x380);
        frame.restore(c, S4, 0x370);
        frame.restore(c, S5, 0x360);
        frame.restore(c, S6, 0x350);
        frame.restore(c, S7, 0x340);
        frame.restore(c, FP, 0x330);
        frame.restore_ra(c, 0x320);
        frame.close(c);
        Ok(())
    })
}

// The LobbyMan fields `LobbyMan_Update` reads and writes.

/// Event-check head of the slot scan loop in `LobbyMan_Login`.
pub(crate) const LOGIN_SLOT_SCAN_HEAD: u32 = 0x0025_c740;

/// `void LobbyMan_CreateLobbyApi(LobbyMan* self)` (0x25a948): build the
/// session tag record (PROD, VERS "PS2/Beta 1.04-Sep 17 2003", LANG and
/// SLUS), create the lobby API on it, register its four callbacks, then
/// create the lists.
pub fn lobby_man_create_lobby_api(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 84;
        let frame = Frame::open(c, 0x180);
        c.g[A2][0] = LOBBY_STRINGS_PAGE;
        frame.save(c, S1, 0x160);
        c.g[A3][0] = RODATA_PAGE;
        frame.save(c, S2, 0x150);
        c.g[S1][0] = c.g[A0][0];
        c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        frame.save(c, S0, 0x170);
        frame.save_ra(c, 0x140);
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2fc8));
        c.sb((c.g[SP][0] as u32).wrapping_add(0x40), 0);
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x13a0));
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = 0x100;
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_a984)?;
        c.g[A1][0] = RODATA_PAGE;
        c.g[A2][0] = LOBBY_STRINGS_PAGE;
        c.g[A3][0] = RODATA_PAGE;
        c.g[T0][0] = RODATA_PAGE;
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x828));
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2fd0));
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x818));
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x13b0));
        callee::SPRINTF_6.call(c, 0x0025_a9ac)?;
        c.g[A2][0] = LOBBY_STRINGS_PAGE;
        c.g[A3][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2fd8));
        c.g[A1][0] = 0x100;
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_a9c4)?;
        c.g[S0][0] = LOBBY_STRINGS_PAGE;
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2fe0));
        callee::LOBBY_MAN_GET_LANGUAGE.call(c, 0x0025_a9d0)?;
        c.g[A2][0] = c.g[S0][0];
        c.g[A3][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = 0x100;
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_a9e4)?;
        c.g[A2][0] = LOBBY_STRINGS_PAGE;
        c.g[A3][0] = RODATA_PAGE;
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1390));
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2fe8));
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = 0x100;
        call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_aa00)?;
        c.g[A2][0] = 0x260000;
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x6c70));
        c.g[A1][0] = 0;
        callee::LOBBY_API_CREATE.call(c, 0x0025_aa14)?;
        c.g[A2][0] = 0x270000;
        c.g[A0][0] = c.g[V0][0];
        c.sw((c.g[S1][0] as u32).wrapping_add(LOBBY_API), c.g[V0][0]);
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x74f8));
        c.g[A3][0] = c.g[S1][0];
        c.g[A1][0] = 0;
        callee::LOBBY_API_SET_CALLBACK.call(c, 0x0025_aa30)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(LOBBY_API));
        c.g[A2][0] = 0x270000;
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x74d0));
        c.g[A3][0] = c.g[S1][0];
        c.g[A1][0] = 0x1;
        callee::LOBBY_API_SET_CALLBACK.call(c, 0x0025_aa48)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(LOBBY_API));
        c.g[A2][0] = 0x270000;
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x74a8));
        c.g[A3][0] = c.g[S1][0];
        c.g[A1][0] = 0x3;
        callee::LOBBY_API_SET_CALLBACK.call(c, 0x0025_aa60)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(LOBBY_API));
        c.g[A2][0] = 0x270000;
        c.g[A3][0] = c.g[S1][0];
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x7480));
        c.g[A1][0] = 0x4;
        callee::LOBBY_API_SET_CALLBACK.call(c, 0x0025_aa78)?;
        c.g[A0][0] = c.g[S1][0];
        callee::LOBBY_MAN_CREATE_LISTS.call(c, 0x0025_aa80)?;
        frame.restore(c, S0, 0x170);
        frame.restore(c, S1, 0x160);
        frame.restore(c, S2, 0x150);
        frame.restore_ra(c, 0x140);
        frame.close(c);
        Ok(())
    });
}

/// `void LobbyMan_PostChatEvent(LobbyMan* self, const char* a1, const char* a2)`
/// (0x25ab40): allocate a chat event (type 0xde), copy the two chat strings
/// into it, and link it into the message list at `self+0xf0`.
pub fn lobby_man_post_chat_event(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x90);
        'post: {
            c.cycles += 52;
            c.g[A3][0] = 0;
            frame.save(c, S0, 0x80);
            frame.save(c, S1, 0x70);
            c.g[S0][0] = c.g[A1][0];
            frame.save(c, S2, 0x60);
            c.g[S1][0] = c.g[A2][0];
            c.g[S2][0] = c.g[A0][0];
            c.g[A1][0] = RODATA_PAGE;
            frame.save(c, S3, 0x50);
            c.g[A2][0] = 0x2000_0000;
            frame.save_ra(c, 0x40);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x498));
            c.g[A0][0] = 0x10;
            callee::EA_MEM_ALLOC.call(c, 0x0025_ab7c)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[S3][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S0][0];
            callee::C_BX_STRING_CTOR_CSTR.call(c, 0x0025_ab8c)?;
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[A1][0] = c.g[S1][0];
            c.g[A0][0] = c.g[S0][0];
            callee::C_BX_STRING_CTOR_CSTR.call(c, 0x0025_ab9c)?;
            c.g[V1][0] = RODATA_PAGE;
            c.g[V0][0] = 0xde;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1230));
            c.g[A1][0] = c.g[SP][0];
            c.sw((c.g[S3][0] as u32).wrapping_add(0x4), c.g[V1][0]);
            c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
            c.sw(c.g[S3][0] as u32, c.g[V0][0]);
            callee::C_BX_STRING_CTOR_COPY.call(c, 0x0025_abbc)?;
            c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0xc));
            c.g[A1][0] = c.g[S0][0];
            callee::C_BX_STRING_CTOR_COPY.call(c, 0x0025_abc8)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x2;
            call_ptr(c, callee::C_BX_STRING_DTOR, 0x0025_abd4)?;
            c.g[A1][0] = 0x2;
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, callee::C_BX_STRING_DTOR, 0x0025_abe0)?;
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(LOBBY_MSG_LIST));
            c.g[A1][0] = RODATA_PAGE;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
            c.g[A0][0] = 0xc;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[V0][0]);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_ac00)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
            if c.g[V0][0] != 0 {
                c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[S3][0]);
            }
            break 'post;
        }
        c.cycles += 16;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
        frame.restore(c, S0, 0x80);
        c.sw(c.g[A1][0] as u32, c.g[V0][0]);
        frame.restore(c, S1, 0x70);
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
        frame.restore(c, S2, 0x60);
        c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V1][0]);
        frame.restore(c, S3, 0x50);
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
        frame.restore_ra(c, 0x40);
        c.sw(c.g[A0][0] as u32, c.g[A1][0]);
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
        c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A1][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[A1][0]);
        frame.close(c);
        Ok(())
    });
}

/// `void LobbyMan_CreateAccount(LobbyMan* self, AccountInfo* info)` (0x25b9c8):
/// build the "acct" tag record (NAME, PASS, SPAM as two Y/N letters, MAIL,
/// PMAIL when non-empty, GEND M/F, BORN as YYYYMMDD, DEFPER, ALTS, MINAGE
/// and LANG), send it as request 4, then post a 0xca message.
pub fn lobby_man_create_account(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x2b0);
        'sent: {
            c.cycles += 67;
            c.g[V0][0] = 0x59;
            frame.save(c, S0, 0x2a0);
            c.g[A2][0] = 0x4e;
            frame.save(c, S1, 0x290);
            c.g[S0][0] = c.g[A1][0];
            frame.save(c, S2, 0x280);
            c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
            frame.save(c, S3, 0x270);
            c.g[A1][0] = LOBBY_STRINGS_PAGE;
            frame.save(c, S4, 0x260);
            c.g[A3][0] = 0x4e;
            frame.save_ra(c, 0x250);
            c.g[S4][0] = c.g[A0][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3030));
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
            if c.g[A0][0] != 0 {
                c.g[A2][0] = c.g[V0][0];
            }
            if c.g[V1][0] != 0 {
                c.g[A3][0] = c.g[V0][0];
            }
            c.g[A0][0] = c.g[S1][0];
            callee::SPRINTF_6.call(c, 0x0025_ba1c)?;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
            c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x210));
            c.g[V0][0] = 0x4d;
            c.g[A1][0] = LOBBY_STRINGS_PAGE;
            c.g[A2][0] = 0x46;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3038));
            if c.g[V1][0] == 0 {
                c.g[A2][0] = c.g[V0][0];
            }
            c.g[A0][0] = c.g[S3][0];
            callee::SPRINTF_6.call(c, 0x0025_ba40)?;
            c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x220));
            c.g[T0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x2c));
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
            c.g[A1][0] = RODATA_PAGE;
            c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x28));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x870));
            c.g[A0][0] = c.g[S2][0];
            callee::SPRINTF_6.call(c, 0x0025_ba60)?;
            c.g[A3][0] = c.lw(c.g[S0][0] as u32);
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.sb(c.g[SP][0] as u32, 0);
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2f58));
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_ba7c)?;
            c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3040));
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_ba94)?;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3048));
            c.g[A3][0] = c.g[S1][0];
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_baac)?;
            c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3050));
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bac4)?;
            c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_sub(0x8));
            let empty_extra = c.g[V0][0] == 0;
            c.g[A0][0] = c.g[SP][0];
            if empty_extra {
                break 'sent;
            }
            c.cycles += 4;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3058));
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bae4)?;
            break 'sent;
        }
        'posted: {
            c.cycles += 72;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3060));
            c.g[A3][0] = c.g[S3][0];
            c.g[A1][0] = 0x200;
            c.g[S1][0] = 0xca;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bb00)?;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3068));
            c.g[A3][0] = c.g[S2][0];
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bb18)?;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3070));
            c.g[A1][0] = 0x200;
            c.g[A3][0] = 0;
            callee::TAG_FIELD_SET_NUMBER.call(c, 0x0025_bb30)?;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3078));
            c.g[A1][0] = 0x200;
            c.g[A3][0] = 0x4;
            callee::TAG_FIELD_SET_NUMBER.call(c, 0x0025_bb48)?;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3080));
            c.g[A1][0] = 0x200;
            c.g[A3][0] = 0xd;
            callee::TAG_FIELD_SET_NUMBER.call(c, 0x0025_bb60)?;
            c.g[S0][0] = LOBBY_STRINGS_PAGE;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2fe0));
            callee::LOBBY_MAN_GET_LANGUAGE.call(c, 0x0025_bb6c)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = c.g[S0][0];
            c.g[A3][0] = c.g[V0][0];
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_bb80)?;
            c.g[AT][0] = 0x41a0_0000;
            c.mtc1(1, 12);
            c.g[T0][0] = 0x270000;
            c.g[A2][0] = 0x6163_0000;
            c.g[A3][0] = c.g[SP][0];
            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7430));
            c.g[A1][0] = 0x4;
            c.g[A0][0] = c.g[S4][0];
            c.g[A2][0] |= 0x6374;
            callee::LOBBY_MAN_SEND_REQUEST.call(c, 0x0025_bba8)?;
            c.g[A1][0] = RODATA_PAGE;
            c.g[A0][0] = 0x8;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_bbc0)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(LOBBY_MSG_LIST));
            c.g[V0][0] = RODATA_PAGE;
            c.sw(c.g[S0][0] as u32, c.g[S1][0]);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12b0));
            c.g[A1][0] = RODATA_PAGE;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x240), c.g[V1][0]);
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_bbf4)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
            if c.g[V0][0] != 0 {
                c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[S0][0]);
            }
            break 'posted;
        }
        c.cycles += 17;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x240));
        frame.restore(c, S0, 0x2a0);
        c.sw(c.g[A1][0] as u32, c.g[V0][0]);
        frame.restore(c, S1, 0x290);
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
        frame.restore(c, S2, 0x280);
        c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V1][0]);
        frame.restore(c, S3, 0x270);
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
        frame.restore(c, S4, 0x260);
        c.sw(c.g[A0][0] as u32, c.g[A1][0]);
        frame.restore_ra(c, 0x250);
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x240));
        c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A1][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x230), c.g[A1][0]);
        frame.close(c);
        Ok(())
    });
}

/// Shared body of the two "lost account" requests: build a one-field tag
/// record from `a1`, send the "lost" request, and post the reply message.
/// The siblings differ only in the tag key, message type, request id,
/// callback and return addresses (all parameters here).
pub(crate) fn lobby_man_send_lost(
    c: &mut Cpu,
    key: u32,
    msg_type: u64,
    request_id: u64,
    callback_delta: u32,
    rets: [u32; 4],
) -> crate::call::Flow {
    let frame = Frame::open(c, 0x260);
    'posted: {
        c.cycles += 47;
        c.g[A3][0] = c.g[A1][0];
        frame.save(c, S0, 0x250);
        c.g[A2][0] = 0x4a0000;
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x240);
        frame.save(c, S2, 0x230);
        c.g[A0][0] = c.g[SP][0];
        frame.save_ra(c, 0x220);
        c.g[A2][0] = sx(key);
        c.sb(c.g[SP][0] as u32, 0);
        c.g[A1][0] = 0x200;
        call_ptr(c, callee::TAG_FIELD_SET_STRING, rets[0])?;
        c.g[S1][0] = msg_type;
        c.g[AT][0] = 0x41a0_0000;
        c.mtc1(1, 12);
        c.g[T0][0] = 0x270000;
        c.g[A2][0] = 0x6c6f_0000;
        c.g[A3][0] = c.g[SP][0];
        c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(callback_delta));
        c.g[A1][0] = request_id;
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] |= 0x7374;
        callee::LOBBY_MAN_SEND_REQUEST.call(c, rets[1])?;
        c.g[A1][0] = 0x480000;
        c.g[A0][0] = 0x8;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        callee::EA_MEM_ALLOC.call(c, rets[2])?;
        c.g[S2][0] = c.g[V0][0];
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(LOBBY_MSG_LIST));
        c.g[V0][0] = 0x480000;
        c.sw(c.g[S2][0] as u32, c.g[S1][0]);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12b0));
        c.g[A1][0] = 0x480000;
        c.sw((c.g[S2][0] as u32).wrapping_add(0x4), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x210), c.g[V1][0]);
        c.g[A0][0] = 0xc;
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        callee::EA_MEM_ALLOC.call(c, rets[3])?;
        c.g[A1][0] = c.g[V0][0];
        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
        if c.g[V0][0] != 0 {
            c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[S2][0]);
        }
        break 'posted;
    }
    c.cycles += 15;
    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x210));
    frame.restore(c, S0, 0x250);
    c.sw(c.g[A1][0] as u32, c.g[V0][0]);
    frame.restore(c, S1, 0x240);
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
    frame.restore(c, S2, 0x230);
    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V1][0]);
    frame.restore_ra(c, 0x220);
    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
    c.sw(c.g[A0][0] as u32, c.g[A1][0]);
    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x210));
    c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A1][0]);
    c.sw((c.g[SP][0] as u32).wrapping_add(0x200), c.g[A1][0]);
    frame.close(c);
    Ok(())
}

/// `void LobbyMan_SendLostByEmail(LobbyMan* self, const char* email)`
/// (0x25c1e0): ask the lobby for the account that owns `email` ("lost"
/// request 6) and post the by-e-mail reply message (type 0xd1).
pub fn lobby_man_send_lost_by_email(c: &mut Cpu) {
    guest(c, |c| {
        lobby_man_send_lost(
            c,
            0x004a_3050,
            0xd1,
            0x6,
            0x73e0,
            [0x0025_c214, 0x0025_c240, 0x0025_c258, 0x0025_c28c],
        )
    });
}

/// `void LobbyMan_SendLostByName(LobbyMan* self, const char* name)`
/// (0x25c3f8): ask the lobby for the account called `name` ("lost" request
/// 7) and post the by-name reply message (type 0xd0).
pub fn lobby_man_send_lost_by_name(c: &mut Cpu) {
    guest(c, |c| {
        lobby_man_send_lost(
            c,
            tag::NAME,
            0xd0,
            0x7,
            0x73b8,
            [0x0025_c42c, 0x0025_c458, 0x0025_c470, 0x0025_c4a4],
        )
    });
}

/// `void LobbyMan_Login(LobbyMan* self)` (0x25c610): build the "auth" tag
/// record (NAME and PASS from `self+0x48`/`+0x4c`, TOS=1, MID from
/// `NetConnMAC`, PID "SSX-PS2-2004", and the HWFLAG/HWMASK bits from the
/// connection flags, the flagged peer slots and the VoIP status), send it as
/// request 8, then post a 0xd3 message.
pub fn lobby_man_login(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x2c0);
        'sent: {
            c.cycles += 53;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            frame.save(c, S0, 0x2b0);
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2f58));
            frame.save(c, S1, 0x2a0);
            c.g[A1][0] = 0x200;
            frame.save(c, S2, 0x290);
            c.g[S1][0] = 0;
            frame.save(c, S3, 0x280);
            c.g[S2][0] = 0;
            frame.save(c, S4, 0x270);
            c.g[S3][0] = c.g[A0][0];
            frame.save(c, S5, 0x260);
            c.g[A0][0] = c.g[SP][0];
            frame.save(c, S6, 0x250);
            frame.save(c, S7, 0x240);
            frame.save(c, FP, 0x230);
            frame.save_ra(c, 0x220);
            c.g[A3][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x48));
            c.sb(c.g[SP][0] as u32, 0);
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_c664)?;
            c.g[A3][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4c));
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3040));
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_c67c)?;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x30c0));
            c.g[A1][0] = 0x200;
            c.g[A3][0] = 0x1;
            callee::TAG_FIELD_SET_NUMBER.call(c, 0x0025_c694)?;
            c.g[S0][0] = LOBBY_STRINGS_PAGE;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x30c8));
            callee::NET_CONN_MAC.call(c, 0x0025_c6a0)?;
            c.g[A2][0] = c.g[S0][0];
            c.g[A3][0] = c.g[V0][0];
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_c6b4)?;
            c.g[A2][0] = LOBBY_STRINGS_PAGE;
            c.g[A3][0] = RODATA_PAGE;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x30d0));
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x13a0));
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 0x200;
            call_ptr(c, callee::TAG_FIELD_SET_STRING, 0x0025_c6d0)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
            c.g[V0][0] = 0x1;
            c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x30));
            let plain = c.g[V1][0] == c.g[V0][0];
            c.g[V0][0] = c.g[V1][0] & 0x10;
            if plain {
                break 'sent;
            }
            'flags: {
                c.cycles += 4;
                c.g[S2][0] = 0x1_0000;
                c.g[S1][0] = c.g[V1][0] & 0x4;
                let no_flag10 = c.g[V0][0] == 0;
                c.g[S2][0] |= 0x24;
                if no_flag10 {
                    break 'flags;
                }
                c.cycles += 2;
                c.g[V0][0] = 0x1_0000;
                c.g[S1][0] |= c.g[V0][0];
                break 'flags;
            }
            c.cycles += 3;
            c.g[V1][0] = c.g[V1][0] & 0x8;
            c.g[V0][0] = c.g[S1][0] | 0x20;
            if c.g[V1][0] != 0 {
                c.g[S1][0] = c.g[V0][0];
            }
            break 'sent;
        }
        'posted: {
            'scanned: {
                c.cycles += 13;
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x300));
                c.g[S2][0] |= 0x800;
                c.g[A1][0] = 0;
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x304));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x88));
                c.g[A2][0] = c.g[V1][0];
                c.g[S4][0] = LOBBY_STRINGS_PAGE;
                c.g[S5][0] = LOBBY_STRINGS_PAGE;
                c.g[V0][0] &= 0x1;
                c.g[S6][0] = 0x270000;
                c.g[S7][0] = RODATA_PAGE;
                let first_flagged = c.g[V0][0] != 0;
                c.g[FP][0] = sx((c.g[S3][0] as u32).wrapping_add(0xec));
                if first_flagged {
                    break 'scanned;
                }
                c.cycles += 1;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                'scan: loop {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A1][0] as i64) < 8i64) as u64;
                    let out = c.g[V0][0] == 0;
                    c.g[V0][0] = 0x8c;
                    if out {
                        break 'posted;
                    }
                    c.cycles += 6;
                    c.mult(0, 3, 5, 2);
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x88));
                    c.g[V1][0] &= 0x1;
                    let clear = c.g[V1][0] == 0;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                    if clear {
                        if event_due(c) {
                            deliver_event_here(c, LOGIN_SLOT_SCAN_HEAD);
                        }
                        continue 'scan;
                    }
                    break 'scanned;
                }
            }
            c.cycles += 1;
            c.g[S1][0] |= 0x800;
        }
        'linked: {
            c.cycles += 46;
            c.g[S2][0] |= 0x100;
            callee::C_VOIP_MAN_GET_SHARED_STATUS.call(c, 0x0025_c770)?;
            c.g[V0][0] &= 0x10;
            c.g[A3][0] = c.g[S1][0] | 0x100;
            c.g[A0][0] = c.g[SP][0];
            if c.g[V0][0] == 0 {
                c.g[A3][0] = c.g[S1][0];
            }
            c.g[A2][0] = sx((c.g[S4][0] as u32).wrapping_add(0x30d8));
            c.g[A1][0] = 0x200;
            callee::TAG_FIELD_SET_NUMBER.call(c, 0x0025_c78c)?;
            c.g[S0][0] = 0xd3;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[S5][0] as u32).wrapping_add(0x30e0));
            c.g[A3][0] = c.g[S2][0];
            c.g[A1][0] = 0x200;
            callee::TAG_FIELD_SET_NUMBER.call(c, 0x0025_c7a4)?;
            c.g[AT][0] = 0x41a0_0000;
            c.mtc1(1, 12);
            c.g[A2][0] = 0x6175_0000;
            c.g[A3][0] = c.g[SP][0];
            c.g[T0][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x7390));
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = 0x8;
            c.g[A2][0] |= 0x7468;
            callee::LOBBY_MAN_SEND_REQUEST.call(c, 0x0025_c7c8)?;
            c.g[A0][0] = 0x8;
            c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x488));
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_c7dc)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[A0][0] = RODATA_PAGE;
            c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x12b0));
            c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
            c.g[A0][0] = 0xc;
            c.sw(c.g[S1][0] as u32, c.g[S0][0]);
            c.g[V0][0] = RODATA_PAGE;
            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4a8));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x210), c.g[V1][0]);
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            callee::EA_MEM_ALLOC.call(c, 0x0025_c810)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
            if c.g[V0][0] != 0 {
                c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[S1][0]);
            }
            break 'linked;
        }
        c.cycles += 21;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x210));
        frame.restore(c, S0, 0x2b0);
        c.sw(c.g[A1][0] as u32, c.g[V0][0]);
        frame.restore(c, S1, 0x2a0);
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
        frame.restore(c, S2, 0x290);
        c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V1][0]);
        frame.restore(c, S3, 0x280);
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
        frame.restore(c, S4, 0x270);
        c.sw(c.g[A0][0] as u32, c.g[A1][0]);
        frame.restore(c, S5, 0x260);
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x210));
        frame.restore(c, S6, 0x250);
        c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A1][0]);
        frame.restore(c, S7, 0x240);
        frame.restore(c, FP, 0x230);
        frame.restore_ra(c, 0x220);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x200), c.g[A1][0]);
        frame.close(c);
        Ok(())
    });
}

/// How one of `LobbyMan_OnMessage`'s five inlined buddy-manager getters
/// starts and ends (the generated copies differ only in these).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnMessageGetter {
    /// Loads the manager into `v0` itself (3 cycles) and leaves it in `a0`.
    Loads,
    /// Finds the manager in `v0` already, loaded by the delay slot before it
    /// (2 cycles), and leaves it in `a0`.
    Loaded,
    /// As `Loaded`, but ends by loading the parsed int at `sp+0x3bc` into
    /// `v0` (the `challenge` copy: the flag `BuddyMan_OnChallengeReceived`
    /// gets).
    LoadedThenFlag,
}

/// `LobbyMan_OnMessage`'s inlined buddy-manager getter: create the manager
/// when the global is null, reconnect it when it is not connected, and
/// disconnect the lobby when it is still null. `rets` are the return
/// addresses of `BuddyMan_Create`, `BuddyMan_IsConnected`,
/// `BuddyMan_Reconnect` and `LobbyMan_Disconnect` at this call site; `site`
/// gives the copy's start and end. No loop and no event check: the three
/// tests are sequential, as in the generated blocks.
pub(crate) fn lobby_man_on_message_buddy_mgr(
    c: &mut Cpu,
    site: OnMessageGetter,
    rets: [u32; 4],
) -> crate::call::Flow {
    if site == OnMessageGetter::Loads {
        c.cycles += 3;
        c.g[V0][0] = Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32)).lw(c);
    } else {
        c.cycles += 2;
    }
    if c.g[V0][0] == 0 {
        c.cycles += 2;
        callee::BUDDY_MAN_CREATE.call(c, rets[0])?;
    }
    c.cycles += 4;
    c.g[A0][0] = Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32)).lw(c);
    callee::BUDDY_MAN_IS_CONNECTED.call(c, rets[1])?;
    let connected = c.g[V0][0] != 0;
    c.g[V0][0] = Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32)).lw(c);
    if !connected {
        c.cycles += 3;
        c.g[A0][0] = Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32)).lw(c);
        callee::BUDDY_MAN_RECONNECT.call(c, rets[2])?;
        c.g[V0][0] = Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32)).lw(c);
    }
    c.cycles += 2;
    let mgr_present = c.g[V0][0] != 0;
    // The delay-slot load, repeated after the disconnect.
    let tail = |c: &mut Cpu| {
        if site == OnMessageGetter::LoadedThenFlag {
            c.g[V0][0] = Addr(r32(c, SP).wrapping_add(0x3bc)).lw(c);
        } else {
            c.g[A0][0] = Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32)).lw(c);
        }
    };
    tail(c);
    if !mgr_present {
        c.cycles += 3;
        c.g[A0][0] = Addr(r32(c, GP).wrapping_add(LOBBY_INSTANCE_GP as u32)).lw(c);
        callee::LOBBY_MAN_DISCONNECT.call(c, rets[3])?;
        tail(c);
    }
    Ok(())
}

/// `void LobbyMan_OnMessage(LobbyMan* self, int* msg)` (0x259b10): handle
/// an incoming lobby message. The sender name (`N`) and text (`T`) come
/// from the tag record at msg+0xC; the kind at msg+4 dispatches:
/// - `"priv"` (msg+8 has 0x40000000 and not 0x200000): the text is parsed
///   as a command, eight ints, the sender's version tag and four ints.
///   `challenge` answers `badversion` when the version tag differs from
///   ours, `ignore` when the sender is blocked (`BuddyMan_IsBlocked`), cancels
///   our own challenge when we are challenging (state 0x16) that sender, and
///   otherwise passes the challenge to `BuddyMan_OnChallengeReceived`.
///   `lockChal` hosts (state 0x16, same sender) or joins (0x17), else answers
///   `abortChal`. `decline`, `ignore` and `badversion` set the state to 1
///   when it is 0x16 (our challenge pending) and post an 0xED/0xF0/0xF2 event
///   to the list at self+0xF0. `abortChal` removes the sender if listed as a
///   challenger; when the sender is our peer at self+0x98 it resets the
///   challenge in state 0x18 (`LobbyMan_ResetChalState`) or ends it in
///   0x16/0x17 (state 1); it posts an 0xEE event except in state 0x18 with a
///   sender other than the peer.
/// - `"chat"` posts the text as a chat event unless the sender is blocked.
/// - `"cast"` posts `"*broadcast* "` + the text, with no block check.
///
/// Other kinds are ignored. The frame is 0x430 bytes: name at sp+0x40, text
/// at sp+0x140, the command at sp+0x240, the version tag at sp+0x340 and the
/// twelve ints at sp+0x3A0..0x3D0.
pub fn lobby_man_on_message(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x430);
        'b_25a1b8: {
            'b_25a1b4: {
                'b_25a1b0: {
                    'b_25a160: {
                        'b_25a0f4: {
                            c.cycles += 36;
                            frame.save(c, S0, 0x420);
                            frame.save(c, S1, 0x410);
                            frame.save(c, S2, 0x400);
                            c.g[S1][0] = c.g[A1][0];
                            frame.save(c, S3, 0x3f0);
                            c.g[S2][0] = c.g[A0][0];
                            frame.save(c, S4, 0x3e0);
                            c.g[A1][0] = LOBBY_STRINGS_PAGE;
                            frame.save_ra(c, 0x3d0);
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2f38));
                            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
                            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_9b44)?;
                            c.g[S0][0] = LOBBY_STRINGS_PAGE;
                            c.g[A1][0] = sx(frame.at(c, 0x40));
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2f40));
                            c.g[A2][0] = 0x100;
                            c.g[A3][0] = c.g[S0][0];
                            c.g[A0][0] = c.g[V0][0];
                            call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_9b60)?;
                            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0xc)).lw(c);
                            c.g[A1][0] = LOBBY_STRINGS_PAGE;
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2f48));
                            call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_9b70)?;
                            c.g[S3][0] = sx(frame.at(c, 0x140));
                            c.g[A0][0] = c.g[V0][0];
                            c.g[A3][0] = c.g[S0][0];
                            c.g[A1][0] = c.g[S3][0];
                            c.g[A2][0] = 0x100;
                            c.g[S4][0] = c.g[S3][0];
                            callee::TAG_FIELD_GET_STRING_UNESCAPED.call(c, 0x0025_9b8c)?;
                            // Switch on the message kind at msg+4.
                            c.g[V0][0] = 0x6368_0000;
                            c.g[V1][0] = Addr(r32(c, S1).wrapping_add(0x4)).lw(c);
                            c.g[V0][0] = c.g[V0][0] | 0x6174;
                            let is_chat = c.g[V1][0] == c.g[V0][0];
                            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                            if is_chat {
                                break 'b_25a0f4;
                            }
                            'b_259bc0: {
                                c.cycles += 2;
                                let above_chat = c.g[V0][0] != 0;
                                c.g[V0][0] = 0x7072_0000;
                                if above_chat {
                                    break 'b_259bc0;
                                }
                                c.cycles += 4;
                                c.g[V0][0] = 0x6361_0000;
                                c.g[V0][0] = c.g[V0][0] | 0x7374;
                                let is_cast = c.g[V1][0] == c.g[V0][0];
                                frame.restore(c, S0, 0x420);
                                if is_cast {
                                    break 'b_25a160;
                                }
                                c.cycles += 2;
                                frame.restore(c, S1, 0x410);
                                break 'b_25a1b8;
                            }
                            c.cycles += 3;
                            c.g[V0][0] = c.g[V0][0] | 0x6976;
                            let not_priv = c.g[V1][0] != c.g[V0][0];
                            frame.restore(c, S0, 0x420);
                            if not_priv {
                                break 'b_25a1b4;
                            }
                            // "priv": the flag word at msg+8 gates the parse.
                            c.cycles += 5;
                            c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x8)).lw(c);
                            c.g[V0][0] = 0x20_0000;
                            c.g[V0][0] = c.g[A1][0] & c.g[V0][0];
                            let flag_200000 = c.g[V0][0] != 0;
                            frame.restore(c, S1, 0x410);
                            if flag_200000 {
                                break 'b_25a1b8;
                            }
                            c.cycles += 4;
                            c.g[V0][0] = 0x4000_0000;
                            c.g[V0][0] = c.g[A1][0] & c.g[V0][0];
                            let no_flag_40000000 = c.g[V0][0] == 0;
                            c.g[T0][0] = sx(frame.at(c, 0x3bc));
                            if no_flag_40000000 {
                                break 'b_25a1b8;
                            }
                            'b_259e64: {
                                'b_259e54: {
                                    'b_259de0: {
                                        c.cycles += 32;
                                        c.g[T1][0] = sx(frame.at(c, 0x3c0));
                                        c.g[T2][0] = sx(frame.at(c, 0x3c4));
                                        c.g[T3][0] = sx(frame.at(c, 0x3c8));
                                        c.g[S0][0] = sx(frame.at(c, 0x240));
                                        c.g[V0][0] = sx(frame.at(c, 0x3b4));
                                        c.g[V1][0] = sx(frame.at(c, 0x3b8));
                                        c.g[S1][0] = sx(frame.at(c, 0x340));
                                        c.g[T4][0] = sx(frame.at(c, 0x3cc));
                                        Addr(frame.at(c, 0x10)).sw(c, c.g[T0][0]);
                                        Addr(frame.at(c, 0x20)).sw(c, c.g[T1][0]);
                                        c.g[A1][0] = RODATA_PAGE;
                                        Addr(frame.at(c, 0x28)).sw(c, c.g[T2][0]);
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x620));
                                        Addr(frame.at(c, 0x30)).sw(c, c.g[T3][0]);
                                        c.g[A0][0] = c.g[S3][0];
                                        Addr(frame.at(c, 0)).sw(c, c.g[V0][0]);
                                        c.g[A2][0] = c.g[S0][0];
                                        Addr(frame.at(c, 0x8)).sw(c, c.g[V1][0]);
                                        c.g[A3][0] = sx(frame.at(c, 0x3a0));
                                        c.g[T0][0] = sx(frame.at(c, 0x3a4));
                                        c.g[T1][0] = sx(frame.at(c, 0x3a8));
                                        c.g[T2][0] = sx(frame.at(c, 0x3ac));
                                        c.g[T3][0] = sx(frame.at(c, 0x3b0));
                                        Addr(frame.at(c, 0x38)).sw(c, c.g[T4][0]);
                                        Addr(frame.at(c, 0x18)).sw(c, c.g[S1][0]);
                                        call_ptr(c, callee::SSCANF, 0x0025_9c58)?;
                                        c.g[A1][0] = RODATA_PAGE;
                                        c.g[A0][0] = c.g[S0][0];
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x610));
                                        call_ptr(c, callee::STRCMP, 0x0025_9c68)?;
                                        let cmd_differs = c.g[V0][0] != 0;
                                        c.g[A1][0] = RODATA_PAGE;
                                        if cmd_differs {
                                            break 'b_259de0;
                                        }
                                        'b_259c98: {
                                            c.cycles += 7;
                                            c.g[A0][0] =
                                                Addr(r32(c, GP).wrapping_sub(NET_COMM_SYSTEM_GP))
                                                    .lw(c);
                                            callee::C_COMM_SYSTEM_GET_VERSION_TAG
                                                .call(c, 0x0025_9c78)?;
                                            c.g[A0][0] = c.g[S1][0];
                                            c.g[A1][0] = c.g[V0][0];
                                            call_ptr(c, callee::STRCMP, 0x0025_9c84)?;
                                            let version_equal = c.g[V0][0] == 0;
                                            c.g[A2][0] = RODATA_PAGE;
                                            if version_equal {
                                                break 'b_259c98;
                                            }
                                            c.cycles += 3;
                                            c.g[A0][0] = c.g[S2][0];
                                            c.g[A2][0] =
                                                sx((c.g[A2][0] as u32).wrapping_add(0x7e8));
                                            break 'b_259e54;
                                        }
                                        lobby_man_on_message_buddy_mgr(
                                            c,
                                            OnMessageGetter::Loads,
                                            [0x0025_9cac, 0x0025_9cb4, 0x0025_9cc4, 0x0025_9cd8],
                                        )?;
                                        'b_259cf8: {
                                            c.cycles += 4;
                                            c.g[A1][0] = sx(frame.at(c, 0x40));
                                            call_ptr(c, callee::BUDDY_MAN_IS_BLOCKED, 0x0025_9ce4)?;
                                            let not_blocked = c.g[V0][0] == 0;
                                            c.g[A2][0] = LOBBY_STRINGS_PAGE;
                                            if not_blocked {
                                                break 'b_259cf8;
                                            }
                                            c.cycles += 3;
                                            c.g[A0][0] = c.g[S2][0];
                                            c.g[A2][0] =
                                                sx((c.g[A2][0] as u32).wrapping_add(0x2f50));
                                            break 'b_259e54;
                                        }
                                        'b_259d34: {
                                            c.cycles += 4;
                                            c.g[V1][0] = Addr(r32(c, S2)).lw(c);
                                            c.g[V0][0] = 0x16;
                                            let not_chal_state = c.g[V1][0] != c.g[V0][0];
                                            c.g[V0][0] =
                                                Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32))
                                                    .lw(c);
                                            if not_chal_state {
                                                break 'b_259d34;
                                            }
                                            c.cycles += 5;
                                            c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0x98)).lw(c);
                                            c.g[A1][0] = sx(frame.at(c, 0x40));
                                            call_ptr(c, callee::STRCMP, 0x0025_9d14)?;
                                            let name_differs = c.g[V0][0] != 0;
                                            c.g[V0][0] =
                                                Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32))
                                                    .lw(c);
                                            if name_differs {
                                                break 'b_259d34;
                                            }
                                            c.cycles += 6;
                                            c.g[A0][0] = c.g[S2][0];
                                            c.g[A1][0] = 0x1;
                                            c.g[A2][0] = 0x1;
                                            callee::LOBBY_MAN_CANCEL_CHALLENGE
                                                .call(c, 0x0025_9d2c)?;
                                            frame.restore(c, S0, 0x420);
                                            break 'b_25a1b4;
                                        }
                                        lobby_man_on_message_buddy_mgr(
                                            c,
                                            OnMessageGetter::LoadedThenFlag,
                                            [0x0025_9d44, 0x0025_9d4c, 0x0025_9d5c, 0x0025_9d70],
                                        )?;
                                        c.cycles += 27;
                                        c.g[A1][0] = sx(frame.at(c, 0x40));
                                        c.g[T1][0] = Addr(frame.at(c, 0x3ac)).lw(c);
                                        c.g[T2][0] = Addr(frame.at(c, 0x3b0)).lw(c);
                                        c.g[V0][0] = (0u64 < c.g[V0][0]) as u64;
                                        c.g[T3][0] = Addr(frame.at(c, 0x3b4)).lw(c);
                                        c.g[T1][0] = (0u64 < c.g[T1][0]) as u64;
                                        c.g[V1][0] = Addr(frame.at(c, 0x3b8)).lw(c);
                                        c.g[T2][0] = (0u64 < c.g[T2][0]) as u64;
                                        c.g[T7][0] = Addr(frame.at(c, 0x3c0)).lw(c);
                                        c.g[T3][0] = (0u64 < c.g[T3][0]) as u64;
                                        c.g[T4][0] = Addr(frame.at(c, 0x3c4)).lw(c);
                                        c.g[T5][0] = Addr(frame.at(c, 0x3c8)).lw(c);
                                        c.g[T6][0] = Addr(frame.at(c, 0x3cc)).lw(c);
                                        c.g[A0][0] =
                                            Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32))
                                                .lw(c);
                                        c.g[A2][0] = Addr(frame.at(c, 0x3a0)).lw(c);
                                        c.g[A3][0] = Addr(frame.at(c, 0x3a4)).lw(c);
                                        c.g[T0][0] = Addr(frame.at(c, 0x3a8)).lw(c);
                                        Addr(frame.at(c, 0)).sw(c, c.g[V1][0]);
                                        Addr(frame.at(c, 0x8)).sw(c, c.g[V0][0]);
                                        Addr(frame.at(c, 0x10)).sw(c, c.g[S4][0]);
                                        Addr(frame.at(c, 0x18)).sw(c, c.g[T7][0]);
                                        Addr(frame.at(c, 0x20)).sw(c, c.g[T4][0]);
                                        Addr(frame.at(c, 0x28)).sw(c, c.g[T5][0]);
                                        Addr(frame.at(c, 0x30)).sw(c, c.g[T6][0]);
                                        call_ptr(
                                            c,
                                            callee::BUDDY_MAN_ON_CHALLENGE_RECEIVED,
                                            0x0025_9dd8,
                                        )?;
                                        frame.restore(c, S0, 0x420);
                                        break 'b_25a1b4;
                                    }
                                    // "lockChal" (0x480670).
                                    c.cycles += 5;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x670));
                                    call_ptr(c, callee::STRCMP, 0x0025_9dec)?;
                                    if c.g[V0][0] != 0 {
                                        c.g[A1][0] = LOBBY_STRINGS_PAGE;
                                        break 'b_259e64;
                                    }
                                    'b_259e30: {
                                        c.cycles += 4;
                                        c.g[V1][0] = Addr(r32(c, S2)).lw(c);
                                        c.g[V0][0] = 0x16;
                                        let not_state16 = c.g[V1][0] != c.g[V0][0];
                                        c.g[V0][0] = 0x17;
                                        if not_state16 {
                                            break 'b_259e30;
                                        }
                                        'b_259e2c: {
                                            c.cycles += 5;
                                            c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0x98)).lw(c);
                                            c.g[A1][0] = sx(frame.at(c, 0x40));
                                            call_ptr(c, callee::STRCMP, 0x0025_9e10)?;
                                            if c.g[V0][0] != 0 {
                                                c.g[V1][0] = Addr(r32(c, S2)).lw(c);
                                                break 'b_259e2c;
                                            }
                                            c.cycles += 5;
                                            c.g[A0][0] = c.g[S2][0];
                                            c.g[A1][0] = sx(frame.at(c, 0x40));
                                            callee::LOBBY_MAN_CHAL_REQUEST_HOST
                                                .call(c, 0x0025_9e24)?;
                                            frame.restore(c, S0, 0x420);
                                            break 'b_25a1b4;
                                        }
                                        c.cycles += 1;
                                        c.g[V0][0] = 0x17;
                                    }
                                    'b_259e4c: {
                                        c.cycles += 2;
                                        let not_state17 = c.g[V1][0] != c.g[V0][0];
                                        c.g[A2][0] = RODATA_PAGE;
                                        if not_state17 {
                                            break 'b_259e4c;
                                        }
                                        c.cycles += 5;
                                        c.g[A0][0] = c.g[S2][0];
                                        c.g[A1][0] = sx(frame.at(c, 0x40));
                                        callee::LOBBY_MAN_CHAL_REQUEST_JOIN.call(c, 0x0025_9e44)?;
                                        frame.restore(c, S0, 0x420);
                                        break 'b_25a1b4;
                                    }
                                    c.cycles += 2;
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x7f8));
                                    break 'b_259e54;
                                }
                                // Shared private-message tail: the reply in a2
                                // (`badversion`, `ignore` or `abortChal`).
                                c.cycles += 4;
                                c.g[A1][0] = sx(frame.at(c, 0x40));
                                callee::LOBBY_MAN_SEND_PRIVATE_MESSAGE.call(c, 0x0025_9e5c)?;
                                frame.restore(c, S0, 0x420);
                                break 'b_25a1b4;
                            }
                            // "decline", "abortChal", "ignore", "badversion":
                            // each may post a small event object to the list
                            // at self+0xF0.
                            'b_25a094: {
                                'b_259eb8: {
                                    c.cycles += 5;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2ef8));
                                    call_ptr(c, callee::STRCMP, 0x0025_9e70)?;
                                    let differs = c.g[V0][0] != 0;
                                    c.g[A1][0] = RODATA_PAGE;
                                    if differs {
                                        break 'b_259eb8;
                                    }
                                    'b_259e90: {
                                        c.cycles += 4;
                                        c.g[V1][0] = Addr(r32(c, S2)).lw(c);
                                        c.g[V0][0] = 0x16;
                                        let not_state16 = c.g[V1][0] != c.g[V0][0];
                                        c.g[A1][0] = RODATA_PAGE;
                                        if not_state16 {
                                            break 'b_259e90;
                                        }
                                        c.cycles += 2;
                                        c.g[V0][0] = 0x1;
                                        Addr(r32(c, S2)).sw(c, c.g[V0][0]);
                                    }
                                    c.cycles += 10;
                                    c.g[A2][0] = 0x2000_0000;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
                                    c.g[A0][0] = 0x8;
                                    c.g[A3][0] = 0;
                                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_9ea4)?;
                                    c.g[S0][0] = c.g[V0][0];
                                    c.g[A2][0] = Addr(r32(c, S2).wrapping_add(0xf0)).lw(c);
                                    c.g[V0][0] = RODATA_PAGE;
                                    c.g[V1][0] = 0xed;
                                    break 'b_25a094;
                                }
                                'b_259ff0: {
                                    c.cycles += 5;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x660));
                                    call_ptr(c, callee::STRCMP, 0x0025_9ec4)?;
                                    let differs = c.g[V0][0] != 0;
                                    c.g[A1][0] = LOBBY_STRINGS_PAGE;
                                    if differs {
                                        break 'b_259ff0;
                                    }
                                    lobby_man_on_message_buddy_mgr(
                                        c,
                                        OnMessageGetter::Loads,
                                        [0x0025_9ee0, 0x0025_9ee8, 0x0025_9ef8, 0x0025_9f0c],
                                    )?;
                                    'b_259f68: {
                                        c.cycles += 4;
                                        c.g[A1][0] = sx(frame.at(c, 0x40));
                                        call_ptr(
                                            c,
                                            callee::BUDDY_MAN_HAS_CHALLENGER.addr,
                                            0x0025_9f18,
                                        )?;
                                        let no_challenger = c.g[V0][0] == 0;
                                        c.g[V0][0] =
                                            Addr(r32(c, GP).wrapping_add(BUDDY_MAN_GP as u32))
                                                .lw(c);
                                        if no_challenger {
                                            break 'b_259f68;
                                        }
                                        lobby_man_on_message_buddy_mgr(
                                            c,
                                            OnMessageGetter::Loaded,
                                            [0x0025_9f30, 0x0025_9f38, 0x0025_9f48, 0x0025_9f5c],
                                        )?;
                                        c.cycles += 2;
                                        c.g[A1][0] = sx(frame.at(c, 0x40));
                                        call_ptr(
                                            c,
                                            callee::BUDDY_MAN_REMOVE_CHALLENGER.addr,
                                            0x0025_9f68,
                                        )?;
                                    }
                                    'b_259fc0: {
                                        'b_259fa0: {
                                            c.cycles += 8;
                                            c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0x98)).lw(c);
                                            c.g[A1][0] = sx(frame.at(c, 0x40));
                                            call_ptr(c, callee::STR_CASE_CMP.addr, 0x0025_9f74)?;
                                            c.g[A1][0] = (c.g[V0][0] < 0x1u64) as u64;
                                            c.g[V1][0] = Addr(r32(c, S2)).lw(c);
                                            c.g[V0][0] = 0x18;
                                            let not_state18 = c.g[V1][0] != c.g[V0][0];
                                            c.g[A0][0] = 0;
                                            if not_state18 {
                                                break 'b_259fa0;
                                            }
                                            c.cycles += 2;
                                            let not_peer = c.g[A1][0] == 0;
                                            if not_peer {
                                                break 'b_259fc0;
                                            }
                                            c.cycles += 4;
                                            c.g[A0][0] = c.g[S2][0];
                                            callee::LOBBY_MAN_RESET_CHAL_STATE
                                                .call(c, 0x0025_9f98)?;
                                            c.g[A0][0] = 0x1;
                                            break 'b_259fc0;
                                        }
                                        c.cycles += 4;
                                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x16));
                                        c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;
                                        if c.g[V0][0] == 0 {
                                            c.g[A0][0] = 0x1;
                                            break 'b_259fc0;
                                        }
                                        c.cycles += 2;
                                        let not_peer = c.g[A1][0] == 0;
                                        c.g[V0][0] = 0x1;
                                        if not_peer {
                                            break 'b_259fc0;
                                        }
                                        c.cycles += 2;
                                        c.g[A0][0] = 0x1;
                                        Addr(r32(c, S2)).sw(c, c.g[V0][0]);
                                    }
                                    c.cycles += 2;
                                    let no_send = c.g[A0][0] == 0;
                                    c.g[A2][0] = 0x2000_0000;
                                    if no_send {
                                        break 'b_25a1b0;
                                    }
                                    c.cycles += 10;
                                    c.g[A1][0] = RODATA_PAGE;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
                                    c.g[A0][0] = 0x8;
                                    c.g[A3][0] = 0;
                                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_9fdc)?;
                                    c.g[S0][0] = c.g[V0][0];
                                    c.g[A2][0] = Addr(r32(c, S2).wrapping_add(0xf0)).lw(c);
                                    c.g[V0][0] = RODATA_PAGE;
                                    c.g[V1][0] = 0xee;
                                    break 'b_25a094;
                                }
                                'b_25a044: {
                                    c.cycles += 5;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2f00));
                                    call_ptr(c, callee::STRCMP, 0x0025_9ffc)?;
                                    let differs = c.g[V0][0] != 0;
                                    c.g[A1][0] = RODATA_PAGE;
                                    if differs {
                                        break 'b_25a044;
                                    }
                                    'b_25a01c: {
                                        c.cycles += 4;
                                        c.g[V1][0] = Addr(r32(c, S2)).lw(c);
                                        c.g[V0][0] = 0x16;
                                        let not_state16 = c.g[V1][0] != c.g[V0][0];
                                        c.g[A1][0] = RODATA_PAGE;
                                        if not_state16 {
                                            break 'b_25a01c;
                                        }
                                        c.cycles += 2;
                                        c.g[V0][0] = 0x1;
                                        Addr(r32(c, S2)).sw(c, c.g[V0][0]);
                                    }
                                    c.cycles += 10;
                                    c.g[A2][0] = 0x2000_0000;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
                                    c.g[A0][0] = 0x8;
                                    c.g[A3][0] = 0;
                                    call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_a030)?;
                                    c.g[S0][0] = c.g[V0][0];
                                    c.g[A2][0] = Addr(r32(c, S2).wrapping_add(0xf0)).lw(c);
                                    c.g[V0][0] = RODATA_PAGE;
                                    c.g[V1][0] = 0xf0;
                                    break 'b_25a094;
                                }
                                c.cycles += 5;
                                c.g[A0][0] = c.g[S0][0];
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x680));
                                call_ptr(c, callee::STRCMP, 0x0025_a050)?;
                                let differs = c.g[V0][0] != 0;
                                frame.restore(c, S0, 0x420);
                                if differs {
                                    break 'b_25a1b4;
                                }
                                'b_25a070: {
                                    c.cycles += 4;
                                    c.g[V1][0] = Addr(r32(c, S2)).lw(c);
                                    c.g[V0][0] = 0x16;
                                    let not_state16 = c.g[V1][0] != c.g[V0][0];
                                    c.g[A1][0] = RODATA_PAGE;
                                    if not_state16 {
                                        break 'b_25a070;
                                    }
                                    c.cycles += 2;
                                    c.g[V0][0] = 0x1;
                                    Addr(r32(c, S2)).sw(c, c.g[V0][0]);
                                }
                                c.cycles += 9;
                                c.g[A2][0] = 0x2000_0000;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
                                c.g[A0][0] = 0x8;
                                c.g[A3][0] = 0;
                                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_a084)?;
                                c.g[S0][0] = c.g[V0][0];
                                c.g[A2][0] = Addr(r32(c, S2).wrapping_add(0xf0)).lw(c);
                                c.g[V0][0] = RODATA_PAGE;
                                c.g[V1][0] = 0xf2;
                            }
                            // Post the event object in s0 (kind in v1,
                            // list head saved from self+0xF0 in a2).
                            {
                                c.cycles += 14;
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12b0));
                                Addr(r32(c, S0)).sw(c, c.g[V1][0]);
                                Addr(r32(c, S0).wrapping_add(4)).sw(c, c.g[V0][0]);
                                c.g[A1][0] = RODATA_PAGE;
                                Addr(frame.at(c, 0x390)).sw(c, c.g[A2][0]);
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4a8));
                                c.g[A0][0] = 0xc;
                                c.g[A2][0] = 0x2000_0000;
                                c.g[A3][0] = 0;
                                call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_a0bc)?;
                                c.g[A1][0] = c.g[V0][0];
                                c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
                                if c.g[V0][0] != 0 {
                                    Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S0][0]);
                                }
                            }
                            c.cycles += 10;
                            c.g[V0][0] = Addr(frame.at(c, 0x390)).lw(c);
                            Addr(r32(c, A1)).sw(c, c.g[V0][0]);
                            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                            Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
                            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
                            Addr(r32(c, A0)).sw(c, c.g[A1][0]);
                            c.g[V0][0] = Addr(frame.at(c, 0x390)).lw(c);
                            Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
                            Addr(frame.at(c, 0x380)).sw(c, c.g[A1][0]);
                            break 'b_25a1b0;
                        }
                        // "chat": post unless the sender is blocked.
                        lobby_man_on_message_buddy_mgr(
                            c,
                            OnMessageGetter::Loads,
                            [0x0025_a108, 0x0025_a110, 0x0025_a120, 0x0025_a134],
                        )?;
                        c.cycles += 4;
                        c.g[A1][0] = sx(frame.at(c, 0x40));
                        call_ptr(c, callee::BUDDY_MAN_IS_BLOCKED, 0x0025_a140)?;
                        let blocked = c.g[V0][0] != 0;
                        frame.restore(c, S0, 0x420);
                        if blocked {
                            break 'b_25a1b4;
                        }
                        c.cycles += 6;
                        c.g[A0][0] = c.g[S2][0];
                        c.g[A2][0] = c.g[S3][0];
                        c.g[A1][0] = sx(frame.at(c, 0x40));
                        callee::LOBBY_MAN_POST_CHAT_EVENT.call(c, 0x0025_a158)?;
                        frame.restore(c, S0, 0x420);
                        break 'b_25a1b4;
                    }
                    // "cast": post "*broadcast* " + the text as chat.
                    c.cycles += 20;
                    c.g[S0][0] = sx(frame.at(c, 0x250));
                    c.g[A1][0] = RODATA_PAGE;
                    c.g[S1][0] = sx(frame.at(c, 0x240));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x808));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, callee::C_BX_STRING_CTOR_CSTR.addr, 0x0025_a178)?;
                    c.g[A2][0] = c.g[S3][0];
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, callee::C_BX_STRING_OP_PLUS_STR_CSTR, 0x0025_a188)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = 0x2;
                    call_ptr(c, callee::C_BX_STRING_DTOR, 0x0025_a194)?;
                    c.g[A2][0] = Addr(frame.at(c, 0x240)).lw(c);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx(frame.at(c, 0x40));
                    callee::LOBBY_MAN_POST_CHAT_EVENT.call(c, 0x0025_a1a4)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = 0x2;
                    call_ptr(c, callee::C_BX_STRING_DTOR, 0x0025_a1b0)?;
                }
                c.cycles += 1;
                frame.restore(c, S0, 0x420);
            }
            c.cycles += 1;
            frame.restore(c, S1, 0x410);
        }
        c.cycles += 6;
        frame.restore(c, S2, 0x400);
        frame.restore(c, S3, 0x3f0);
        frame.restore(c, S4, 0x3e0);
        frame.restore_ra(c, 0x3d0);
        frame.close(c);
        Ok(())
    })
}

/// The `"l*"` tag-decode format (a list of longs) the rank comparators read
/// a stat record with.
pub(crate) const LONG_LIST_FORMAT: u32 = 0x004a_2f30;

/// Shared body of the rank comparators: decode the 8-byte rank structure at
/// entry+0x28 of each operand (`a2`, `a3`) with the [`LONG_LIST_FORMAT`]
/// into stack buffers at sp+0 / sp+0x10, then subtract the first words.
/// `desc` swaps which buffer is the minuend.
pub(crate) fn lobby_compare_rank(c: &mut Cpu, ret1: u32, ret2: u32, desc: bool) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x50);
        c.cycles += 25;
        c.g[A0][0] = sx(r32(c, A2).wrapping_add(0x28));
        frame.save(c, S0, 0x40);
        c.g[A1][0] = c.g[SP][0];
        frame.save(c, S1, 0x30);
        c.g[S0][0] = sx(LONG_LIST_FORMAT);
        c.g[S1][0] = c.g[A3][0];
        frame.save_ra(c, 0x20);
        c.g[A3][0] = c.g[S0][0];
        c.g[A2][0] = 8;
        call_ptr(c, callee::TAG_FIELD_GET_BINARY.addr, ret1)?;
        c.g[A0][0] = sx(r32(c, S1).wrapping_add(0x28));
        c.g[A3][0] = c.g[S0][0];
        c.g[A1][0] = sx(frame.at(c, 0x10));
        c.g[A2][0] = 8;
        call_ptr(c, callee::TAG_FIELD_GET_BINARY.addr, ret2)?;
        // v0 = v1 - v0: desc loads v1 = b's rank (sp+0x10), v0 = a's (sp);
        // asc the other way round.
        let (minuend, subtrahend) = if desc { (0x10, 0) } else { (0, 0x10) };
        c.g[V1][0] = Addr(frame.at(c, minuend)).lw(c);
        c.g[V0][0] = Addr(frame.at(c, subtrahend)).lw(c);
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `int LobbyMan_CompareRankDesc(_, _, a, b)` (0x259400): rank of `b` minus
/// rank of `a` (descending order); `a`/`b` arrive in a2/a3 and their ranks
/// are decoded from the tag text at a+0x28 / b+0x28.
pub fn lobby_man_compare_rank_desc(c: &mut Cpu) {
    lobby_compare_rank(c, 0x0025_9430, 0x0025_9444, true);
}

/// `int LobbyMan_CompareRankAsc(_, _, a, b)` (0x259468): rank of `a` minus
/// rank of `b` (ascending order); `a`/`b` arrive in a2/a3 and their ranks
/// are decoded from the tag text at a+0x28 / b+0x28.
pub fn lobby_man_compare_rank_asc(c: &mut Cpu) {
    lobby_compare_rank(c, 0x0025_9498, 0x0025_94ac, false);
}

// ---------------------------------------------------------------------------
// LobbyMan_ctor (0x2594d0): two structured loops (heads 0x259538 / 0x2595e8).

// ---------------------------------------------------------------------------
// LobbyMan_dtor (0x259628): three structured loops (heads 0x259688 /
// 0x259758 / 0x259838). Loops 1/2 keep s0 on exit, loop 3 decrements it
// after the last call too, so each loop is written out.

/// Non-zero when the race gets AI riders (`LobbyMan_OnGameStart` then sets
/// bits 0x1C0 in the option state and calls `BENewRaceInt_SetNumAIRiders`).
pub(crate) const GAME_START_AI_FLAG: u32 = 0x0053_4b34;

/// The race option state (`0x5308b8`, see `beintoption`); OnGameStart ORs
/// 0x1C0 into its word at +0x18.
pub(crate) const BE_OPTION_STATE: u32 = 0x0053_08b8;

/// `void LobbyMan_OnGameStart(self, msg)` (0x25a1d0): read the game-start
/// record at msg+0xC. NAME, SELF, HOST, OPPO and AUTH go to stack buffers,
/// WHEN (a date) to self+0xA0, P1 (the event number, also kept as text) to
/// s6, P2 (the race kind) to fp; FROM and ADDR are the HOST's and OPPO's
/// addresses, looked up with `LobbyMan_LookupPeerAddr` into self+0xA8/+0xAC;
/// SEED goes to self+0xB0. NAME/HOST/OPPO/AUTH are copied to the strings at
/// self+0x88/+0x90/+0x94/+0x9C, the opponent (OPPO when SELF equals HOST,
/// else HOST) to +0x98, and "SELF equals HOST" to +0xB4.
///
/// In states 0x18 and 0x14 the state becomes 0x19; when P1's text is not
/// empty the race interface gets its event type and event from P2 and P1
/// (P2 0: 5/4 when P1 is 14..16, else 0/0; P2 1: 6/5 or 1/1; P2 2: 3/2;
/// P2 3: 2/3; other P2: 0/P2), the track index is P1, and the AI riders are
/// set when `GAME_START_AI_FLAG` is. Then the net race is set up and a
/// kind-0xEF event is posted to the list at self+0xF0. In any other state
/// the state becomes 0x19 and `Net_AbortGameSetup` runs.
pub fn lobby_man_on_game_start(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x6d0);
        'game_start: {
            'read_tags: {
                c.cycles += 156;
                frame.save(c, S0, 0x6c0);
                frame.save(c, S1, 0x6b0);
                frame.save(c, S2, 0x6a0);
                c.g[S2][0] = c.g[A1][0];
                frame.save(c, S3, 0x690);
                frame.save(c, S4, 0x680);
                frame.save(c, S5, 0x670);
                frame.save(c, S6, 0x660);
                frame.save(c, S7, 0x650);
                c.g[S7][0] = c.g[A0][0];
                frame.save(c, FP, 0x640);
                frame.save_ra(c, 0x630);
                // NAME -> sp+0
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::NAME);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a214)?;
                c.g[S1][0] = sx(EMPTY_TEXT);
                c.g[A1][0] = c.g[SP][0];
                c.g[A2][0] = 0x100;
                c.g[A3][0] = c.g[S1][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_a230)?;
                // SELF -> sp+0x100 (its address also at sp+0x620)
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::SELF);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a240)?;
                c.g[V1][0] = sx(frame.at(c, 0x100));
                c.g[A2][0] = 0x100;
                c.g[A1][0] = c.g[V1][0];
                Addr(frame.at(c, 0x620)).sw(c, c.g[V1][0]);
                c.g[A3][0] = c.g[S1][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_a25c)?;
                // HOST -> s3 = sp+0x200
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::HOST);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a26c)?;
                c.g[S3][0] = sx(frame.at(c, 0x200));
                c.g[A2][0] = 0x100;
                c.g[A3][0] = c.g[S1][0];
                c.g[A1][0] = c.g[S3][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_a284)?;
                // OPPO -> s4 = sp+0x300
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::OPPO);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a294)?;
                c.g[S4][0] = sx(frame.at(c, 0x300));
                c.g[A2][0] = 0x100;
                c.g[A3][0] = c.g[S1][0];
                c.g[A1][0] = c.g[S4][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_a2ac)?;
                // AUTH -> s5 = sp+0x400
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::AUTH);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a2bc)?;
                c.g[S5][0] = sx(frame.at(c, 0x400));
                c.g[A2][0] = 0x100;
                c.g[A3][0] = c.g[S1][0];
                c.g[A1][0] = c.g[S5][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_a2d4)?;
                // WHEN (date) -> self+0xA0
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::WHEN);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a2e4)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                call_ptr(c, callee::TAG_FIELD_GET_DATE, 0x0025_a2f0)?;
                Addr(r32(c, S7).wrapping_add(0xa0)).sw(c, c.g[V0][0]);
                // P1 (event number) -> s6
                c.g[S0][0] = sx(tag::P1);
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = c.g[S0][0];
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a308)?;
                c.g[A1][0] = 0xffff_ffff_ffff_ffff;
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_a314)?;
                // P2 (race kind) -> fp
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::P2);
                c.g[S6][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a328)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0xffff_ffff_ffff_ffff;
                call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_a334)?;
                // P1 again, as text -> s0 = sp+0x500
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = c.g[S0][0];
                c.g[FP][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a344)?;
                c.g[S0][0] = sx(frame.at(c, 0x500));
                c.g[A3][0] = c.g[S1][0];
                c.g[A2][0] = 0x100;
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::TAG_FIELD_GET_STRING.addr, 0x0025_a35c)?;
                // FROM: HOST's address -> self+0xA8
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::FROM);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a36c)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                call_ptr(c, callee::TAG_FIELD_GET_ADDRESS.addr, 0x0025_a378)?;
                c.g[A2][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S3][0];
                c.g[A0][0] = c.g[S7][0];
                callee::LOBBY_MAN_LOOKUP_PEER_ADDR.call(c, 0x0025_a388)?;
                Addr(r32(c, S7).wrapping_add(0xa8)).sw(c, c.g[V0][0]);
                // ADDR: OPPO's address -> self+0xAC
                c.g[A1][0] = sx(tag::ADDR);
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a39c)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                call_ptr(c, callee::TAG_FIELD_GET_ADDRESS.addr, 0x0025_a3a8)?;
                c.g[A2][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S7][0];
                c.g[A1][0] = c.g[S4][0];
                callee::LOBBY_MAN_LOOKUP_PEER_ADDR.call(c, 0x0025_a3b8)?;
                c.g[A1][0] = c.g[SP][0];
                c.g[A0][0] = sx(r32(c, S7).wrapping_add(0x88));
                Addr(r32(c, S7).wrapping_add(0xac)).sw(c, c.g[V0][0]);
                call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0025_a3c8)?;
                c.g[A0][0] = sx(r32(c, S7).wrapping_add(0x90));
                c.g[A1][0] = c.g[S3][0];
                call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0025_a3d4)?;
                c.g[A0][0] = sx(r32(c, S7).wrapping_add(0x94));
                c.g[A1][0] = c.g[S4][0];
                call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0025_a3e0)?;
                c.g[A1][0] = c.g[S5][0];
                c.g[A0][0] = sx(r32(c, S7).wrapping_add(0x9c));
                call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0025_a3ec)?;
                // self+0xB4 = (SELF == HOST); self+0x98 = OPPO if so, else HOST
                c.g[A0][0] = Addr(frame.at(c, 0x620)).lw(c);
                c.g[A1][0] = c.g[S3][0];
                call_ptr(c, callee::STRCMP, 0x0025_a3f8)?;
                c.g[V0][0] = (c.g[V0][0] < 1u64) as u64;
                c.g[A1][0] = c.g[S4][0];
                if c.g[V0][0] == 0 {
                    c.g[A1][0] = c.g[S3][0];
                }
                c.g[A0][0] = sx(r32(c, S7).wrapping_add(0x98));
                Addr(r32(c, S7).wrapping_add(0xb4)).sw(c, c.g[V0][0]);
                call_ptr(c, callee::C_BX_STRING_ASSIGN_CSTR.addr, 0x0025_a410)?;
                // SEED -> self+0xB0
                c.g[A0][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A1][0] = sx(tag::SEED);
                call_ptr(c, callee::TAG_FIELD_FIND.addr, 0x0025_a420)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                call_ptr(c, callee::TAG_FIELD_GET_NUMBER.addr, 0x0025_a42c)?;
                Addr(r32(c, S7).wrapping_add(0xb0)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr(r32(c, S7)).lw(c);
                c.g[V0][0] = 0x18;
                let state_is_18 = c.g[V1][0] == c.g[V0][0];
                c.g[A0][0] = c.g[S0][0];
                if state_is_18 {
                    break 'read_tags;
                }
                c.cycles += 3;
                c.g[V0][0] = 0x14;
                let state_is_14 = c.g[V1][0] == c.g[V0][0];
                c.g[V0][0] = 0x19;
                if state_is_14 {
                    break 'read_tags;
                }
                c.cycles += 7;
                Addr(r32(c, S7)).sw(c, c.g[V0][0]);
                callee::NET_GET_GAME_SETUP.call(c, 0x0025_a454)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                call_ptr(c, callee::NET_ABORT_GAME_SETUP.addr, 0x0025_a460)?;
                frame.restore(c, S0, 0x6c0);
                break 'game_start;
            }
            // ---- state 0x18/0x14: strlen(P1 text), maybe configure the race ----
            'configure: {
                c.cycles += 5;
                c.g[V0][0] = 0x19;
                Addr(r32(c, S7)).sw(c, c.g[V0][0]);
                call_ptr(c, callee::STRLEN.addr, 0x0025_a474)?;
                if c.g[V0][0] == 0 {
                    break 'configure;
                }
                // Event type (a1) and event (fp) from the kind (fp) and the
                // event number (s6), block by block as 0x25a478..0x25a514.
                c.cycles += 9;
                call_ptr(c, callee::BE_GET_BE, 0x0025_a484)?;
                c.g[A1][0] = 0;
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, callee::BE_GET_INTERFACE, 0x0025_a490)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[V0][0] = 1;
                let kind_is_1 = c.g[FP][0] == c.g[V0][0];
                c.g[A1][0] = 0;
                if kind_is_1 {
                    // 0x25a4f0: event 14..16 -> type 6, event 5; else type 1.
                    c.cycles += 4;
                    c.g[V0][0] = sx(r32(c, S6).wrapping_sub(0xe));
                    c.g[V0][0] = (c.g[V0][0] < 3u64) as u64;
                    c.g[A1][0] = 6;
                    c.cycles += 2;
                    if c.g[V0][0] == 0 {
                        c.g[A1][0] = 1;
                    } else {
                        c.g[FP][0] = 5;
                    }
                } else if c.g[FP][0] == 0 {
                    // 0x25a4d4: event 14..16 -> type 5, event 4; else 0/0.
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[FP][0] as i64) < 2) as u64;
                    c.g[V0][0] = 2;
                    c.cycles += 2;
                    c.g[V0][0] = sx(r32(c, S6).wrapping_sub(0xe));
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V0][0] < 3u64) as u64;
                    c.g[A1][0] = 5;
                    c.cycles += 2;
                    if c.g[V0][0] == 0 {
                        c.g[A1][0] = 0;
                    } else {
                        c.g[FP][0] = 4;
                    }
                } else if (c.g[FP][0] as i64) >= 2 {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[FP][0] as i64) < 2) as u64;
                    c.g[V0][0] = 2;
                    c.cycles += 2;
                    let kind_is_2 = c.g[FP][0] == c.g[V0][0];
                    c.g[V0][0] = 3;
                    if kind_is_2 {
                        // 0x25a510: type 3.
                        c.cycles += 1;
                        c.g[A1][0] = 3;
                    } else if c.g[FP][0] == c.g[V0][0] {
                        c.cycles += 2;
                        c.g[A1][0] = 2;
                    } else {
                        c.cycles += 2;
                        c.cycles += 2;
                    }
                } else {
                    // Negative kind: type 0, event unchanged.
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[FP][0] as i64) < 2) as u64;
                    c.g[V0][0] = 2;
                    c.cycles += 2;
                    c.g[V0][0] = sx(r32(c, S6).wrapping_sub(0xe));
                    c.cycles += 2;
                }
                c.cycles += 17;
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, callee::BE_NEW_RACE_INT_SET_EVENT_TYPE, 0x0025_a51c)?;
                c.g[A1][0] = c.g[FP][0];
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, callee::BE_NEW_RACE_INT_SET_EVENT, 0x0025_a528)?;
                c.g[V1][0] = 0x0053_0000;
                c.g[A2][0] = Addr(r32(c, GP).wrapping_sub(0x848)).lw(c);
                crate::state::race_setup::TRACK_INDEX.sw(c, c.g[S6][0]);
                c.g[V0][0] = 1;
                Addr(r32(c, GP).wrapping_sub(0x1f38)).sw(c, c.g[V0][0]);
                c.g[A1][0] = 7;
                c.g[A0][0] = Addr(r32(c, A2).wrapping_add(0x78)).lw(c);
                call_ptr(c, callee::BE_GET_INTERFACE, 0x0025_a548)?;
                c.g[V1][0] = 0x0053_0000;
                c.g[V0][0] = Addr(GAME_START_AI_FLAG).lw(c);
                let no_ai_block = c.g[V0][0] == 0;
                c.g[V1][0] = 0x0053_0000;
                if no_ai_block {
                    break 'configure;
                }
                c.cycles += 12;
                c.g[A0][0] = c.g[S0][0];
                c.g[V1][0] = sx(BE_OPTION_STATE);
                c.g[A1][0] = 0;
                c.g[V0][0] = Addr(BE_OPTION_STATE + 0x18).lw(c);
                c.g[V0][0] = c.g[V0][0] | 0x1c0;
                Addr(BE_OPTION_STATE + 0x18).sw(c, c.g[V0][0]);
                call_ptr(c, callee::BE_NEW_RACE_INT_SET_NUM_AI_RIDERS, 0x0025_a574)?;
                c.g[V1][0] = Addr(r32(c, S0).wrapping_add(0xc)).lw(c);
                c.g[A0][0] = Addr(r32(c, V1).wrapping_add(8)).lh(c);
                c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0xc)).lw(c);
                let target = c.g[V0][0] as u32;
                c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
                call_ptr(c, target, 0x0025_a588)?;
                break 'configure;
            }
            // ---- post the kind-0xEF game-start event ----
            c.cycles += 29;
            c.g[S0][0] = 0xef;
            callee::NET_GET_GAME_SETUP.call(c, 0x0025_a590)?;
            c.g[A1][0] = Addr(r32(c, S7).wrapping_add(0xa4)).lw(c);
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = 0;
            callee::LOBBY_MAN_SETUP_NET_RACE.call(c, 0x0025_a5a0)?;
            c.g[A1][0] = sx(NET_EVENT_TAG);
            c.g[A0][0] = 8;
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_a5b8)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[V1][0] = Addr(r32(c, S7).wrapping_add(0xf0)).lw(c);
            Addr(r32(c, S1)).sw(c, c.g[S0][0]);
            c.g[V0][0] = sx(NET_EVENT_VTABLE);
            c.g[A1][0] = sx(STL_BLOCK_TAG);
            Addr(r32(c, S1).wrapping_add(4)).sw(c, c.g[V0][0]);
            Addr(frame.at(c, 0x610)).sw(c, c.g[V1][0]);
            c.g[A0][0] = 0xc;
            c.g[A2][0] = 0x2000_0000;
            c.g[A3][0] = 0;
            call_ptr(c, callee::EA_MEM_ALLOC_NAMED.addr, 0x0025_a5ec)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = sx(r32(c, A1).wrapping_add(8));
            if c.g[V0][0] != 0 {
                Addr(r32(c, A1).wrapping_add(8)).sw(c, c.g[S1][0]);
            }
            c.cycles += 10;
            c.g[V0][0] = Addr(frame.at(c, 0x610)).lw(c);
            Addr(r32(c, A1)).sw(c, c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A1).wrapping_add(4)).sw(c, c.g[V1][0]);
            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(4)).lw(c);
            Addr(r32(c, A0)).sw(c, c.g[A1][0]);
            c.g[V0][0] = Addr(frame.at(c, 0x610)).lw(c);
            Addr(r32(c, V0).wrapping_add(4)).sw(c, c.g[A1][0]);
            Addr(frame.at(c, 0x600)).sw(c, c.g[A1][0]);
            frame.restore(c, S0, 0x6c0);
        }
        c.cycles += 11;
        frame.restore(c, S1, 0x6b0);
        frame.restore(c, S2, 0x6a0);
        frame.restore(c, S3, 0x690);
        frame.restore(c, S4, 0x680);
        frame.restore(c, S5, 0x670);
        frame.restore(c, S6, 0x660);
        frame.restore(c, S7, 0x650);
        frame.restore(c, FP, 0x640);
        frame.restore_ra(c, 0x630);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `LobbyMan_SetupNetRace` (0x259098) constants.

// ---------------------------------------------------------------------------
// `LobbyMan_InitStringFields` (0x268890) constants.

// ---------------------------------------------------------------------------
// `BuddyMan_dtor` (0x2689b8) constants.

// ---------------------------------------------------------------------------
// `Lobby_HashStrCmpNoCase` (0x3eeab8) constants.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;

    pub(crate) use crate::game::dirtysock::tags::tests::put_str;

    pub(crate) use crate::game::movie::movieplayer::tests::base_3 as movie_base;

    #[test]
    fn tag_field_get_string_unescaped_matches() {
        check(
            ee::s06::f_00259310__generated,
            tag_field_get_string_unescaped,
            24,
            &|c, seed| {
                let _ = movie_base(c, seed, 0x2593_10, 2);
                let tag = DATA + 0x1000;
                let dst = DATA + 0x2000;
                let text: &[u8] = match seed % 4 {
                    0 => b"`abcdef",
                    1 => b"abcdef",
                    2 => b"",
                    _ => b"`",
                };
                put_str(c, tag, text);
                c.g[A0][0] = tag as u64;
                c.g[A1][0] = dst as u64;
                c.g[A2][0] = (4 + seed % 13) as u64;
                c.g[A3][0] = 0;
                c.g[T0][0] = 0;
            },
        );
    }

    use crate::difftest::elf_image;
    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::fill;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as SENTINEL_RA;
    use crate::difftest::RA as TEST_RA;

    pub(crate) use crate::game::be::beintstat::tests::allocator;
    pub(crate) use crate::game::bx::bxstring::tests::heap;

    pub(crate) use crate::game::bx::bxstring::tests::put_str_2 as bxstring_put_str;
    pub(crate) use crate::game::bx::bxstringctor::tests::alloc_base as ctor_alloc_base;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_12 as async_pool_base;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_15 as async_quick_play_base;
    pub(crate) use crate::game::fe::feasyncfile::tests::base_16 as async_world_base;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_2 as async_alloc_base;
    pub(crate) use crate::game::fe::feasyncfile::tests::base_3;
    pub(crate) use crate::game::fe::feasyncfile::tests::base_6 as async_ui_phase_base;
    pub(crate) use crate::game::fe::feasyncfile::tests::be_library_4 as async_be_library;
    pub(crate) use crate::game::fe::feasyncfile::tests::be_library_5 as async_be_library_far;

    pub(crate) use crate::game::fe::feasyncfile::tests::diff;

    pub(crate) use crate::game::fe::feasyncfile::tests::fe_base;

    pub(crate) use crate::game::fe::feasyncfile::tests::globals_4 as async_globals;

    pub(crate) use crate::game::fe::feasyncfile::tests::pool;

    pub(crate) use crate::game::fe::feasyncfile::tests::put_str_6 as async_put_bytes;

    pub(crate) use crate::game::fe::feasyncfile::tests::strict;

    pub(crate) use crate::game::fe::feasyncfile::tests::string_4 as async_put_cstr;

    pub(crate) use crate::game::fe::feasyncfile::tests::w_2;
    pub(crate) use crate::game::fe::feasyncfile::tests::w_3;

    pub(crate) use crate::game::fe::feasyncfile::tests::wb;
    pub(crate) use crate::game::fe::feasyncfile::tests::world;

    pub(crate) use crate::game::fe::feasyncfile::tests::world_4;
    pub(crate) use crate::game::fe::feasyncfile::tests::BE;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ2;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ2_3 as RANK_ENTRY_OUT;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ2_4 as QUICK_PLAY_ARG;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ3;

    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ_2;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ_3;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ_4;

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_11 as CHAL_SEEDS;

    pub(crate) use crate::game::fe::festaterewards::tests::base_4 as rewards_heap_base;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::clear;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::gp_at;

    pub(crate) use crate::game::sound::bankmonitor::tests::SEEDS_4;
    pub(crate) use crate::game::wscript::wscriptman::tests::base_6 as wscript_base;
    pub(crate) use crate::game::wscript::wscriptman::tests::clear_5 as wscript_clear;
    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    #[test]
    fn buddy_man_map_presence_state_matches() {
        check(
            ssx3_ee::s07::f_002628c0,
            buddy_man_map_presence_state,
            300,
            &|c, seed| {
                let mut r = Rng(0x0c13_0001 ^ seed as u64);
                scramble(c, &mut r);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => u64::MAX, // negative
                    _ => 5,        // out of range, high
                };
                // Cover present (non-zero) and absent.
                c.bus.write32(
                    DATA + 0xc8,
                    if seed % 7 == 0 { 0 } else { r.next_u32() | 1 },
                );
            },
        );
    }

    pub(crate) fn rng_2(seed: u32, salt: u64) -> Rng {
        Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ salt)
    }

    // ---------------------------------------------------------------- lobby

    // ------------------------------------------------------------ singletons

    // ------------------------------------------------------------- fixtures

    /// The main heap's dlmalloc arena over 256 KiB of test RAM, as
    /// `containers.rs` sets up for its allocator tests.
    pub(crate) const MEM_HEAP: u32 = 0x004f_f250;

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

    pub(crate) fn heap_init(c: &mut Cpu) {
        c.g[GP][0] = GAME_GP as u64;
        run(
            c,
            0x0031_ff60,
            ssx3_ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, (DATA + 0x40000) as u64, 0x40000],
        );
    }

    pub(crate) fn heap_block(c: &mut Cpu, size: u32) -> u32 {
        heap_init(c);
        run(
            c,
            0x0032_0058,
            ssx3_ee::s10::MEM_HeapMemalign,
            &[MEM_HEAP as u64, 16, size as u64],
        ) as u32
    }

    // ------------------------------------------------------------ destructors

    /// The deleting-destructor fixture: `this` is a data pointer (the
    /// allocator tolerates it, as in its own test) and `flags % 3` runs both
    /// the plain and the deleting path.
    pub(crate) fn dtor_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 6);
        c.g[A0][0] = if seed % 8 == 0 {
            0
        } else {
            (DATA + 0x1000 + (r.next_u32() & 0x7_fff0)) as u64
        };
        c.g[A1][0] = (seed % 3) as u64;
    }

    // ---------------------------------------------------------------- lobby

    // ---------------------------------------------------------------- buddy

    // ---------------------------------------------------------- login manager

    // ------------------------------------------------------------------
    // Buddy list.

    /// The engine's size-class pools (`MEM_PoolAlloc`), copied from `oc68`:
    /// allocations up to 0x200 bytes come from the per-class free lists hung
    /// off `gp + 0x2a60..`, which only work when the "pools ready" flag at_3
    /// `gp + 0xdd8` is set (otherwise the pool allocator recurses forever).
    pub(crate) fn pool_allocator(c: &mut Cpu) {
        c.bus.write32(GAME_GP + 0xdd8, 1);
        const POOLS: [(u32, u32, u32); 7] = [
            (0x2a70, 0x800, 8),
            (0x2a60, 0x2000, 0x10),
            (0x2a6c, 0x32000, 0x20),
            (0x2a7c, 0x25800, 0x40),
            (0x2a84, 0x25800, 0x80),
            (0x2a78, 0x20000, 0x100),
            (0x2a68, 0x20000, 0x200),
        ];
        let mut nodes = DATA + 0x24_000;
        for (i, (slot, head, block)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x20_000 + 0x100 * i as u32;
            let base_8 = nodes;
            for n in 0..16u32 {
                let node = base_8 + block * n;
                c.bus.write32(node, if n == 15 { 0 } else { node + block });
            }
            c.bus.write32(pool + head, base_8);
            c.bus.write32(GAME_GP + slot, pool);
            nodes += block * 16;
        }
    }

    pub(crate) fn run_2(c: &mut Cpu, addr: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = SENTINEL_RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, SENTINEL_RA, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    pub(crate) fn heap_init_2(c: &mut Cpu) {
        c.g[GP][0] = GAME_GP as u64;
        run_2(
            c,
            0x0031_ff60,
            ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, (DATA + 0x40000) as u64, 0x40000],
        );
    }

    pub(crate) fn alloc_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        pool_allocator(c);
        heap_init_2(c);
        r
    }

    pub(crate) fn zero(c: &mut Cpu, at_3: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            c.bus.write32(at_3 + i, 0);
        }
    }

    // ----------------------------------------------------------- networking

    // ---------------------------------------------------------- login / usb

    // ------------------------------------------------------------------
    // Lobby / buddies / login.

    #[test]
    fn c_shared_login_man_mc_get_info_matches() {
        check(
            ee::s07::f_00266060__generated,
            c_shared_login_man_mc_get_info,
            SEEDS_4,
            &|c, seed| {
                let _ = machine(c, seed, 0x266060, 0);
                c.g[A0][0] = (seed % 5) as u64;
                c.bus.write32(GAME_GP + 0x2e8, DATA + 0x400);
            },
        );
    }

    /// `BELibrary_GetInstance`'s fast path: a non-null singleton, so the game
    /// never lazily allocates it and reads the rewards file off the disc.
    pub(crate) fn be_library_2(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x3_0000);
    }

    /// Scrambled registers, the game's `gp_8`, the fake-call hooks and a zeroed
    /// BELibrary dummy.
    pub(crate) fn base_8(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(gp_at(-0x1f04), DATA + 0x3_e000);
        r
    }

    /// A vtable at_3 `at_3` whose entries are `{delta, fake}` for each slot offset.
    pub(crate) fn put_vtable(c: &mut Cpu, r: &mut Rng, at_3: u32, slots: &[u32]) -> u32 {
        for (i, &off) in slots.iter().enumerate() {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(at_3 + off, delta as u16);
            c.bus.write32(at_3 + off + 4, FAKE + 0x10 * i as u32);
        }
        at_3
    }

    /// The main heap (0x4ff250) over 256 KiB of test RAM, so `EA_MemAllocNamed`
    /// has a real arena.
    pub(crate) fn put_arena(c: &mut Cpu) {
        c.g[GP][0] = GAME_GP as u64;
        c.g[A0][0] = 0x004f_f250;
        c.g[A1][0] = (DATA + 0x6_0000) as u64;
        c.g[A2][0] = 0x4_0000;
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = 0x0031_ff60;
        ssx3_ee::s10::DLHeap_InitArena(c);
        assert_eq!(
            c.pc,
            crate::difftest::RA as u32,
            "arena init did not return"
        );
    }

    // ------------------------------------------------------------- lobby

    // -------------------------------------------------------------- network

    #[test]
    fn net_event_clone_matches() {
        check(
            ee::s07::f_00267e48__generated,
            net_event_clone,
            40,
            &|c, seed| {
                let mut r = base_8(c, seed, 0x267e);
                put_arena(c);
                c.bus.write32(DATA, r.next_u32());
                fill(c, &mut r, DATA + 4, 16);
                c.g[A0][0] = sx(DATA);
            },
        );
    }

    pub(crate) const SEEDS_7: u32 = 100;

    /// Call a generated helper as a setup step (arguments in a0..t1).
    pub(crate) fn load(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = TEST_RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, TEST_RA, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    /// The main heap's arena over 256 KiB of test RAM, so constructors and
    /// destructors that allocate or free take their normal path.
    pub(crate) fn alloc_ready(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        c.g[GP][0] = GAME_GP as u64;
        load(
            c,
            0x0031_ff60,
            ssx3_ee::s10::f_0031ff60,
            &[MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000],
        );
        c.bus.write32(GAME_GP + 0xdd8, 1);
    }

    /// The dummy world at_3 `world_at`: `+0x84` the game module, its `+0xc` the
    /// race manager. Returns the module address.
    pub(crate) fn dummy_world(c: &mut Cpu, world_at: u32) -> u32 {
        let module = DATA + 0x9000;
        let race = DATA + 0x9400;
        clear(c, world_at, 0x40);
        clear(c, module, 0x100);
        clear(c, race, 0x100);
        c.bus.write32(world_at + 0x84, module);
        c.bus.write32(module + 0xc, race);
        c.bus.write32(gp_at(-0x848), world_at);
        module
    }

    /// The usual globals: a game-like `gp_9`, the BELibrary singleton dummy and
    /// a small world.
    pub(crate) fn common(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(gp_at(-0x1f04), DATA + 0xb000);
        dummy_world(c, DATA + 0x8000);
        clear(c, DATA + 0xb000, 0x100);
        r
    }

    // -------------------------------------------------------- login / voip

    #[test]
    fn cshared_login_man_mc_delete_path_matches() {
        check(
            ssx3_ee::s07::f_00266240__generated,
            cshared_login_man_mc_delete_path,
            100,
            &|c, seed| {
                let _r = machine(c, seed, 0x266240, 3);
                let path = DATA + 0x400;
                let text = b"/mem/0/ssx3\0";
                for (i, b) in text.iter().enumerate() {
                    c.bus.write8(path + i as u32, *b);
                }
                c.g[A0][0] = path as u64;
                c.g[A1][0] = (seed % 0x10) as u64;
            },
        );
    }

    pub(crate) const ARENA: u32 = 0x0010_0000;

    pub(crate) const ARENA_SIZE: u32 = 0x0010_0000;

    /// Runs a generated function to completion as a setup step.
    pub(crate) fn run_4(c: &mut Cpu, addr: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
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

    /// A fresh dlmalloc arena for the main heap.
    pub(crate) fn heap_init_5(c: &mut Cpu) {
        run_4(
            c,
            0x0031_ff60,
            ssx3_ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, ARENA as u64, ARENA_SIZE as u64],
        );
    }

    // ------------------------------------------------------ net event clones

    /// The `cBXString` static-empty-string marker (the value the string dtor
    /// compares against before touching the heap).
    pub(crate) const EMPTY_STRING: u32 = 0x0048_dcd4;

    #[test]
    fn lobby_man_send_chat_matches() {
        check(
            ee::s06::f_0025aae0__generated,
            lobby_man_send_chat,
            32,
            &|c, seed| {
                let mut r = async_alloc_base(c, seed, 0x25aa_e0);
                let s = DATA + 0x100;
                clear(c, s, 0x80);
                w_2(c, s, if seed % 3 == 0 { 0 } else { 1 });
                w_2(c, s + 0x54, DATA + 0x300);
                clear(c, DATA + 0x300, 0x40);
                c.g[A0][0] = sx(s);
                c.g[A1][0] = r.next_u32() as u64;
            },
        );
    }

    #[test]
    fn lobbyman_query_own_stats_matches() {
        check(
            ee::s06::f_0025cfe0__generated,
            lobbyman_query_own_stats,
            8,
            &|c, seed| {
                machine(c, seed, 0x0025_cfe0, 2);
                async_be_library(c);
                world(c);
                pool(c);
                c.g[A0][0] = DATA as u64;
                c.bus.write32(DATA + 0x80, DATA + 0x1000);
                c.bus.write32(DATA + 0x1000, 0x78); // "x\0"
                c.bus.write32(DATA + 0x54, 0);
            },
        );
    }

    #[test]
    fn c_shared_login_man_mc_mkdir_matches() {
        check(
            ee::s07::f_00266170__generated,
            c_shared_login_man_mc_mkdir,
            20,
            &|c, seed| {
                fakes::machine(c, seed, 0x266170, 0);
                async_globals(c);
                c.g[A0][0] = OBJ as u64;
                c.g[A1][0] = OBJ2 as u64;
                c.g[A2][0] = (seed & 7) as u64;
                // Empty name (strcpy stops at_3 the first byte).
                w_3(c, OBJ2, 0);
                w_3(c, GAME_GP + 0x2e8, if seed % 2 == 0 { 0 } else { OBJ3 });
            },
        );
    }

    #[test]
    fn c_shared_login_man_mc_delete_file_matches() {
        check(
            ee::s07::f_002661d8__generated,
            c_shared_login_man_mc_delete_file,
            20,
            &|c, seed| {
                fakes::machine(c, seed, 0x2661d8, 0);
                async_globals(c);
                c.g[A0][0] = OBJ as u64;
                c.g[A1][0] = OBJ2 as u64;
                c.g[A2][0] = (seed & 7) as u64;
                w_3(c, GAME_GP + 0x2e8, if seed % 2 == 0 { 0 } else { OBJ3 });
            },
        );
    }

    // ------------------------------------------------------- net and buddies

    #[test]
    fn lobby_man_request_news_matches() {
        check(
            ee::s06::f_0025e0c8__generated,
            lobby_man_request_news,
            6,
            &|c, seed| {
                let mut r = base_3(c, seed, 0x0025_e0c8, 2);
                c.g[A0][0] = OBJ_2 as u64;
                c.g[A1][0] = r.next_u32() as u64;
                w(c, OBJ_2, if seed % 2 == 0 { 0 } else { 1 });
            },
        );
    }

    pub(crate) fn bb(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    /// A dummy world_2 (`gp - 0x848`) with the race-manager chain the callees
    /// walk: world_2+0x84 -> race man, race man+0x20 (painter), +0x28 (riders),
    /// +0x78 (rider count), world_2+0x7c (rider array).
    pub(crate) fn world_2(c: &mut Cpu) {
        let wld = DATA + 0x1000;
        w(c, GAME_GP.wrapping_sub(0x848), wld);
        w(c, wld + 0x84, DATA + 0x1200);
        w(c, DATA + 0x1200 + 0x20, DATA + 0x3000);
        w(c, DATA + 0x1200 + 0x28, DATA + 0x1400);
        w(c, DATA + 0x1200 + 0x78, 0);
        w(c, wld + 0x7c, DATA + 0x1500);
    }

    /// A NUL-terminated string at_3 `a`.
    pub(crate) fn string(c: &mut Cpu, a: u32, s: &str) {
        for (i, ch) in s.bytes().enumerate() {
            bb(c, a + i as u32, ch);
        }
        bb(c, a + s.len() as u32, 0);
    }

    #[test]
    fn c_shared_login_man_mc_open_matches() {
        check(
            ee::s07::f_002660c8__generated,
            c_shared_login_man_mc_open,
            50,
            &|c, seed| {
                let _ = async_ui_phase_base(c, seed, 0x2660, 3);
                w(
                    c,
                    GAME_GP.wrapping_add(0x2e8),
                    if seed % 3 == 0 { 0 } else { DATA + 0x400 },
                );
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(DATA + 0x200);
                c.g[A2][0] = sx(DATA + 0x300);
                c.g[A3][0] = (seed % 4) as u64;
            },
        );
    }

    // -----------------------------------------------------------------------
    // Audio.

    // ------------------------------------------------------------------
    // Lobby / buddy.

    #[test]
    fn lobby_man_chal_request_host_matches() {
        check(
            ssx3_ee::s06::f_0025fa48__generated,
            lobby_man_chal_request_host,
            CHAL_SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x25fa48, 3);
                async_be_library_far(c);
                world_4(c);
                let this = DATA + 0x100;
                c.g[A0][0] = this as u64;
                let name = DATA + 0x200;
                async_put_cstr(c, name, "rider");
                c.g[A1][0] = name as u64;
                let _ = r.next_u32();
            },
        );
    }

    #[test]
    fn lobby_man_chal_request_join_matches() {
        check(
            ssx3_ee::s06::f_0025fad0__generated,
            lobby_man_chal_request_join,
            CHAL_SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x25fad0, 3);
                async_be_library_far(c);
                world_4(c);
                let this = DATA + 0x100;
                c.g[A0][0] = this as u64;
                let name = DATA + 0x200;
                async_put_cstr(c, name, "rider");
                c.g[A1][0] = name as u64;
                let _ = r.next_u32();
            },
        );
    }

    /// The lazily built BE singleton at_2 `gp-0x1f04` (a zeroed dummy), the
    /// current interface index at_2 `gp-0x1efc`, and interface 0 of the
    /// `0x5308a8` table pointing at_2 a test object whose `+8` vtable slot calls
    /// the fake. Returns the interface object.
    pub(crate) fn be_library_6(c: &mut Cpu, r: &mut Rng) -> u32 {
        c.bus
            .write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
        c.bus.write32(GAME_GP.wrapping_sub(0x1efc), 0);
        let obj = DATA + 0x20_0000;
        let vt = vtable(c, r, &[0x8]);
        c.bus.write32(obj + 4, vt);
        c.bus.write32(0x0053_08a8, obj);
        obj
    }

    #[test]
    fn lobby_man_peek_room_matches() {
        check(
            ee::s06::f_0025d770__generated,
            lobby_man_peek_room,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x25d770, 2);
                be_library_6(c, &mut r);
                c.bus.write32(LOG_RESULTS, 0x11);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = if seed % 3 == 0 {
                    u64::MAX
                } else {
                    (seed % 8) as u64
                };
                c.bus.write32(DATA, if seed % 4 == 0 { 0 } else { 1 });
                c.bus.write32(DATA + 0x54, DATA + 0x1000);
            },
        );
    }

    pub(crate) fn w8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    /// A NUL-terminated string in the test data area.
    pub(crate) fn cstr(c: &mut Cpu, at_3: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            w8(c, at_3 + i as u32, b as u32);
        }
        w8(c, at_3 + s.len() as u32, 0);
    }

    #[test]
    fn buddy_man_is_same_product_at_matches() {
        check(
            ee::s07::f_002633f8__generated,
            buddy_man_is_same_product_at,
            40,
            &|c, seed| {
                let mut r = rewards_heap_base(c, seed, 0x2633f8, 3);
                let obj = DATA + 0x1000;
                c.g[A0][0] = obj as u64;
                c.g[A1][0] = match seed % 3 {
                    0 => (-1i64) as u64,
                    1 => 0x1000,
                    _ => (seed % 8) as u64,
                };
                w(c, obj + 0xec, DATA + 0x2000);
                w(c, DATA + 0x2000 + 0xb0, 0);
                let _ = r.next_u32();
            },
        );
    }

    /// The engine's size-class pool_7 allocator: `gp + 0xdd8` ready plus four
    /// free nodes per size class.
    pub(crate) fn pool_7(c: &mut Cpu) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x6000),
            (0x2a7c, 0x32000),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        w(c, GAME_GP.wrapping_add(0xdd8), 1);
        let nodes = DATA + 0x80_0000;
        for (i, (slot, head)) in POOLS.into_iter().enumerate() {
            let pool_7 = DATA + 0x40_0000 + 0x4_0000 * i as u32;
            let base_9 = nodes + 0x4000 * i as u32;
            for n in 0..4u32 {
                let node = base_9 + 0x40 * n;
                w(c, node, if n == 3 { 0 } else { node + 0x40 });
            }
            w(c, pool_7 + head, base_9);
            w(c, GAME_GP + slot, pool_7);
        }
    }

    #[test]
    fn lobby_man_send_private_message_matches() {
        check(
            ssx3_ee::s06::f_0025fb80__generated,
            lobby_man_send_private_message,
            8,
            &|c, seed| {
                let _ = wscript_base(c, seed, 0x0025_fb80);
                elf_image(c);
                heap(c);
                pool_7(c);
                let lobby = DATA + 0x100;
                let service = DATA + 0x4000;
                wscript_clear(c, lobby, 0x60);
                wscript_clear(c, service, 0x600);
                bxstring_put_str(c, DATA + 0x3000, "player_one");
                bxstring_put_str(c, DATA + 0x3100, "hello there");
                w(c, lobby + 0x54, service);
                w(c, service + 0xc, 0x6964_6c65); // "idle"
                c.g[A0][0] = sx(lobby);
                c.g[A1][0] = sx(DATA + 0x3000);
                c.g[A2][0] = sx(DATA + 0x3100);
            },
        );
    }

    pub(crate) fn put_text(c: &mut Cpu, at_3: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(at_3 + i as u32, *b);
        }
        c.bus.write8(at_3 + text.len() as u32, 0);
    }

    pub(crate) const DST: u32 = DATA + 0x5000;

    pub(crate) const LIST: u32 = DATA + 0x7000;

    pub(crate) const LISTARR: u32 = DATA + 0x7100;

    pub(crate) const ENTRY: u32 = DATA + 0x7200;

    #[test]
    fn lobby_man_get_rank_list_entry_matches() {
        check(
            ee::s06::f_0025f388__generated,
            lobby_man_get_rank_list_entry,
            6,
            &|c, seed| {
                let _ = async_pool_base(c, seed, 0x25f388, 2);
                c.g[A0][0] = OBJ_3 as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = RANK_ENTRY_OUT as u64;
                c.g[A3][0] = (RANK_ENTRY_OUT + 4) as u64;
                w(c, OBJ_3, (seed % 4 != 0) as u32);
                w(c, OBJ_3 + 0xf8, (seed % 3) as u32);
                w(c, OBJ_3 + 0x1ec, LIST);
                w(c, LIST + 0x18, 4);
                w(c, LIST + 0x40, LISTARR);
                w(c, LISTARR, if seed % 2 == 0 { ENTRY } else { 0 });
                w(c, ENTRY, ENTRY);
                w(c, 0x004a_2f30, 0);
            },
        );
    }

    // ----------------------------------------------------------------- lobby

    #[test]
    fn chat_event_clone_matches() {
        check(
            ee::s07::f_002680a8__generated,
            chat_event_clone,
            40,
            &|c, seed| {
                let _r = ctor_alloc_base(c, seed, 0x2680);
                c.g[A0][0] = sx(DATA);
                c.bus.write32(DATA + 8, 0);
                c.bus.write32(DATA + 0xc, 0);
            },
        );
    }

    // ------------------------------------------------------- lobbies and audio

    #[test]
    fn lobby_man_start_quick_play_matches() {
        check(
            ee::s06::f_0025ee20__generated,
            lobby_man_start_quick_play,
            6,
            &|c, seed| {
                let _ = async_quick_play_base(c, seed, 0x0025_ee20, 3);
                c.g[A0][0] = OBJ_4 as u64;
                c.g[A1][0] = QUICK_PLAY_ARG as u64;
                c.g[A2][0] = (seed % 3) as u64;
                w(c, OBJ_4, if seed % 4 == 0 { 1 } else { (seed % 3) as u32 });
                w(c, OBJ_4 + 0xa4, 0);
                w(c, OBJ_4 + 0xa0, 0);
            },
        );
    }

    // ---------------------------------------------------------- buddy list

    #[test]
    fn buddy_man_has_challenger_matches() {
        check(
            ee::s07::f_00263128__generated,
            buddy_man_has_challenger,
            60,
            &|c, seed| {
                let mut r = async_world_base(c, seed, 0x2631, 3);
                c.g[A0][0] = DATA as u64;
                c.pc = 0x0026_3128;
                // Two challengers; the second one's name matches.
                w(c, DATA + 0xbc, DATA + 0x200);
                w(c, DATA + 0xc0, DATA + 0x208);
                w(c, DATA + 0x200, DATA + 0x300);
                w(c, DATA + 0x204, DATA + 0x320);
                for (i, b) in b"alice\0".iter().enumerate() {
                    wb(c, DATA + 0x300 + i as u32, *b);
                }
                for (i, b) in b"bob\0".iter().enumerate() {
                    wb(c, DATA + 0x320 + i as u32, *b);
                }
                let want: &[u8] = match seed % 3 {
                    0 => b"bob\0",
                    1 => b"alice\0",
                    _ => b"carol\0",
                };
                for (i, b) in want.iter().enumerate() {
                    wb(c, DATA + 0x900 + i as u32, *b);
                }
                let _ = r.next_u32();
                c.g[A1][0] = (DATA + 0x900) as u64;
            },
        );
    }

    /// The engine's size-class pool allocator: the "pools ready" flag, seven
    /// class regions with a free-list head past their blocks, and a short
    /// free chain inside each region.
    pub(crate) fn pool8(c: &mut Cpu, _hint: u32) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x6000),
            (0x2a7c, 0x32000),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        c.bus.write32(GAME_GP + 0xdd8, 1);
        for (i, (slot_8, head)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x40_0000 + 0x4_0000 * i as u32;
            for n in 0..7u32 {
                let node = pool + 0x100 + 0x100 * n;
                c.bus.write32(node, if n == 6 { 0 } else { node + 0x100 });
            }
            c.bus.write32(pool + head, pool + 0x100);
            c.bus.write32(GAME_GP + slot_8, pool);
        }
    }

    pub(crate) fn slot_8(c: &mut Cpu, vt: u32, off: u32, f: u32) {
        c.bus.write16(vt + off, 0);
        c.bus.write32(vt + off + 4, f);
    }

    #[test]
    fn lobby_man_create_room_matches() {
        strict(
            ee::s06::f_0025dac0__generated,
            lobby_man_create_room,
            30,
            &|c, seed| {
                let mut r = Rng(0x0025_dac0 ^ (seed as u64) << 8);
                scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                c.bus.write32(DATA, 0);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(DATA + 0x100);
                c.g[A2][0] = (r.next_u32() % 4) as u64;
                c.g[A3][0] = (r.next_u32() % 2) as u64;
            },
        );
    }

    #[test]
    fn lobby_man_parse_name_suggestions_matches() {
        diff(
            ee::s06::f_0025bc48__generated,
            lobby_man_parse_name_suggestions,
            20,
            &|c, seed| {
                let mut r = fe_base(c, seed, 0x25_bc48);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(DATA + 0x2000);
                w(c, DATA + 0x200c, DATA + 0x200);
                async_put_bytes(c, DATA + 0x200, b"a,b,c");
                w(c, DATA + 0x204, r.next_u32());
                for i in 0..8 {
                    w(c, DATA + 0x220 + 4 * i, r.next_u32());
                }
            },
        );
    }

    // -------------------------------------------------------- lobby reply

    // -- LobbyMan reply handlers ----------------------------------------

    /// The BELibrary singleton (`gp - 0x1f04`, a zeroed dummy so nothing reads
    /// the disc).
    pub(crate) fn belib_3(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), BE);
    }

    #[test]
    fn lobbyman_edit_account_matches() {
        diff(
            ee::s06::f_0025bf18__generated,
            lobbyman_edit_account,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x25_bf18, 4);
                belib_3(c);
                let this = DATA + 0x1_0000;
                let msg = DATA + 0x2_0000;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(msg);
                c.bus.write32(this + 0x48, r.next_u32());
                c.bus.write32(this + 0x4c, r.next_u32());
                let head = DATA + 0x4_0000;
                c.bus.write32(this + 0xf0, head);
                c.bus.write32(head, head);
                c.bus.write32(head + 4, head);
                c.bus
                    .write32(msg + 0x44, if seed % 3 == 0 { 0 } else { r.next_u32() | 1 });
                c.bus.write32(msg + 4, r.next_u32());
                c.bus
                    .write32(msg + 0x48, if seed % 2 == 0 { 0 } else { r.next_u32() | 1 });
                c.bus
                    .write32(msg + 0x38, if seed % 5 == 0 { 0 } else { r.next_u32() | 1 });
                c.bus
                    .write32(msg + 0x3c, if seed % 7 == 0 { 0 } else { r.next_u32() | 1 });
                c.bus
                    .write32(msg + 0x4c, if seed % 4 == 0 { 0 } else { r.next_u32() | 1 });
                c.bus.write32(msg + 0xc, r.next_u32() & 0xffff);
            },
        );
    }

    use crate::difftest::check_paths;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::prev_cell;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Write `s` and a terminating NUL at `at`.
    pub(crate) fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// The engine heap, so `EA_MemAllocNamed`/`MEM_AllocInternal` have an arena.
    pub(crate) fn race_report_heap_init(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        const RET: u64 = 0x0012_3450;
        c.g[A0][0] = MEM_HEAP as u64;
        c.g[A1][0] = (DATA + 0x4_0000) as u64;
        c.g[A2][0] = 0x4_0000;
        c.g[RA][0] = RET;
        c.pc = 0x0031_ff60;
        ee::s10::DLHeap_InitArena(c);
        assert_eq!(c.pc, RET as u32, "DLHeap_InitArena did not return");
    }

    /// The size-class pool allocator's heads and free lists.
    pub(crate) fn race_report_pool(c: &mut Cpu) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x6000),
            (0x2a7c, 0x32000),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        c.bus.write32(GAME_GP.wrapping_add(0xdd8), 1);
        for (i, (slot, head)) in POOLS.into_iter().enumerate() {
            let i = i as u32;
            let pl = DATA + 0x40_0000 + 0x4_0000 * i;
            let base = DATA + 0x80_0000 + 0x4000 * i;
            for n in 0..8u32 {
                let node = base + 0x400 * n;
                c.bus.write32(node, if n == 7 { 0 } else { node + 0x400 });
            }
            c.bus.write32(pl + head, base);
            c.bus.write32(GAME_GP.wrapping_add(slot), pl);
        }
    }

    // Branch steering is all seed arithmetic: `seed % 7` the *report==0 exit,
    // `b = seed/7` residues for auth, the race+0x18/+0x9c flags, the table
    // player order, the +0xa0 player and the zero timers; the +0xa4 player
    // and the +0x3c timer from `seed / 17` and `seed / 19`; finishes seed % 3.
    #[test]
    fn lobby_man_send_race_report_matches() {
        check(
            ee::s06::f_0025fd50__generated,
            lobby_man_send_race_report,
            210,
            &|c, seed| {
                let mut r = machine(c, seed, 0x25_fd50, 0);
                elf_image(c);
                race_report_heap_init(c);
                race_report_pool(c);
                let b = seed / 7;
                // BELibrary dummy, interface table and world.
                c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x3_0000);
                c.bus.write32(GAME_GP.wrapping_sub(0x1efc), 0);
                c.bus.write32(0x0053_08a8, DATA + 0x8000);
                c.bus.write32(DATA + 0x8000 + 4, DATA + 0x8100);
                c.bus.write16(DATA + 0x8100 + 8, 0);
                c.bus.write32(DATA + 0x8100 + 0xc, FAKE);
                let world = DATA + 0x9000;
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x78, DATA + 0x9100);
                c.bus.write32(world + 0xc0, DATA + 0x9200);
                c.bus
                    .write32(DATA + 0x9200 + 0x9c, if (b / 5) % 2 == 0 { 0 } else { 1 });
                // Race state and the static player-order table.
                let race = DATA + 0x2000;
                c.bus.write32(GAME_GP.wrapping_sub(0x204), race);
                let f18 = (b / 2) % 3;
                c.bus.write32(race + 0x18, if f18 == 0 { 0 } else { 1 });
                c.bus.write32(race + 0x9c, if f18 == 2 { 1 } else { 0 });
                c.bus.write32(
                    race + 0xa0,
                    if (b / 12) % 2 == 0 { 0 } else { DATA + 0x4000 },
                );
                c.bus.write32(
                    race + 0xa4,
                    if (seed / 17) % 2 == 0 {
                        0
                    } else {
                        DATA + 0x4100
                    },
                );
                c.bus
                    .write32(race + 0x34, if (b / 3) % 2 == 0 { 0 } else { 100 });
                c.bus
                    .write32(race + 0x38, if (b / 5) % 2 == 0 { 0 } else { 250 });
                c.bus
                    .write32(race + 0x3c, if (seed / 19) % 2 == 0 { 0 } else { 400 });
                c.bus.write32(race + 0x10, (seed / 11) % 2);
                c.bus.write32(race + 0x14, (seed / 13) % 2);
                for off in [0xcu32, 0x1c, 0x20, 0x24, 0x28, 0x30, 0xb4] {
                    c.bus.write32(race + off, r.next_u32());
                }
                c.bus
                    .write32(0x0053_4b38, if (b / 6) % 2 == 0 { 0 } else { 1 });
                c.bus.write32(0x0053_4b30 + 0x328, r.next_u32());
                c.bus.write32(0x0053_4b30 + 0x32c, r.next_u32());
                // Track id / desync byte and the finish-indexed tables.
                // Tracks 14-16 are the range the event byte is checked for;
                // 0 and 17 lie outside it. `b / 4` and `b / 8` share digits, so
                // track 17 only meets event byte 4; the bound needs only the track.
                let track = [0u32, 14, 15, 16, 17][((b / 4) % 5) as usize];
                c.bus.write32(0x0053_5c08, track);
                c.bus
                    .write8(0x0053_5c12, if (b / 8) % 2 == 0 { 4 } else { 7 });
                for i in 0..4u32 {
                    c.bus
                        .write32(0x0053_66a8 + 4 * i, if (seed + i) % 2 == 0 { 0 } else { 1 });
                    c.bus.write32(0x0053_6640 + 4 * i, r.next_u32());
                }
                // Report object, names and the lobby list head.
                let report = DATA + 0x1000;
                c.bus
                    .write32(report, if seed % 7 == 0 { 0 } else { DATA + 0x6000 });
                c.bus.write32(report + 0x54, 0);
                c.bus.write32(report + 0xf0, DATA + 0x5000);
                c.bus.write32(DATA + 0x5000 + 4, DATA + 0x5100);
                c.bus.write32(report + 0x90, DATA + 0x3000);
                c.bus.write32(report + 0x94, DATA + 0x3100);
                c.bus.write32(report + 0x9c, DATA + 0x3200);
                c.bus.write32(report + 0xa0, r.next_u32());
                put_cstr(c, DATA + 0x3000, b"rider zero");
                put_cstr(c, DATA + 0x3100, b"rider one");
                put_cstr(c, DATA + 0x3200, b"auth-str");
                // Two rider stat blocks: payload ints, seed-derived edge floats.
                const EDGE: [u32; 10] = [
                    0,
                    0x8000_0000,
                    0x3f80_0000,
                    0xbf80_0000,
                    0x7f80_0000,
                    0x7fc0_0000,
                    0x4b00_0000,
                    0xcf00_0000,
                    0x42c8_0000,
                    0x0000_0001,
                ];
                for (si, stats) in [DATA + 0x7000, DATA + 0x7200].into_iter().enumerate() {
                    for off in RIDER_STATS_INT_OFFS
                        .iter()
                        .chain(RIDER_STATS_TAIL_OFFS.iter())
                    {
                        c.bus.write32(stats + off, r.next_u32());
                    }
                    for (i, &off) in RIDER_STATS_FLOAT_OFFS.iter().enumerate() {
                        c.bus
                            .write32(stats + off, EDGE[(seed as usize + si * 3 + i) % 10]);
                    }
                }
                c.g[A0][0] = sx(report);
                c.g[A1][0] = if b % 2 == 0 { 0 } else { sx(DATA + 0x3300) };
                c.g[A2][0] = (seed % 3) as u64;
                c.g[A3][0] = ((seed / 3) % 3) as u64;
                c.g[T0][0] = sx(DATA + 0x7000);
                c.g[T1][0] = sx(DATA + 0x7200);
                c.pc = 0x0025_fd50;
            },
        );
    }

    pub(crate) const MEM_FAKES_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const MEM_FAKES_MAGIC: u32 = 0x0c40_2001;

    pub(crate) fn mem_fake_alloc(c: &mut Cpu) {
        if c.bus.read32(MEM_FAKES_CTRL) != MEM_FAKES_MAGIC {
            return fall_back(c, prev_cell(mem_fake_alloc), ee::s10::f_00317d70__generated);
        }
        let n = c.bus.read32(MEM_FAKES_CTRL + 4);
        c.bus.write32(MEM_FAKES_CTRL + 4, n + 1);
        c.g[V0][0] = c.bus.read32(MEM_FAKES_CTRL + 0x10 + 4 * (n & 7)) as u64;
        c.cycles += 11;
        ret(c);
    }

    pub(crate) fn mem_fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(MEM_FAKES_CTRL) != MEM_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(mem_fake_strcpy),
                ee::s15::f_004166f4__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        for i in 0..0x1000u32 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 {
                break;
            }
        }
        c.g[V0][0] = c.g[A0][0];
        c.cycles += 5;
        ret(c);
    }

    pub(crate) fn mem_fake_delete(c: &mut Cpu) {
        if c.bus.read32(MEM_FAKES_CTRL) != MEM_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(mem_fake_delete),
                ee::s10::f_00317e50__generated,
            );
        }
        c.cycles += 3;
        ret(c);
    }

    pub(crate) fn mem_fakes_hook() {
        hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            mem_fake_alloc,
            prev_cell(mem_fake_alloc),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_004166F4),
            mem_fake_strcpy,
            prev_cell(mem_fake_strcpy),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            mem_fake_delete,
            prev_cell(mem_fake_delete),
        );
    }

    pub(crate) fn mem_fake_new(c: &mut Cpu) {
        if c.bus.read32(MEM_FAKES_CTRL) != MEM_FAKES_MAGIC {
            return fall_back(c, prev_cell(mem_fake_new), ee::s10::f_00317e30__generated);
        }
        c.g[V0][0] = c.bus.read32(MEM_FAKES_CTRL + 0x18) as u64;
        c.cycles += 7;
        ret(c);
    }

    pub(crate) fn mem_fake_free(c: &mut Cpu) {
        if c.bus.read32(MEM_FAKES_CTRL) != MEM_FAKES_MAGIC {
            return fall_back(c, prev_cell(mem_fake_free), ee::s10::f_00317e98__generated);
        }
        c.cycles += 3;
        ret(c);
    }

    pub(crate) fn mem_fakes_hook_with_new() {
        mem_fakes_hook();
        hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            mem_fake_new,
            prev_cell(mem_fake_new),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            mem_fake_free,
            prev_cell(mem_fake_free),
        );
    }

    /// `RiderIface_HasVisited` (0x1406c0): returns 0 in 2 cycles.
    pub(crate) const RIDER_IFACE_HAS_VISITED: u32 = 0x0014_06c0;
    /// `SLoginMc_IsAvailable` (0x3fb278): returns 1 in 2 cycles.
    pub(crate) const SLOGIN_MC_IS_AVAILABLE: u32 = 0x003f_b278;

    /// A shared-login card object at `gp+MC_CARD_GP` (port 0) with its
    /// vtable; `slots` gives `(slot, function)` pairs (delta 0). Returns the
    /// card. The game image supplies the jump tables.
    pub(crate) fn shared_login_card(c: &mut Cpu, slots: &[(u32, u32)]) -> u32 {
        elf_image(c);
        let card = DATA + 0x1000;
        let vt = DATA + 0x2000;
        c.bus.write32(GAME_GP.wrapping_add(MC_CARD_GP as u32), card);
        c.bus.write32(card, vt);
        c.bus.write32(card + 0xc, 0);
        for &(slot, f) in slots {
            c.bus.write16(vt + slot, 0);
            c.bus.write32(vt + slot + 4, f);
        }
        card
    }

    /// `cSharedLoginMan_Update`: state `seed % 24` through the game's table at
    /// 0x480f40 (23 is out of range); by `seed / 24 % 2` the card is idle
    /// (slot 0x58 returns 0, so the stage runs) or busy (returns 1); by
    /// `seed / 48 % 2` the SLogin object has finished (`+0xd0 == 4`, so
    /// `SLogin_Poll` returns 0 with status 0) or runs its callback (a fake,
    /// non-zero), and `gp+0x850` is 0 or 1. The card's other slots (0x18,
    /// 0x28, 0x40) return 0.
    pub(crate) fn shared_login_update_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x265a68, 0);
        c.pc = 0x0026_5a68;
        let busy = if seed / 24 % 2 == 1 {
            SLOGIN_MC_IS_AVAILABLE
        } else {
            RIDER_IFACE_HAS_VISITED
        };
        shared_login_card(
            c,
            &[
                (0x18, RIDER_IFACE_HAS_VISITED),
                (0x28, RIDER_IFACE_HAS_VISITED),
                (0x40, RIDER_IFACE_HAS_VISITED),
                (0x58, busy),
            ],
        );
        let finished = seed / 48 % 2 == 0;
        let slogin = DATA + 0x3000;
        c.bus.write32(GAME_GP.wrapping_add(0x1ad4), slogin);
        c.bus.write32(slogin + 0xd0, if finished { 4 } else { 0 });
        c.bus.write32(slogin + 0xd4, FAKE + 0x20);
        c.bus.write32(
            GAME_GP.wrapping_add(MC_SAVED_RESULT_GP as u32),
            seed / 48 % 2,
        );
        let self_ = DATA;
        c.g[A0][0] = self_ as u64;
        c.bus.write32(self_, seed % 24);
        c.bus.write32(self_ + 4, 0);
    }

    #[test]
    fn c_shared_login_man_update_matches() {
        // Every cycle total the fixture produces: each table target with both card answers.
        const PATHS: &[u64] = &[
            20, 27, 36, 41, 42, 45, 47, 48, 54, 74, 128, 133, 147, 156, 187, 201,
        ];
        check_paths(
            ee::s07::f_00265a68__generated,
            c_shared_login_man_update,
            96,
            PATHS,
            &|c, seed| shared_login_update_fixture(c, seed),
        );
    }

    /// Gate and steering words of the `cSetupMan_Update` fakes.
    pub(crate) const SETUP_MAN_UPDATE_CTRL: u32 = DATA + 0xf_0000;

    pub(crate) const SETUP_MAN_UPDATE_MAGIC: u32 = 0x0c40_32b8;

    pub(crate) const SETUP_MAN_UPDATE_POP_PRESENT: u32 = SETUP_MAN_UPDATE_CTRL + 0x04;

    pub(crate) const SETUP_MAN_UPDATE_MSG: u32 = SETUP_MAN_UPDATE_CTRL + 0x08;

    pub(crate) const SETUP_MAN_UPDATE_HAS: u32 = SETUP_MAN_UPDATE_CTRL + 0x18;

    /// `BuddyMan_IsConnected` answers, one bit per call.
    pub(crate) const SETUP_MAN_UPDATE_CONNECTED: u32 = SETUP_MAN_UPDATE_CTRL + 0x1c;

    pub(crate) const SETUP_MAN_UPDATE_CONNECTED_CALLS: u32 = SETUP_MAN_UPDATE_CTRL + 0x20;

    /// What `BuddyMan_Create` stores at `gp+BUDDY_MAN_GP` (0: it fails).
    pub(crate) const SETUP_MAN_UPDATE_CREATED: u32 = SETUP_MAN_UPDATE_CTRL + 0x30;

    pub(crate) const SETUP_MAN_UPDATE_UNWIND_AT: u32 = SETUP_MAN_UPDATE_CTRL + 0x24;

    pub(crate) const SETUP_MAN_UPDATE_FAKE_COUNT: u32 = SETUP_MAN_UPDATE_CTRL + 0x28;

    pub(crate) const SETUP_MAN_UPDATE_ALLOC_COUNT: u32 = SETUP_MAN_UPDATE_CTRL + 0x2c;

    /// Count one fake call; true (with `pc` parked) when this call unwinds.
    pub(crate) fn setup_man_update_fake_step(c: &mut Cpu) -> bool {
        let n = c.bus.read32(SETUP_MAN_UPDATE_FAKE_COUNT);
        c.bus.write32(SETUP_MAN_UPDATE_FAKE_COUNT, n + 1);
        if n == c.bus.read32(SETUP_MAN_UPDATE_UNWIND_AT) {
            c.pc = 0xdead_0000;
            return true;
        }
        false
    }

    /// The next fake allocation block (distinct, writable, non-zero).
    pub(crate) fn setup_man_update_fake_block(c: &mut Cpu) -> u64 {
        let n = c.bus.read32(SETUP_MAN_UPDATE_ALLOC_COUNT);
        c.bus.write32(SETUP_MAN_UPDATE_ALLOC_COUNT, n + 1);
        (DATA + 0x4_0000 + (n & 7) * 0x2000) as u64
    }

    macro_rules! setup_man_update_plain_fake {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(SETUP_MAN_UPDATE_CTRL) != SETUP_MAN_UPDATE_MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                if setup_man_update_fake_step(c) {
                    return;
                }
                c.cycles += 7;
                ret(c);
            }
        };
    }

    setup_man_update_plain_fake!(setup_man_update_fake_flush, ee::s07::f_00264b20__generated);

    setup_man_update_plain_fake!(setup_man_update_fake_delete, ee::s10::f_00317e50__generated);

    pub(crate) fn setup_man_update_fake_pop(c: &mut Cpu) {
        if c.bus.read32(SETUP_MAN_UPDATE_CTRL) != SETUP_MAN_UPDATE_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_man_update_fake_pop),
                ee::s07::f_002649b0__generated,
            );
        }
        if setup_man_update_fake_step(c) {
            return;
        }
        c.cycles += 7;
        if c.bus.read32(SETUP_MAN_UPDATE_POP_PRESENT) == 0 {
            c.g[V0][0] = 0;
        } else {
            let dst = c.g[A1][0] as u32;
            for i in 0..5u32 {
                let w = c.bus.read32(SETUP_MAN_UPDATE_MSG + 4 * i);
                c.bus.write32(dst + 4 * i, w);
            }
            c.g[V0][0] = 0x14;
        }
        ret(c);
    }

    pub(crate) fn setup_man_update_fake_alloc_packet(c: &mut Cpu) {
        if c.bus.read32(SETUP_MAN_UPDATE_CTRL) != SETUP_MAN_UPDATE_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_man_update_fake_alloc_packet),
                ee::s07::f_00264960__generated,
            );
        }
        if setup_man_update_fake_step(c) {
            return;
        }
        c.cycles += 7;
        c.g[V0][0] = setup_man_update_fake_block(c);
        ret(c);
    }

    pub(crate) fn setup_man_update_fake_mem_alloc(c: &mut Cpu) {
        if c.bus.read32(SETUP_MAN_UPDATE_CTRL) != SETUP_MAN_UPDATE_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_man_update_fake_mem_alloc),
                ee::s10::f_00317d70__generated,
            );
        }
        if setup_man_update_fake_step(c) {
            return;
        }
        c.cycles += 7;
        c.g[V0][0] = setup_man_update_fake_block(c);
        ret(c);
    }

    pub(crate) fn setup_man_update_fake_has_challenger(c: &mut Cpu) {
        if c.bus.read32(SETUP_MAN_UPDATE_CTRL) != SETUP_MAN_UPDATE_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_man_update_fake_has_challenger),
                ee::s07::f_00263128__generated,
            );
        }
        if setup_man_update_fake_step(c) {
            return;
        }
        c.cycles += 7;
        c.g[V0][0] = c.bus.read32(SETUP_MAN_UPDATE_HAS) as u64;
        ret(c);
    }

    pub(crate) fn setup_man_update_fake_buddy_connected(c: &mut Cpu) {
        if c.bus.read32(SETUP_MAN_UPDATE_CTRL) != SETUP_MAN_UPDATE_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_man_update_fake_buddy_connected),
                ee::s06::f_00261460__generated,
            );
        }
        if setup_man_update_fake_step(c) {
            return;
        }
        c.cycles += 7;
        // One answer bit per call, in call order.
        let k = c.bus.read32(SETUP_MAN_UPDATE_CONNECTED_CALLS);
        c.bus.write32(SETUP_MAN_UPDATE_CONNECTED_CALLS, k + 1);
        c.g[V0][0] = (c.bus.read32(SETUP_MAN_UPDATE_CONNECTED) >> k & 1) as u64;
        ret(c);
    }

    /// `BuddyMan_Create`: stores the buddy manager at `gp+BUDDY_MAN_GP` when
    /// the steering word says it succeeds.
    pub(crate) fn setup_man_update_fake_buddy_create(c: &mut Cpu) {
        if c.bus.read32(SETUP_MAN_UPDATE_CTRL) != SETUP_MAN_UPDATE_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_man_update_fake_buddy_create),
                ee::s06::f_00260f80__generated,
            );
        }
        if setup_man_update_fake_step(c) {
            return;
        }
        c.cycles += 7;
        let buddy = c.bus.read32(SETUP_MAN_UPDATE_CREATED);
        c.bus
            .write32(GAME_GP.wrapping_add(BUDDY_MAN_GP as u32), buddy);
        ret(c);
    }

    setup_man_update_plain_fake!(
        setup_man_update_fake_buddy_reconnect,
        ee::s06::f_002613c8__generated
    );

    setup_man_update_plain_fake!(
        setup_man_update_fake_lobby_disconnect,
        ee::s06::f_0025b800__generated
    );

    /// Hooks the `cSetupMan_Update` fakes (gated by `SETUP_MAN_UPDATE_CTRL`).
    pub(crate) fn setup_man_update_hooks() {
        hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_002649B0),
            setup_man_update_fake_pop,
            prev_cell(setup_man_update_fake_pop),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_00264B20),
            setup_man_update_fake_flush,
            prev_cell(setup_man_update_fake_flush),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_00264960),
            setup_man_update_fake_alloc_packet,
            prev_cell(setup_man_update_fake_alloc_packet),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            setup_man_update_fake_mem_alloc,
            prev_cell(setup_man_update_fake_mem_alloc),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            setup_man_update_fake_delete,
            prev_cell(setup_man_update_fake_delete),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_00263128),
            setup_man_update_fake_has_challenger,
            prev_cell(setup_man_update_fake_has_challenger),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_00261460),
            setup_man_update_fake_buddy_connected,
            prev_cell(setup_man_update_fake_buddy_connected),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_00260F80),
            setup_man_update_fake_buddy_create,
            prev_cell(setup_man_update_fake_buddy_create),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_002613C8),
            setup_man_update_fake_buddy_reconnect,
            prev_cell(setup_man_update_fake_buddy_reconnect),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025B800),
            setup_man_update_fake_lobby_disconnect,
            prev_cell(setup_man_update_fake_lobby_disconnect),
        );
    }

    /// Packet types `cSetupMan_Update` dispatches (and 0x77, which no table
    /// lists).
    pub(crate) const SETUP_MAN_UPDATE_TYPES: [u32; 19] = [
        0xf, 0x10, 1, 3, 5, 0xf8, 0xfa, 7, 9, 0xb, 0xd, 0, 2, 4, 6, 8, 0xa, 0xc, 0x77,
    ];

    /// The setup manager at `DATA` in `state` with the host and stats flags,
    /// a queued packet of `kind` (`None`: the queue is empty), the fakes'
    /// answers (`has`: HasChallenger, `connected`: IsConnected bits per
    /// call, `buddy`: the buddy manager at `gp+BUDDY_MAN_GP`, `created`: what
    /// Create stores there) and the fake call that unwinds (`u32::MAX`:
    /// none).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn setup_man_update_fixture(
        c: &mut Cpu,
        seed: u32,
        state: u32,
        host: bool,
        stats: bool,
        kind: Option<u32>,
        has: u32,
        connected: u32,
        buddy: bool,
        unwind_at: u32,
    ) {
        // Real callees on the packet paths allocate: give both sides the
        // pool allocator and a DLHeap arena.
        let _r = crate::game::dirtysock::tagsunk::tests::alloc_machine(c, seed, 0x2642_b8);
        c.pc = 0x0026_42b8;
        let this = DATA;
        c.g[A0][0] = sx(this);
        c.bus.write32(this, state);
        c.bus.write32(this + SETUP_HOST_FLAG, host as u32);
        c.bus.write32(this + SETUP_STATS_FLAG, stats as u32);
        c.bus.write32(this + SETUP_SEND_TAIL, 0);
        c.bus.write32(this + SETUP_SEND_HEAD, 0);
        c.bus.write32(this + SETUP_CHANNEL, 0);
        c.bus.write32(SETUP_MAN_UPDATE_CTRL, SETUP_MAN_UPDATE_MAGIC);
        c.bus
            .write32(SETUP_MAN_UPDATE_POP_PRESENT, kind.is_some() as u32);
        c.bus.write32(SETUP_MAN_UPDATE_MSG, kind.unwrap_or(0));
        c.bus.write32(SETUP_MAN_UPDATE_MSG + 4, seed % 9);
        c.bus.write32(SETUP_MAN_UPDATE_MSG + 8, seed % 5);
        c.bus.write32(SETUP_MAN_UPDATE_MSG + 0xc, seed % 7);
        c.bus.write32(SETUP_MAN_UPDATE_MSG + 0x10, seed % 3);
        c.bus.write32(SETUP_MAN_UPDATE_HAS, has);
        c.bus.write32(SETUP_MAN_UPDATE_CONNECTED, connected);
        c.bus.write32(SETUP_MAN_UPDATE_CONNECTED_CALLS, 0);
        c.bus.write32(SETUP_MAN_UPDATE_UNWIND_AT, unwind_at);
        c.bus.write32(SETUP_MAN_UPDATE_FAKE_COUNT, 0);
        c.bus.write32(SETUP_MAN_UPDATE_ALLOC_COUNT, 0);
        // Globals: comm system (gp-0x238), buddy manager (gp+0x238), lobby
        // (gp-0xc8), app (gp-0x848).
        let comm = DATA + 0x1000;
        let lobby = DATA + 0x2000;
        let app = DATA + 0x3000;
        let buddy_man = DATA + 0x1800;
        c.bus.write32(SETUP_MAN_UPDATE_CREATED, buddy_man);
        c.bus.write32(
            GAME_GP.wrapping_add(BUDDY_MAN_GP as u32),
            if buddy { buddy_man } else { 0 },
        );
        c.bus.write32(GAME_GP - NET_COMM_SYSTEM_GP, comm);
        c.bus
            .write32(GAME_GP.wrapping_add(LOBBY_INSTANCE_GP as u32), lobby);
        c.bus.write32(GAME_GP - 0x848, app);
        c.bus.write32(comm, DATA + 0x1100);
        c.bus.write32(DATA + 0x1100 + 8, DATA + 0x1200);
        c.bus.write16(DATA + 0x1200 + 0x38, 0);
        c.bus.write32(DATA + 0x1200 + 0x3c, RIDER_IFACE_HAS_VISITED);
        c.bus.write16(DATA + 0x1200 + 0x40, 0);
        c.bus.write32(DATA + 0x1200 + 0x44, RIDER_IFACE_HAS_VISITED);
        c.bus.write32(lobby, 0);
        c.bus.write32(lobby + 0x98, DATA + 0x900);
        c.bus.write32(lobby + 0xbc, DATA + 0x200);
        c.bus.write32(lobby + 0xc0, DATA + 0x200);
        c.bus.write32(lobby + SETUP_LIST_HEAD, DATA + 0x2800);
        c.bus.write32(app + 0x78, DATA + 0x3100);
        // BELibrary dummy (GetInstance reads gp-0x1f04).
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x3200);
        c.bus.write32(DATA + 0x3200 + 4, DATA + 0x3300);
        c.bus.write16(DATA + 0x3300 + 8, 0);
        c.bus.write32(DATA + 0x3300 + 0xc, RIDER_IFACE_HAS_VISITED);
    }

    /// `cSetupMan_Update`, every packet type (and an empty queue) crossed
    /// with the role, the state (0, 8, and the handshake states 5 and 10) and
    /// the stats flag: `seed % 20` the type (19: no packet), `seed / 20 % 2`
    /// the host flag, `seed / 40 % 4` the state, `seed / 160 % 2` the stats
    /// flag. Seeds 320-639 repeat the cross with one fake call unwinding
    /// (index `seed / 7 % 8`). Real callees: the packet handlers (they
    /// cannot unwind here) and the channel vtable leaf; faked: PopPacket,
    /// FlushSendQueue, AllocPacket, MemAlloc, operator delete and the
    /// buddy/lobby calls of the challenger drop.
    #[test]
    fn c_setup_man_update_matches() {
        setup_man_update_hooks();
        // Every cycle total of the unwind-free half (seeds 0-319): the handlers of all four chains.
        const PATHS: &[u64] = &[
            102, 106, 108, 110, 112, 120, 121, 122, 123, 124, 127, 129, 131, 133, 137, 156, 164,
            175, 177, 178, 181, 183, 184, 185, 187, 188, 189, 191, 193, 194, 195, 198, 200, 201,
            204, 205, 221, 223, 225, 226, 227, 228, 229, 230, 231, 233, 234, 235, 237, 238, 239,
            242, 245, 248, 249, 277, 281, 282, 283, 296, 299, 304, 306, 308, 319, 327, 436, 438,
            440, 442, 444, 446, 450, 455, 457, 458, 460, 461, 464, 494, 507, 515, 518, 520, 524,
            525, 527, 531, 557, 559, 562, 563, 564, 568, 640, 648, 650, 658, 693, 701, 703, 711,
            749, 752, 759, 760, 773, 796, 812, 826, 849, 866, 981, 992, 1045,
        ];
        check_paths(
            ee::s07::f_002642b8__generated,
            c_setup_man_update,
            640,
            PATHS,
            &|c, seed| {
                let t = seed % 20;
                let kind = (t < 19).then(|| SETUP_MAN_UPDATE_TYPES[t as usize]);
                let host = seed / 20 % 2 == 1;
                let state = [0, 8, 5, 10][(seed / 40 % 4) as usize];
                let stats = seed / 160 % 2 == 1;
                let unwind_at = if seed >= 320 { seed / 7 % 8 } else { u32::MAX };
                setup_man_update_fixture(c, seed, state, host, stats, kind, 1, 3, true, unwind_at);
            },
        );
    }

    /// The client's type-5 packet (`cSetupMan_ClientRecvMsg5`) before state
    /// 7, with each fake call in turn unwinding, so the handler's first
    /// allocation unwinds with the dispatch compare still in v0: `seed % 2`
    /// the state (0 or the handshake state 5), `seed / 2 % 2` the stats
    /// flag, `seed / 4 % 8` the fake call that unwinds.
    #[test]
    fn c_setup_man_update_client_msg5_unwind_matches() {
        const SEEDS: u32 = 32;
        assert_eq!(SEEDS, 2 * 2 * 8, "state x stats x unwinding call");
        setup_man_update_hooks();
        check(
            ee::s07::f_002642b8__generated,
            c_setup_man_update,
            SEEDS,
            &|c, seed| {
                let state = [0, 5][(seed % 2) as usize];
                let stats = seed / 2 % 2 == 1;
                let unwind_at = seed / 4 % 8;
                setup_man_update_fixture(
                    c,
                    seed,
                    state,
                    false,
                    stats,
                    Some(5),
                    1,
                    3,
                    true,
                    unwind_at,
                );
            },
        );
    }

    /// The challenger drop (types 0xf8 and 0xfa) in both roles before and
    /// from state 7, crossed with the fakes' answers: `seed % 2` the type,
    /// `seed / 2 % 2` the host flag, `seed / 4 % 2` the state (0 or 8),
    /// `seed / 8 % 2` HasChallenger, `seed / 16 % 4` the two IsConnected
    /// answers, `seed / 64 % 2` whether the buddy manager exists (Create
    /// then stores it).
    #[test]
    fn c_setup_man_update_drop_matches() {
        setup_man_update_hooks();
        // Every cycle total of the drop cross.
        const PATHS: &[u64] = &[
            166, 168, 170, 171, 172, 173, 174, 175, 176, 177, 178, 179, 180, 181, 182, 183, 184,
            185, 187, 189, 190, 191, 192, 193, 194, 221, 223, 225, 226, 227, 228, 229, 230, 231,
            232, 233, 234, 235, 236, 237, 238, 239, 240, 241, 242, 243, 244, 245, 246, 247, 248,
            249, 250, 252, 254, 255, 256, 257, 258, 259,
        ];
        check_paths(
            ee::s07::f_002642b8__generated,
            c_setup_man_update,
            128,
            PATHS,
            &|c, seed| {
                let kind = Some([0xf8, 0xfa][(seed % 2) as usize]);
                let host = seed / 2 % 2 == 1;
                let state = [0, 8][(seed / 4 % 2) as usize];
                let has = seed / 8 % 2;
                let connected = seed / 16 % 4;
                let buddy = seed / 64 % 2 == 1;
                setup_man_update_fixture(
                    c,
                    seed,
                    state,
                    host,
                    false,
                    kind,
                    has,
                    connected,
                    buddy,
                    u32::MAX,
                );
            },
        );
    }

    /// The types just past two dispatch bounds, which no table lists: 0xe
    /// (the client's split at 0xe) and 0xf9 (the host's at 0xf9). `seed % 2`
    /// the type, `seed / 2 % 2` the host flag, `seed / 4 % 4` the state as
    /// in the main cross, `seed / 16 % 2` the stats flag.
    #[test]
    fn c_setup_man_update_bounds_matches() {
        setup_man_update_hooks();
        // Every cycle total of the cross.
        const PATHS: &[u64] = &[
            122, 124, 125, 127, 131, 133, 137, 178, 179, 181, 458, 459, 460, 461, 464, 465,
        ];
        check_paths(
            ee::s07::f_002642b8__generated,
            c_setup_man_update,
            32,
            PATHS,
            &|c, seed| {
                let kind = Some([0xe, 0xf9][(seed % 2) as usize]);
                let host = seed / 2 % 2 == 1;
                let state = [0, 8, 5, 10][(seed / 4 % 4) as usize];
                let stats = seed / 16 % 2 == 1;
                setup_man_update_fixture(c, seed, state, host, stats, kind, 1, 3, true, u32::MAX);
            },
        );
    }

    pub(crate) const SETUP_FAKES_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const SETUP_FAKES_MAGIC: u32 = 0x0c40_4001;

    pub(crate) const SETUP_SELF: u32 = DATA + 0x400;

    pub(crate) fn zero_words(c: &mut Cpu, addr: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            c.bus.write32(addr + i, 0);
        }
    }

    pub(crate) fn setup_fake_alloc(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_alloc),
                ee::s10::f_00317d70__generated,
            );
        }
        let n = c.bus.read32(SETUP_FAKES_CTRL + 4);
        c.bus.write32(SETUP_FAKES_CTRL + 4, n + 1);
        c.g[V0][0] = sx(DATA + 0x8_0000 + (n & 7) * 0x40);
        c.cycles += 11;
        ret(c);
    }

    pub(crate) fn setup_fake_delete(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_delete),
                ee::s10::f_00317e50__generated,
            );
        }
        c.cycles += 6;
        ret(c);
    }

    pub(crate) fn setup_fake_get_be(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_get_be),
                ee::s01::f_0014dc80__generated,
            );
        }
        c.g[V0][0] = sx(DATA + 0x3_0000);
        c.cycles += 5;
        ret(c);
    }

    pub(crate) fn setup_fake_get_interface(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_get_interface),
                ee::s01::f_0014dd58__generated,
            );
        }
        c.g[V0][0] = sx(DATA + 0x3_b000);
        c.cycles += 5;
        ret(c);
    }

    pub(crate) fn setup_fake_set_local(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_set_local),
                ee::s07::f_00264cf0__generated,
            );
        }
        c.g[V0][0] = sx(DATA + 0x3_9000);
        c.cycles += 7;
        ret(c);
    }

    pub(crate) fn setup_fake_set_remote(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_set_remote),
                ee::s07::f_00264d80__generated,
            );
        }
        c.g[V0][0] = sx(DATA + 0x3_9000);
        c.cycles += 7;
        ret(c);
    }

    pub(crate) fn setup_fake_flush(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_flush),
                ee::s07::f_00264b20__generated,
            );
        }
        c.cycles += 5;
        ret(c);
    }

    pub(crate) fn setup_fake_alloc_packet(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_alloc_packet),
                ee::s07::f_00264960__generated,
            );
        }
        let n = c.bus.read32(SETUP_FAKES_CTRL + 8);
        c.bus.write32(SETUP_FAKES_CTRL + 8, n + 1);
        c.g[V0][0] = sx(DATA + 0xa_0000 + (n & 3) * 0x100);
        c.cycles += 6;
        ret(c);
    }

    pub(crate) fn setup_fake_free_packet(c: &mut Cpu) {
        if c.bus.read32(SETUP_FAKES_CTRL) != SETUP_FAKES_MAGIC {
            return fall_back(
                c,
                prev_cell(setup_fake_free_packet),
                ee::s07::f_00264990__generated,
            );
        }
        c.cycles += 6;
        ret(c);
    }

    pub(crate) fn setup_fakes_install() {
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            setup_fake_alloc,
            prev_cell(setup_fake_alloc),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            setup_fake_delete,
            prev_cell(setup_fake_delete),
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            setup_fake_get_be,
            prev_cell(setup_fake_get_be),
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            setup_fake_get_interface,
            prev_cell(setup_fake_get_interface),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00264CF0),
            setup_fake_set_local,
            prev_cell(setup_fake_set_local),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00264D80),
            setup_fake_set_remote,
            prev_cell(setup_fake_set_remote),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00264B20),
            setup_fake_flush,
            prev_cell(setup_fake_flush),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00264960),
            setup_fake_alloc_packet,
            prev_cell(setup_fake_alloc_packet),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00264990),
            setup_fake_free_packet,
            prev_cell(setup_fake_free_packet),
        );
    }

    /// Scrambled machine, gated fakes, and the globals every port here
    /// touches: BELibrary dummy, world, comm channel 0 vtable, and the
    /// global message-list head chain.
    pub(crate) fn setup_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        setup_fakes_install();
        let r = crate::difftest::fakes::machine(c, seed, salt, 0);
        c.bus.write32(SETUP_FAKES_CTRL, SETUP_FAKES_MAGIC);
        c.bus.write32(SETUP_FAKES_CTRL + 4, 0);
        c.bus.write32(SETUP_FAKES_CTRL + 8, 0);
        zero_words(c, DATA + 0x3_0000, 0x100);
        zero_words(c, DATA + 0x3_1000, 0x100);
        zero_words(c, DATA + 0x3_2000, 0x300);
        zero_words(c, DATA + 0x3_3000, 0x400);
        c.bus.write32(GAME_GP.wrapping_sub(0xc8), DATA + 0x3_3000);
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x3_0000);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), DATA + 0x3_1000);
        c.bus.write32(GAME_GP.wrapping_sub(0x238), DATA + 0x3_2000);
        c.bus
            .write32(DATA + 0x3_3000 + SETUP_LIST_HEAD, DATA + 0x3_3200);
        c.bus.write32(DATA + 0x3_3200 + 4, DATA + 0x3_3300);
        // Comm channel 0 -> object -> vtable (send slot +0x44, recv +0x3c).
        c.bus.write32(DATA + 0x3_2000, DATA + 0x3_2100);
        c.bus.write32(DATA + 0x3_2100 + 8, DATA + 0x3_2200);
        c.bus.write16(DATA + 0x3_2200 + 0x38, 0);
        c.bus.write16(DATA + 0x3_2200 + 0x40, 0);
        c.bus.write32(DATA + 0x3_2200 + 0x3c, FAKE);
        c.bus.write32(DATA + 0x3_2200 + 0x44, FAKE);
        zero_words(c, SETUP_SELF, 0x200);
        r
    }

    pub(crate) fn setup_self_with_state(c: &mut Cpu, state: u32, flag124: u32) {
        c.bus.write32(SETUP_SELF + SETUP_STATE, state);
        c.bus.write32(SETUP_SELF + SETUP_HOST_FLAG, flag124);
        c.g[A0][0] = sx(SETUP_SELF);
    }

    #[test]
    fn c_setup_man_send_packet_matches() {
        check(
            ee::s07::f_00264be8__generated,
            c_setup_man_send_packet,
            200,
            &|c, seed| {
                let _r = setup_machine(c, seed, 0x264be8);
                c.pc = 0x0026_4be8;
                setup_self_with_state(c, 0, 0);
                // The send tail, `seed / 8 % 7`: in the first lap of the
                // 32-slot ring, past slot 31, and negative (-1, -33).
                c.bus.write32(
                    SETUP_SELF + SETUP_SEND_TAIL,
                    [0u32, 5, 31, 32, 45, u32::MAX, 0xffff_ffdf][(seed / 8 % 7) as usize],
                );
                let msg = DATA + 0x2000;
                for i in 0..16u32 {
                    c.bus.write32(msg + i * 4, 0x1000 + i);
                }
                if seed % 2 == 0 {
                    c.bus
                        .write32(DATA + 0x3_2200 + 0x44, RIDER_IFACE_HAS_VISITED);
                }
                c.g[A1][0] = sx(msg);
                c.g[A2][0] = sx([0u32, 4, 0x14, 0x40][(seed / 2 % 4) as usize]);
            },
        );
    }

    driven!(
        gen_buddy_man_find_roster_entry_no_case,
        ee::s07::f_002624f8__generated
    );

    driven!(
        gen_buddy_man_count_messages_from_at,
        ee::s07::f_00262950__generated
    );

    driven!(
        gen_buddy_man_remove_temp_entry_at,
        ee::s07::f_00262ec0__generated
    );

    driven!(
        hand_buddy_man_remove_temp_entry_at,
        buddy_man_remove_temp_entry_at
    );

    driven!(
        gen_buddy_man_on_challenge_received,
        ee::s07::f_00262af0__generated
    );

    driven!(
        hand_buddy_man_on_challenge_received,
        buddy_man_on_challenge_received
    );

    driven!(gen_buddy_man_add_message, ee::s06::f_00261cd0__generated);

    driven!(hand_buddy_man_add_message, buddy_man_add_message);

    /// Roster record flag bits (`record + BUDDY_ENTRY_FLAGS`).
    pub(crate) const BUDDY_FLAG_BUDDY: u32 = 4;

    pub(crate) const BUDDY_FLAG_BLOCKED: u32 = 0x200;

    pub(crate) const BUDDY_FLAG_TEMP: u32 = 0x10_0000;

    /// The lobby singleton of the BuddyMan fixtures (own name "lobby" at
    /// `+0x80`, event list head at `+0xf0`).
    pub(crate) const BUDDY_LOBBY: u32 = DATA + 0x1000;

    /// The blocks the allocator fakes hand out (eight of 0x200 bytes; the
    /// third is also what `operator new` returns).
    pub(crate) const BUDDY_HEAP: u32 = DATA + 0x8000;

    /// A vtable whose slot 8 (`{delta, fn}` at +8/+0xc) is the logging fake:
    /// the records the code destroys point at it.
    pub(crate) const BUDDY_VTABLE: u32 = DATA + 0x2f00;

    /// Roster record `i` (0x100 bytes each, the name text first).
    pub(crate) fn buddy_record(i: u32) -> u32 {
        DATA + 0x1_0000 + 0x100 * i
    }

    /// A roster entry: name text and flags word.
    pub(crate) fn buddy_ent(name: &str, flags: u32) -> (Vec<u8>, u32) {
        (name.as_bytes().to_vec(), flags)
    }

    /// `n` temporary entries `tmp0`, `tmp1`, ...
    pub(crate) fn buddy_temps(n: u32) -> Vec<(Vec<u8>, u32)> {
        (0..n)
            .map(|i| (format!("tmp{i}").into_bytes(), BUDDY_FLAG_TEMP))
            .collect()
    }

    /// The roster (`self + 0xcc`, a `Lobby_List`: count at +0x18, node array
    /// at +0x40, each node's first word the record): entry `i` becomes record
    /// `i`. An empty name leaves its node null (`BuddyMan_GetRosterEntry`
    /// returns null for it).
    pub(crate) fn buddy_roster(c: &mut Cpu, entries: &[(Vec<u8>, u32)]) {
        let list = DATA + 0x3000;
        let nodes = DATA + 0x3100;
        c.bus.write32(DATA + BUDDY_ROSTER, list);
        c.bus.write32(list + 0x40, nodes);
        c.bus.write32(list + 0x18, entries.len() as u32);
        for (i, (name, flags)) in entries.iter().enumerate() {
            let i = i as u32;
            let node = DATA + 0x3400 + 4 * i;
            c.bus.write32(nodes + 4 * i, node);
            if name.is_empty() {
                c.bus.write32(node, 0);
                continue;
            }
            put_cstr(c, buddy_record(i), name);
            c.bus.write32(buddy_record(i) + BUDDY_ENTRY_FLAGS, *flags);
            c.bus.write32(node, buddy_record(i));
        }
    }

    /// The stored messages (`self + 0xac..0xb0`, room for `cap`): one record
    /// per sender (name pointer first, [`BUDDY_VTABLE`] at +0xc); an empty
    /// sender leaves its slot null.
    pub(crate) fn buddy_messages(c: &mut Cpu, senders: &[&str], cap: u32) {
        let vec = DATA + 0x2000;
        c.bus.write32(DATA + BUDDY_MESSAGES_BEGIN, vec);
        c.bus
            .write32(DATA + BUDDY_MESSAGES_END, vec + 4 * senders.len() as u32);
        c.bus.write32(DATA + BUDDY_MESSAGES_CAP, vec + 4 * cap);
        for (i, name) in senders.iter().enumerate() {
            let i = i as u32;
            if name.is_empty() {
                c.bus.write32(vec + 4 * i, 0);
                continue;
            }
            let msg = DATA + 0x2200 + 0x40 * i;
            let text = DATA + 0x2600 + 0x20 * i;
            put_cstr(c, text, name.as_bytes());
            c.bus.write32(vec + 4 * i, msg);
            c.bus.write32(msg, text);
            c.bus.write32(msg + 0xc, BUDDY_VTABLE);
        }
    }

    /// The pending challenges (`self + 0xbc..0xc0`, room for `cap`): one
    /// 0x40-byte record per name (name pointer first, [`BUDDY_VTABLE`] at
    /// +0x3c).
    pub(crate) fn buddy_challengers(c: &mut Cpu, names: &[&str], cap: u32) {
        let vec = DATA + 0x2800;
        c.bus.write32(DATA + BUDDY_CHALLENGERS_BEGIN, vec);
        c.bus
            .write32(DATA + BUDDY_CHALLENGERS_END, vec + 4 * names.len() as u32);
        c.bus.write32(DATA + BUDDY_CHALLENGERS_CAP, vec + 4 * cap);
        for (i, name) in names.iter().enumerate() {
            let i = i as u32;
            let rec = DATA + 0x2900 + 0x40 * i;
            let text = DATA + 0x2c00 + 0x20 * i;
            put_cstr(c, text, name.as_bytes());
            c.bus.write32(vec + 4 * i, rec);
            c.bus.write32(rec, text);
            c.bus.write32(rec + 0x3c, BUDDY_VTABLE);
        }
    }

    /// The BuddyMan at DATA for the tests below, entered at `entry`, on the
    /// game image (the ctype table behind `strcasecmp`, the tag key strings):
    /// roster alice (buddy) and BOB (temporary); messages from alice, carol,
    /// alice (vector full); one challenge from alice (full); own name "me";
    /// `SECS` = `seed % 7`; a session without a roster hash; the lobby; the
    /// memory fakes; `*err` and the stack below the frame pre-filled.
    pub(crate) fn buddy_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = machine(c, seed, entry as u64, 0);
        elf_image(c);
        c.pc = entry;
        mem_fakes_hook_with_new();
        c.bus.write32(MEM_FAKES_CTRL, MEM_FAKES_MAGIC);
        // Allocations take blocks 3, 4, ...; block 2 is `operator new`'s.
        c.bus.write32(MEM_FAKES_CTRL + 4, 3);
        for k in 0..8u32 {
            let blk = BUDDY_HEAP + 0x200 * k;
            c.bus.write32(MEM_FAKES_CTRL + 0x10 + 4 * k, blk);
            fill(c, &mut r, blk, 0x80);
        }
        c.bus.write16(BUDDY_VTABLE + 8, 0);
        c.bus.write32(BUDDY_VTABLE + 0xc, FAKE);
        buddy_roster(
            c,
            &[
                buddy_ent("alice", BUDDY_FLAG_BUDDY),
                buddy_ent("BOB", BUDDY_FLAG_TEMP),
            ],
        );
        buddy_messages(c, &["alice", "carol", "alice"], 3);
        buddy_challengers(c, &["alice"], 1);
        put_cstr(c, DATA + 0x3600, b"me");
        c.bus.write32(DATA + BUDDY_NAME_PTR, DATA + 0x3600);
        c.bus.write32(DATA + BUDDY_SEND_SECS, seed % 7);
        c.bus.write32(DATA + BUDDY_SESSION, DATA + 0x4000);
        c.bus
            .write32(GAME_GP.wrapping_add(LOBBY_INSTANCE_GP as u32), BUDDY_LOBBY);
        c.bus.write32(BUDDY_LOBBY + LOBBY_MSG_LIST, DATA + 0x1200);
        c.bus.write32(DATA + 0x1200 + 4, DATA + 0x1300);
        put_cstr(c, DATA + 0x1100, b"lobby");
        c.bus.write32(BUDDY_LOBBY + 0x80, DATA + 0x1100);
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x6000);
        c.bus.write32(DATA + 0x900, 0x5555_5555);
        fill(c, &mut r, crate::difftest::SP - 0x1100, 0x400);
        c.g[A0][0] = DATA as u64;
        r
    }

    thread_local! {
        static BUDDY_CHECKS: std::cell::RefCell<Vec<(u32, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn buddy_log_check(c: &mut Cpu) -> bool {
        BUDDY_CHECKS.with(|v| v.borrow_mut().push((c.pc, c.cycles)));
        false
    }

    /// The cycle count at the `n`-th (mod the number seen) event check at
    /// `head` when `generated` runs after `setup` with every check logged and
    /// none delivering. With `next_event` set to it, that check is the first
    /// one due: earlier checks (in the function or its callees) run at fewer
    /// cycles.
    pub(crate) fn buddy_check_at(
        generated: GuestFn,
        setup: &dyn Fn(&mut Cpu),
        head: u32,
        n: u32,
    ) -> u64 {
        let mut c = crate::difftest::fresh();
        setup(&mut *c);
        c.next_event = 0;
        c.hooks.event = buddy_log_check;
        BUDDY_CHECKS.with(|v| v.borrow_mut().clear());
        crate::difftest::run_generated(&mut *c, generated);
        let at: Vec<u64> = BUDDY_CHECKS.with(|v| {
            v.borrow()
                .iter()
                .filter(|k| k.0 == head)
                .map(|k| k.1)
                .collect()
        });
        assert!(!at.is_empty(), "head {head:#x} never checked");
        at[n as usize % at.len()]
    }

    /// `schedule`, then (event seeds) the event due exactly at check `n` of
    /// `head` instead of after `k < 48` cycles.
    pub(crate) fn buddy_schedule_at(
        c: &mut Cpu,
        generated: GuestFn,
        base: &dyn Fn(&mut Cpu) -> Events,
        head: u32,
        n: u32,
    ) -> Events {
        let mode = base(c);
        if mode != Events::Off {
            c.next_event = buddy_check_at(
                generated,
                &|p| {
                    base(p);
                },
                head,
                n,
            );
        }
        mode
    }

    /// Straight-line: the five tags (keys from the game image) and the send;
    /// `seed % 2` picks plain text or text the escaping setter rewrites.
    #[test]
    fn buddy_man_send_message_matches() {
        const PATHS: &[u64] = &[4004, 4246];
        let setup = |c: &mut Cpu, seed: u32| {
            buddy_fixture(c, seed, 0x0026_2690);
            put_cstr(c, DATA + 0x910, b"alice");
            let text: &str = if seed % 2 == 0 {
                "hello there"
            } else {
                "50% \"off\""
            };
            put_cstr(c, DATA + 0x920, text.as_bytes());
            c.g[A1][0] = (DATA + 0x910) as u64;
            c.g[A2][0] = (DATA + 0x920) as u64;
        };
        let generated = ee::s07::f_00262690__generated;
        check_paths(generated, buddy_man_send_message, 30, PATHS, &setup);
    }

    /// `seed % 2`: no session / session; `seed / 2 % 2`, `seed / 4 % 2`,
    /// `seed / 8 % 2`: `sz1`, `sz2`, `sz3` null or set (each set string is
    /// sent only when the ones before it are); `seed / 16 % 4`: the state.
    #[test]
    fn buddy_man_set_presence_matches() {
        const PATHS: &[u64] = &[25, 3041, 3690, 4569, 5473];
        let setup = |c: &mut Cpu, seed: u32| {
            buddy_fixture(c, seed, 0x0026_2768);
            if seed % 2 == 0 {
                c.bus.write32(DATA + BUDDY_SESSION, 0);
            }
            put_cstr(c, DATA + 0x910, b"away");
            put_cstr(c, DATA + 0x920, b"in game");
            put_cstr(c, DATA + 0x930, b"peak");
            let opt = |set: bool, at: u32| if set { at as u64 } else { 0 };
            c.g[A1][0] = (seed / 16 % 4) as u64;
            c.g[A2][0] = (seed % 9) as u64;
            c.g[A3][0] = opt(seed / 2 % 2 == 1, DATA + 0x910);
            c.g[T0][0] = opt(seed / 4 % 2 == 1, DATA + 0x920);
            c.g[T1][0] = opt(seed / 8 % 2 == 1, DATA + 0x930);
        };
        let generated = ee::s07::f_00262768__generated;
        check_paths(generated, buddy_man_set_presence, 64, PATHS, &setup);
    }

    /// A roster at both limits: 40 permanent entries and 10 temporary ones.
    pub(crate) fn buddy_full_roster(c: &mut Cpu) {
        let mut entries: Vec<(Vec<u8>, u32)> = (0..40)
            .map(|i| (format!("pal{i}").into_bytes(), BUDDY_FLAG_BUDDY))
            .collect();
        entries.extend(buddy_temps(10));
        buddy_roster(c, &entries);
    }

    /// `seed % 2`: `name` is the lobby's own name ("LOBBY": err 3) or "zoe";
    /// `seed / 2 % 5`: kind -1, 0, 1, 2, 3; `seed / 10 % 3`: `other` null, a
    /// permanent record, a temporary record; `seed / 30 % 2`: the fixture's
    /// roster or one at both limits.
    #[test]
    fn buddy_man_add_roster_entry_matches() {
        const PATHS: &[u64] = &[207, 549, 749, 744, 751, 4113, 4108, 4115, 4543, 4538, 4547];
        let setup = |c: &mut Cpu, seed: u32| {
            buddy_fixture(c, seed, 0x0026_20d8);
            if seed / 30 % 2 == 1 {
                buddy_full_roster(c);
            }
            let name: &str = if seed % 2 == 0 { "LOBBY" } else { "zoe" };
            put_cstr(c, DATA + 0x910, name.as_bytes());
            put_cstr(c, DATA + 0x5800, b"perm");
            c.bus
                .write32(DATA + 0x5800 + BUDDY_ENTRY_FLAGS, BUDDY_FLAG_BUDDY);
            put_cstr(c, DATA + 0x5900, b"temp");
            c.bus
                .write32(DATA + 0x5900 + BUDDY_ENTRY_FLAGS, BUDDY_FLAG_TEMP);
            c.g[A1][0] = (DATA + 0x910) as u64;
            c.g[A2][0] = ((seed / 2 % 5) as i64 - 1) as u64;
            c.g[A3][0] = (DATA + 0x900) as u64;
            c.g[T0][0] = match seed / 10 % 3 {
                0 => 0,
                1 => (DATA + 0x5800) as u64,
                _ => (DATA + 0x5900) as u64,
            };
        };
        let generated = ee::s07::f_002620d8__generated;
        check_paths(generated, buddy_man_add_roster_entry, 60, PATHS, &setup);
    }

    /// `seed % 2`: entry 0 (alice, permanent: nothing to do) or 1 (BOB,
    /// temporary); `seed / 2 % 4`: one message from BOB / two without BOB /
    /// three with BOB / four ("bob", alice, empty, BOB); `seed / 6 % 3`:
    /// challenges none from BOB / BOB's last / BOB's first of two (the vector
    /// is closed up).
    #[test]
    fn buddy_man_remove_temp_entry_at_matches() {
        const PATHS: &[u64] = &[69, 626, 1054, 1236, 2870, 3298, 3480, 2654, 3082, 3264];
        let setup = |c: &mut Cpu, seed: u32| {
            buddy_fixture(c, seed, 0x0026_2ec0);
            match seed / 2 % 4 {
                0 => buddy_messages(c, &["BOB"], 1),
                1 => buddy_messages(c, &["alice", "carol"], 2),
                2 => buddy_messages(c, &["alice", "BOB", "carol"], 3),
                _ => buddy_messages(c, &["bob", "alice", "", "BOB"], 4),
            }
            match seed / 6 % 3 {
                0 => buddy_challengers(c, &["alice"], 1),
                1 => buddy_challengers(c, &["alice", "BOB"], 2),
                _ => buddy_challengers(c, &["BOB", "alice"], 2),
            }
            c.g[A1][0] = (seed % 2) as u64;
        };
        let generated = ee::s07::f_00262ec0__generated;
        check_paths(generated, buddy_man_remove_temp_entry_at, 36, PATHS, &setup);
    }

    /// BOB with messages bob/alice/BOB: two checks at the delete loop's head
    /// 0x262f50; `seed / 3 % 2` picks the one the event is due at.
    #[test]
    fn buddy_man_remove_temp_entry_at_events() {
        let generated = ee::s07::f_00262ec0__generated;
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let base = |c: &mut Cpu| -> Events {
                let mut r = buddy_fixture(c, seed, 0x0026_2ec0);
                buddy_messages(c, &["bob", "alice", "BOB"], 3);
                buddy_challengers(c, &["BOB", "alice"], 2);
                c.g[A1][0] = 1;
                schedule(c, &mut r, seed, 0x0026_2ec0)
            };
            buddy_schedule_at(c, generated, &base, 0x0026_2f50, seed / 3 % 2)
        };
        check_events(
            gen_buddy_man_remove_temp_entry_at,
            hand_buddy_man_remove_temp_entry_at,
            30,
            &setup,
        );
        own_check_delivers(
            "buddy_man_remove_temp_entry_at_events",
            gen_buddy_man_remove_temp_entry_at,
            hand_buddy_man_remove_temp_entry_at,
            30,
            &setup,
        );
    }

    /// The challenge arguments after `name`: six register words and seven
    /// stack slots (the third a string).
    pub(crate) fn buddy_challenge_args(c: &mut Cpu, seed: u32) {
        put_cstr(c, DATA + 0x920, b"race me");
        for (i, reg) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = (0x1100 + 0x10 * i as u32 + seed) as u64;
        }
        let sp = crate::difftest::SP;
        for k in 0..7u32 {
            let v = if k == 2 {
                DATA + 0x920
            } else {
                0x2200 + k + seed
            };
            c.bus.write32(sp + 8 * k, v);
        }
    }

    /// The roster of the temporary-list cases: 0 alice (buddy), carol
    /// (blocked), tmp0; 1 the same with tmp0-tmp9 (full; two entries before
    /// the first temporary one); 2 tmp0-tmp9 first, then alice and carol.
    pub(crate) fn buddy_temp_roster(c: &mut Cpu, class: u32) {
        let alice = buddy_ent("alice", BUDDY_FLAG_BUDDY);
        let carol = buddy_ent("carol", BUDDY_FLAG_BLOCKED);
        let entries: Vec<(Vec<u8>, u32)> = match class {
            0 => vec![alice, carol, buddy_ent("tmp0", BUDDY_FLAG_TEMP)],
            1 => [vec![alice, carol], buddy_temps(10)].concat(),
            _ => [buddy_temps(10), vec![alice, carol]].concat(),
        };
        buddy_roster(c, &entries);
    }

    /// `seed % 4`: `name` "LOBBY" (the lobby's own name), "alice" (buddy),
    /// "carol" (blocked), "dave" (not on the roster); `seed / 4 % 3`:
    /// pending challenges from `name` none / one / two (after one from zed);
    /// `seed / 12 % 3`: the roster ([`buddy_temp_roster`]); `seed / 36 % 2`:
    /// challenger vector exactly full or with room.
    #[test]
    fn buddy_man_on_challenge_received_matches() {
        const PATHS: &[u64] = &[
            210, 694, 1109, 1249, 2064, 2204, 5121, 5279, 5419, 4093, 7126, 8200,
        ];
        let setup = |c: &mut Cpu, seed: u32| {
            buddy_fixture(c, seed, 0x0026_2af0);
            let name: &str = match seed % 4 {
                0 => "LOBBY",
                1 => "alice",
                2 => "carol",
                _ => "dave",
            };
            let pending = seed / 4 % 3;
            let mut chals: Vec<&str> = vec!["zed"];
            chals.extend((0..pending).map(|_| name));
            let cap = if seed / 36 % 2 == 0 {
                chals.len() as u32
            } else {
                6
            };
            buddy_challengers(c, &chals, cap);
            buddy_temp_roster(c, seed / 12 % 3);
            put_cstr(c, DATA + 0x910, name.as_bytes());
            c.g[A1][0] = (DATA + 0x910) as u64;
            buddy_challenge_args(c, seed);
        };
        let generated = ee::s07::f_00262af0__generated;
        check_paths(
            generated,
            buddy_man_on_challenge_received,
            72,
            PATHS,
            &setup,
        );
    }

    /// "dave" with two pending challenges and the full roster (two entries
    /// before the first temporary one): two checks at 0x262b58 (challenge
    /// drain) and two at 0x262bb8 (temporary scan); `seed / 3 % 2` picks the
    /// head and `seed / 6 % 2` the check the event is due at.
    #[test]
    fn buddy_man_on_challenge_received_events() {
        let generated = ee::s07::f_00262af0__generated;
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let base = |c: &mut Cpu| -> Events {
                let mut r = buddy_fixture(c, seed, 0x0026_2af0);
                buddy_challengers(c, &["dave", "dave", "zed"], 3);
                buddy_temp_roster(c, 1);
                put_cstr(c, DATA + 0x910, b"dave");
                c.g[A1][0] = (DATA + 0x910) as u64;
                buddy_challenge_args(c, seed);
                schedule(c, &mut r, seed, 0x0026_2af0)
            };
            let head = [0x0026_2b58, 0x0026_2bb8][(seed / 3 % 2) as usize];
            buddy_schedule_at(c, generated, &base, head, seed / 6 % 2)
        };
        check_events(
            gen_buddy_man_on_challenge_received,
            hand_buddy_man_on_challenge_received,
            60,
            &setup,
        );
        own_check_delivers(
            "buddy_man_on_challenge_received_events",
            gen_buddy_man_on_challenge_received,
            hand_buddy_man_on_challenge_received,
            60,
            &setup,
        );
    }

    /// `seed % 4`: sender "alice" (buddy), "carol" (blocked), "tmp0"
    /// (temporary), "dave" (not on the roster); `seed / 4 % 3`: the roster
    /// ([`buddy_temp_roster`]); `seed / 12 % 2`: message vector full or with
    /// room.
    #[test]
    fn buddy_man_add_message_matches() {
        const PATHS: &[u64] = &[825, 1020, 1230, 1805, 2567, 2762, 7351, 7509, 7704];
        let setup = |c: &mut Cpu, seed: u32| {
            buddy_fixture(c, seed, 0x0026_1cd0);
            let name: &str = match seed % 4 {
                0 => "alice",
                1 => "carol",
                2 => "tmp0",
                _ => "dave",
            };
            buddy_temp_roster(c, seed / 4 % 3);
            let cap = if seed / 12 % 2 == 0 { 3 } else { 5 };
            buddy_messages(c, &["alice", "carol", "alice"], cap);
            put_cstr(c, DATA + 0x910, name.as_bytes());
            put_cstr(c, DATA + 0x920, b"hello");
            put_cstr(c, DATA + 0x930, b"today");
            c.g[A1][0] = (DATA + 0x910) as u64;
            c.g[A2][0] = (DATA + 0x920) as u64;
            c.g[A3][0] = (DATA + 0x930) as u64;
        };
        let generated = ee::s06::f_00261cd0__generated;
        check_paths(generated, buddy_man_add_message, 48, PATHS, &setup);
    }

    /// "dave" against the full roster (two entries before the first temporary
    /// one): two checks at the scan head 0x261d80; `seed / 3 % 2` picks the
    /// one the event is due at.
    #[test]
    fn buddy_man_add_message_events() {
        let generated = ee::s06::f_00261cd0__generated;
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let base = |c: &mut Cpu| -> Events {
                let mut r = buddy_fixture(c, seed, 0x0026_1cd0);
                buddy_temp_roster(c, 1);
                put_cstr(c, DATA + 0x910, b"dave");
                put_cstr(c, DATA + 0x920, b"hello");
                put_cstr(c, DATA + 0x930, b"today");
                c.g[A1][0] = (DATA + 0x910) as u64;
                c.g[A2][0] = (DATA + 0x920) as u64;
                c.g[A3][0] = (DATA + 0x930) as u64;
                schedule(c, &mut r, seed, 0x0026_1cd0)
            };
            buddy_schedule_at(c, generated, &base, 0x0026_1d80, seed / 3 % 2)
        };
        check_events(
            gen_buddy_man_add_message,
            hand_buddy_man_add_message,
            30,
            &setup,
        );
        own_check_delivers(
            "buddy_man_add_message_events",
            gen_buddy_man_add_message,
            hand_buddy_man_add_message,
            30,
            &setup,
        );
    }

    driven!(
        gen_buddy_man_on_message_received,
        ee::s06::f_00261a28__generated
    );

    driven!(
        hand_buddy_man_on_message_received,
        buddy_man_on_message_received
    );

    driven!(
        gen_buddy_man_add_message_senders_to_roster,
        ee::s06::f_002610d0__generated
    );

    pub(crate) const LOBBY: u32 = DATA + 0x1000;

    pub(crate) const HEAD: u32 = DATA + 0x1800;

    /// The buddy or lobby manager the port under test runs on (`a0`).
    pub(crate) const MAN: u32 = DATA + 0x2000;

    pub(crate) const MSG: u32 = DATA + 0x2800;

    pub(crate) const STR: u32 = DATA + 0x3000;

    /// The tag text a message's msg+0xC points at.
    pub(crate) const TAGS: u32 = DATA + 0x4000;

    /// Common machine state: game `gp`, BELibrary dummy at `gp-0x1f04`,
    /// world dummy at `gp-0x848`, lobby instance at `gp-0xc8` with a
    /// self-linked message-list head at +0xF0, and the pool/DLHeap
    /// allocator the event posters allocate from. With `image`, the game's
    /// loaded image goes in first (tag keys, default strings and the
    /// `TagFieldFind` case-fold table), for fixtures that parse tag text.
    pub(crate) fn buddy_lobby_base(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        entry: u32,
        image: bool,
    ) -> Rng {
        let mut r = Rng(salt ^ seed as u64);
        scramble(c, &mut r);
        if image {
            elf_image(c);
        }
        c.g[GP][0] = GAME_GP as u64;
        c.pc = entry;
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x9000);
        c.bus.write32(GAME_GP - 0x848, DATA + 0x9800);
        c.bus.write32(DATA + 0x9800 + 0x78, DATA + 0xa000);
        c.bus.write32(GAME_GP - 0xc8, LOBBY);
        c.bus.write32(LOBBY + 0xf0, HEAD);
        c.bus.write32(HEAD, HEAD);
        c.bus.write32(HEAD + 4, HEAD);
        c.bus.write32(LOBBY + 0xec, HEAD);
        allocator(c);
        c.g[GP][0] = GAME_GP as u64;
        c.pc = entry;
        c.g[RA][0] = crate::difftest::RA as u64;
        r
    }

    // ---- gated buddy-manager fakes (gate: BUDDY_FAKES_CTRL) ----

    /// Gate and answer cells of the buddy-manager fakes below.
    pub(crate) const BUDDY_FAKES_CTRL: u32 = DATA + 0xf_e000;

    pub(crate) const BUDDY_FAKES_MAGIC: u32 = 0x6275_6479;

    /// What `BuddyMan_IsBlocked` answers.
    pub(crate) const BUDDY_FAKE_BLOCKED: u32 = BUDDY_FAKES_CTRL + 4;

    /// What `BuddyMan_CountMessagesFrom` answers.
    pub(crate) const BUDDY_FAKE_COUNT: u32 = BUDDY_FAKES_CTRL + 8;

    /// `BuddyMan_FindRosterEntry`: bit `n` set, the `n`th lookup finds the
    /// name (returns `n`); clear, it does not (-1).
    pub(crate) const BUDDY_FAKE_FOUND: u32 = BUDDY_FAKES_CTRL + 0xc;

    pub(crate) const BUDDY_FAKE_LOOKUPS: u32 = BUDDY_FAKES_CTRL + 0x10;

    /// Non-zero: `BuddyMan_AddMessage` runs for real; zero: it stores nothing.
    pub(crate) const BUDDY_FAKE_ADD_REAL: u32 = BUDDY_FAKES_CTRL + 0x14;

    /// `BUDDY_DROP_MAGIC`: `BuddyMan_Reconnect` tears the manager down
    /// (gp+0x238 cleared, as `BuddyMan_Destroy` leaves it); otherwise it
    /// runs for real.
    pub(crate) const BUDDY_FAKE_DROP: u32 = BUDDY_FAKES_CTRL + 0x18;

    pub(crate) const BUDDY_DROP_MAGIC: u32 = 0x6472_6f70;

    fn buddy_fakes_gated(c: &mut Cpu) -> bool {
        c.bus.read32(BUDDY_FAKES_CTRL) == BUDDY_FAKES_MAGIC
    }

    fn buddy_fake_reconnect(c: &mut Cpu) {
        if !buddy_fakes_gated(c) || c.bus.read32(BUDDY_FAKE_DROP) != BUDDY_DROP_MAGIC {
            let prev = prev_cell(buddy_fake_reconnect);
            return fall_back(c, prev, ee::s06::f_002613c8__generated);
        }
        c.cycles += 11;
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp.wrapping_add(BUDDY_MAN_GP as u32), 0);
        ret(c);
    }

    fn buddy_fake_is_blocked(c: &mut Cpu) {
        if !buddy_fakes_gated(c) {
            let prev = prev_cell(buddy_fake_is_blocked);
            return fall_back(c, prev, ee::s07::f_002623b0__generated);
        }
        c.cycles += 3;
        c.g[V0][0] = c.bus.read32(BUDDY_FAKE_BLOCKED) as u64;
        ret(c);
    }

    fn buddy_fake_count_messages_from(c: &mut Cpu) {
        if !buddy_fakes_gated(c) {
            let prev = prev_cell(buddy_fake_count_messages_from);
            return fall_back(c, prev, ee::s07::f_00262a08__generated);
        }
        c.cycles += 4;
        c.g[V0][0] = sx(c.bus.read32(BUDDY_FAKE_COUNT));
        ret(c);
    }

    fn buddy_fake_find_roster_entry(c: &mut Cpu) {
        if !buddy_fakes_gated(c) {
            let prev = prev_cell(buddy_fake_find_roster_entry);
            return fall_back(c, prev, ee::s07::f_00262468__generated);
        }
        let n = c.bus.read32(BUDDY_FAKE_LOOKUPS);
        c.bus.write32(BUDDY_FAKE_LOOKUPS, n + 1);
        let found = n < 32 && c.bus.read32(BUDDY_FAKE_FOUND) >> n & 1 != 0;
        c.cycles += 5;
        c.g[V0][0] = if found { n as u64 } else { sx(0xffff_ffff) };
        ret(c);
    }

    fn buddy_fake_delete_message_at(c: &mut Cpu) {
        if !buddy_fakes_gated(c) {
            let prev = prev_cell(buddy_fake_delete_message_at);
            return fall_back(c, prev, ee::s07::f_002635a8__generated);
        }
        c.cycles += 6;
        ret(c);
    }

    fn buddy_fake_add_message(c: &mut Cpu) {
        if !buddy_fakes_gated(c) || c.bus.read32(BUDDY_FAKE_ADD_REAL) != 0 {
            let prev = prev_cell(buddy_fake_add_message);
            return fall_back(c, prev, ee::s06::f_00261cd0__generated);
        }
        c.cycles += 7;
        ret(c);
    }

    fn buddy_fake_set_presence(c: &mut Cpu) {
        if !buddy_fakes_gated(c) {
            let prev = prev_cell(buddy_fake_set_presence);
            return fall_back(c, prev, ee::s07::f_00262768__generated);
        }
        c.cycles += 8;
        ret(c);
    }

    fn lobby_fake_send_lock_chal(c: &mut Cpu) {
        if !buddy_fakes_gated(c) {
            let prev = prev_cell(lobby_fake_send_lock_chal);
            return fall_back(c, prev, ee::s06::f_0025fc70__generated);
        }
        c.cycles += 9;
        ret(c);
    }

    /// `BELibrary_GetInterface`: the interface table is empty in test RAM
    /// (the real body calls through a null pointer).
    fn lobby_fake_get_interface(c: &mut Cpu) {
        if !buddy_fakes_gated(c) {
            let prev = prev_cell(lobby_fake_get_interface);
            return fall_back(c, prev, ee::s01::f_0014dd58__generated);
        }
        c.cycles += 10;
        c.g[V0][0] = sx(DATA + 0x9400);
        ret(c);
    }

    /// Hook the fakes above (once per process) and open their gate in `c`.
    pub(crate) fn buddy_fakes_on(c: &mut Cpu) {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 9] = [
            (
                addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
                lobby_fake_get_interface,
            ),
            (
                addr_of_mut!(ee::s07::OVERRIDE_002623B0),
                buddy_fake_is_blocked,
            ),
            (
                addr_of_mut!(ee::s07::OVERRIDE_00262A08),
                buddy_fake_count_messages_from,
            ),
            (
                addr_of_mut!(ee::s07::OVERRIDE_00262468),
                buddy_fake_find_roster_entry,
            ),
            (
                addr_of_mut!(ee::s07::OVERRIDE_002635A8),
                buddy_fake_delete_message_at,
            ),
            (
                addr_of_mut!(ee::s06::OVERRIDE_00261CD0),
                buddy_fake_add_message,
            ),
            (
                addr_of_mut!(ee::s07::OVERRIDE_00262768),
                buddy_fake_set_presence,
            ),
            (
                addr_of_mut!(ee::s06::OVERRIDE_0025FC70),
                lobby_fake_send_lock_chal,
            ),
            (
                addr_of_mut!(ee::s06::OVERRIDE_002613C8),
                buddy_fake_reconnect,
            ),
        ];
        for (slot, fake) in slots {
            hook(slot, fake, prev_cell(fake));
        }
        c.bus.write32(BUDDY_FAKES_CTRL, BUDDY_FAKES_MAGIC);
    }

    // ---- BuddyMan_OnMessageReceived ----

    /// `BuddyMan_OnMessageReceived` fixture: a message from `pal` (real tag
    /// text, parsed on the game image), the blocked and per-sender count
    /// answers faked, `BuddyMan_AddMessage` real or storing nothing, and the
    /// stored messages at MAN+0xAC: `layout` entries, `None` a null entry,
    /// `Some(name)` a message from `name`; the words past the end are
    /// pre-filled.
    pub(crate) fn on_message_received_setup(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        blocked: bool,
        count: u32,
        add_real: bool,
        layout: &[Option<&[u8]>],
    ) -> Rng {
        let r = buddy_lobby_base(c, seed, salt, 0x0026_1a28, true);
        buddy_fakes_on(c);
        c.g[A0][0] = MAN as u64;
        c.g[A1][0] = MSG as u64;
        c.bus.write32(MSG + 0xc, TAGS);
        put_str(c, TAGS, b"TYPE=1\nUSER=pal\nSUBJ=hi\nBODY=there\n");
        c.bus.write32(BUDDY_FAKE_BLOCKED, blocked as u32);
        c.bus.write32(BUDDY_FAKE_COUNT, count);
        c.bus.write32(BUDDY_FAKE_ADD_REAL, add_real as u32);
        let begin = DATA + 0x5000;
        for i in 0..32u32 {
            c.bus.write32(begin + 4 * i, 0xdd00_0000 | i);
        }
        for (i, e) in layout.iter().enumerate() {
            let i = i as u32;
            let entry = DATA + 0x6000 + 0x40 * i;
            let name = STR + 0x40 * i;
            match e {
                None => c.bus.write32(begin + 4 * i, 0),
                Some(text) => {
                    c.bus.write32(begin + 4 * i, entry);
                    c.bus.write32(entry, name);
                    put_str(c, name, text);
                }
            }
        }
        c.bus.write32(MAN + BUDDY_MESSAGES_BEGIN, begin);
        c.bus
            .write32(MAN + BUDDY_MESSAGES_END, begin + 4 * layout.len() as u32);
        r
    }

    /// The stored-message layouts of the `_matches` fixture: empty; two
    /// other senders and a null entry last (the scan ends without a match);
    /// null, other, `pal`, other (null entry, miss, match at index 2); `pal`
    /// (match at 0).
    pub(crate) const ON_MESSAGE_RECEIVED_LAYOUTS: [&[Option<&[u8]>]; 4] = [
        &[],
        &[Some(b"zed"), Some(b"amy"), None],
        &[None, Some(b"zed"), Some(b"pal"), Some(b"amy")],
        &[Some(b"pal")],
    ];

    /// Blocked `seed % 6 == 0`; count 12/31/45 by `seed / 6 % 3`; layout
    /// `seed / 18 % 4`; `BuddyMan_AddMessage` real by `seed / 72 % 2`.
    pub(crate) fn on_message_received_fixture(c: &mut Cpu, seed: u32) {
        let _r = on_message_received_setup(
            c,
            seed,
            0x261a_2800,
            seed % 6 == 0,
            [12, 31, 45][(seed / 6 % 3) as usize],
            seed / 72 % 2 == 1,
            ON_MESSAGE_RECEIVED_LAYOUTS[(seed / 18 % 4) as usize],
        );
    }

    #[test]
    fn buddy_man_on_message_received_matches() {
        check_paths(
            ee::s06::f_00261a28__generated,
            buddy_man_on_message_received,
            144,
            &[
                547, 5549, 7820, 5555, 5711, 5715, 5628, 7897, 8050, 7986, 7899,
            ],
            &on_message_received_fixture,
        );
    }

    /// Ten other senders, then `pal`: a long trim scan, so an event falls
    /// due in it (the scan's own check at 0x261BD0 delivers it).
    pub(crate) const ON_MESSAGE_RECEIVED_SCAN: [Option<&[u8]>; 12] = [
        Some(b"zed"),
        Some(b"amy"),
        Some(b"zed"),
        Some(b"amy"),
        Some(b"zed"),
        Some(b"amy"),
        Some(b"zed"),
        Some(b"amy"),
        Some(b"zed"),
        Some(b"amy"),
        Some(b"pal"),
        Some(b"zed"),
    ];

    /// The event falls due `ON_MESSAGE_RECEIVED_DUE + k * 50` cycles after
    /// entry, `k = seed / 3 % 12`: inside the trim scan, which starts about
    /// 5,200 cycles in (tag parsing and the date `sprintf` come first) and
    /// takes 66 cycles per other sender.
    pub(crate) const ON_MESSAGE_RECEIVED_DUE: u64 = 5260;

    #[test]
    fn buddy_man_on_message_received_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = on_message_received_setup(
                c,
                seed,
                0x261a_2900,
                false,
                45,
                false,
                &ON_MESSAGE_RECEIVED_SCAN,
            );
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let mut mode = schedule(c, &mut r, seed, 0x0026_1a28);
            c.g[A0][0] = a0;
            c.g[A1][0] = a1;
            // The scan is a structured loop (its check never unwinds), and an
            // unwind inside the tag-parsing callees could not be re-entered
            // here: the VBlank seeds deliver without one.
            if mode == Events::Unwind {
                ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                    .sched
                    .next_vblank = 1 << 40;
                mode = Events::Deliver;
            }
            if mode != Events::Off {
                let k = (seed / 3 % 12) as u64;
                c.next_event = c.cycles + ON_MESSAGE_RECEIVED_DUE + k * 50;
            }
            mode
        };
        check_events(
            gen_buddy_man_on_message_received,
            hand_buddy_man_on_message_received,
            72,
            &setup,
        );
        // The scan's own check is the one that reschedules the event (it falls
        // due inside the scan).
        own_check_delivers(
            "buddy_man_on_message_received_events",
            gen_buddy_man_on_message_received,
            hand_buddy_man_on_message_received,
            72,
            &setup,
        );
    }

    // ---- roster replies and events ----

    // ---- connection ----

    /// `BuddyMan_Connect` fixture: no buddy API yet at +0xC8 (it is created)
    /// when `seed % 13 == 0`, else an existing one.
    pub(crate) fn connect_fixture(c: &mut Cpu, seed: u32) {
        let _r = buddy_lobby_base(c, seed, 0x2612_4800, 0x0026_1248, false);
        c.g[A0][0] = MAN as u64;
        put_str(c, STR, b"name\0");
        put_str(c, STR + 0x100, b"a3\0");
        put_str(c, STR + 0x200, b"a4\0");
        put_str(c, STR + 0x300, b"a5\0");
        c.g[A1][0] = STR as u64;
        c.g[A2][0] = (seed % 13) as u64;
        c.g[A3][0] = (STR + 0x100) as u64;
        c.g[T0][0] = (STR + 0x200) as u64;
        c.g[T1][0] = (STR + 0x300) as u64;
        let api = if seed % 13 == 0 { 0 } else { DATA + 0x7000 };
        c.bus.write32(MAN + 0xc8, api);
        c.bus.write32(GAME_GP + 0xda0, DATA + 0x7400);
    }

    #[test]
    fn buddy_man_connect_matches() {
        check_paths(
            ee::s06::f_00261248__generated,
            buddy_man_connect,
            130,
            &[5346, 13083],
            &connect_fixture,
        );
    }

    // ---- BuddyMan_AddMessageSendersToRoster ----

    // ---- lobby replies ----

    /// `LobbyMan_OnChalReply` fixture: the reply's `MODE` tag `chal`,
    /// `idle`, `play` or `none` by `seed % 4` (real tag text, parsed on the
    /// game image), error code 0 or 5 by `seed / 4 % 2`, state 0x15 or 3 by
    /// `seed / 8 % 2`; `LobbyMan_SendLockChal` is faked.
    pub(crate) fn on_chal_reply_fixture(c: &mut Cpu, seed: u32) {
        let _r = buddy_lobby_base(c, seed, 0x25f8_a000, 0x0025_f8a0, true);
        buddy_fakes_on(c);
        c.g[A0][0] = MAN as u64;
        c.g[A1][0] = MSG as u64;
        c.bus.write32(MSG + 0xc, TAGS);
        let mode: &[u8] = [b"chal", b"idle", b"play", b"none"][(seed % 4) as usize];
        put_str(c, TAGS, &[&b"MODE="[..], mode, &b"\n"[..]].concat());
        c.bus
            .write32(MSG + 8, if seed / 4 % 2 == 0 { 0 } else { 5 });
        c.bus.write32(MAN, if seed / 8 % 2 == 0 { 0x15 } else { 3 });
        c.bus.write32(MAN + 0x98, DATA + 0x7000);
        c.bus.write32(MAN + 0xe0, 9);
        c.bus.write32(MAN + 0xf0, HEAD);
    }

    #[test]
    fn lobby_man_on_chal_reply_matches() {
        check_paths(
            ee::s06::f_0025f8a0__generated,
            lobby_man_on_chal_reply,
            64,
            &[331, 394, 407, 397, 2348, 316, 400, 276],
            &on_chal_reply_fixture,
        );
    }

    /// `LobbyMan_ClearChallengeLock` fixture: state 0, 0x19 or 7 by
    /// `seed % 3`, crossed with event kind 0 or 0x77 by `seed / 3 % 2`.
    pub(crate) fn clear_challenge_lock_fixture(c: &mut Cpu, seed: u32) {
        let _r = buddy_lobby_base(c, seed, 0x25f7_4000, 0x0025_f740, false);
        c.g[A0][0] = MAN as u64;
        c.bus.write32(MAN, [0u32, 0x19, 7][(seed % 3) as usize]);
        c.g[A1][0] = if seed / 3 % 2 == 0 { 0 } else { 0x77 };
        c.bus.write32(MAN + 0x54, DATA + 0x7000);
        c.bus.write32(MAN + 0xe0, 9);
        c.bus.write32(MAN + 0xf0, HEAD);
        put_str(c, DATA + 0x7000, b"chal\0");
    }

    #[test]
    fn lobby_man_clear_challenge_lock_matches() {
        check_paths(
            ee::s06::f_0025f740__generated,
            lobby_man_clear_challenge_lock,
            60,
            &[15, 267, 20, 607, 360],
            &clear_challenge_lock_fixture,
        );
    }

    /// A circular message-list head for the lobby at `self_`: head node and
    /// its predecessor, as the insert sequence in every port expects.
    pub(crate) fn msg_list(c: &mut Cpu, self_: u32) {
        let head = DATA + 0x900;
        let prev = DATA + 0x9c0;
        c.bus.write32(self_.wrapping_add(LOBBY_MSG_LIST), head);
        c.bus.write32(head.wrapping_add(4), prev);
        c.bus.write32(prev, 0);
        c.bus.write32(prev.wrapping_add(4), head);
    }

    /// `LobbyMan_SendChallenge`: down (`seed % 2 == 0`) or live. The game
    /// image supplies the format and "challenge" strings; the option word,
    /// the word at 0x534b34, the profile fields (bytes with the sign bit
    /// set) and `self + 0xb8..0xc4` hold distinct non-zero values. `id` is
    /// `seed / 2 % 4`.
    pub(crate) fn send_challenge_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x25f4c0, 4);
        elf_image(c);
        allocator(c);
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x3_0000);
        let world = DATA + 0x3_1000;
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(world.wrapping_add(0x78), DATA + 0x3_2000);
        c.bus.write32(GAME_GP.wrapping_sub(0x238), DATA + 0x3_3000);
        let self_ = DATA + 0x100;
        c.bus.write32(self_, (seed % 2) as u32);
        for (i, off) in [0xb8u32, 0xbc, 0xc0, 0xc4].into_iter().enumerate() {
            c.bus.write32(self_ + off, 0x100 * (i as u32 + 1) + seed);
        }
        c.bus
            .write32(0x0053_08d0, 0x0000_01c0 ^ (seed << 5 & 0x1e0));
        c.bus.write32(0x0053_4b34, 0x31 + seed);
        let profile = 0x0053_5bc8;
        c.bus.write32(profile + 0x3c, 0x4d + seed);
        c.bus.write8(profile + 0x48, 0x81 + seed as u8);
        c.bus.write8(profile + 0x4a, 0xfe);
        put_str(c, DATA + 0x500, b"bob");
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = sx(DATA + 0x500);
        c.g[A2][0] = (seed / 2 % 4) as u64;
        c.pc = 0x0025_f4c0;
    }

    #[test]
    fn lobby_man_send_challenge_matches() {
        check_paths(
            ee::s06::f_0025f4c0__generated,
            lobby_man_send_challenge,
            60,
            SEND_CHALLENGE_PATHS,
            &send_challenge_fixture,
        );
    }

    // The lobby is down for every seed, so the name lookup and the send
    // both take their early-outs; `index`/`flag` still vary by seed.

    /// `LobbyMan_GetRoomUserStats`: live (`seed % 2`), room index
    /// `seed / 2 % 4` into a four-entry user list, and the user word
    /// `seed / 8 % 3`: 0 no user, 1 `0xffff_ffc8` (its record address wraps
    /// to 0), 2 a user object with a word at `+0x34`, a number at `+0x28`
    /// and a hex stat record at `+0x38`. `out` is pre-filled.
    pub(crate) fn room_user_stats_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x25f288, 2);
        elf_image(c);
        let self_ = DATA + 0x100;
        c.bus.write32(self_, seed % 2);
        let list = DATA + 0x1000;
        let items = DATA + 0x1800;
        c.bus.write32(self_.wrapping_add(LOBBY_ROOM_LIST), list);
        c.bus.write32(list + 0x18, 4);
        c.bus.write32(list + 0x40, items);
        for i in 0..4u32 {
            let room = DATA + 0x2000 + 0x100 * i;
            let user = DATA + 0x3000 + 0x100 * i;
            c.bus.write32(items + 4 * i, room);
            let word = match seed / 8 % 3 {
                0 => 0,
                1 => 0xffff_ffc8,
                _ => user,
            };
            c.bus.write32(room, word);
            c.bus.write32(user + 0x34, 0x5150_0000 + 0x10 * i + seed);
            put_str(
                c,
                user + 0x28,
                format!("{}", 1000 + 37 * i + seed).as_bytes(),
            );
            put_str(
                c,
                user + 0x38,
                b"$0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c",
            );
        }
        let out = DATA + 0x8000;
        for i in 0..8u32 {
            c.bus.write32(out + 4 * i, 0xa5a5_0000 + i);
        }
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = (seed / 2 % 4) as u64;
        c.g[A2][0] = sx(out);
        c.pc = 0x0025_f288;
    }

    #[test]
    fn lobby_man_get_room_user_stats_matches() {
        check_paths(
            ee::s06::f_0025f288__generated,
            lobby_man_get_room_user_stats,
            120,
            ROOM_USER_STATS_PATHS,
            &room_user_stats_fixture,
        );
    }

    /// `LobbyMan_CancelQuickPlay`: state `[0, 1, 0x19, 2][seed % 4]` (down,
    /// idle, quick play, other), crossed with an active game setup
    /// (`seed / 4 % 2`; `Net_GetGameSetup` reads the world at `gp-0x848`).
    pub(crate) fn cancel_quick_play_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x25eed8, 3);
        elf_image(c);
        allocator(c);
        let self_ = DATA + 0x100;
        let state = [0u32, 1, 0x19, 2][(seed % 4) as usize];
        c.bus.write32(self_, state);
        c.bus.write32(self_.wrapping_add(LOBBY_API), DATA + 0x400);
        msg_list(c, self_);
        let world = DATA + 0x3000;
        let setup_base = DATA + 0x1_0000;
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(world + 0x7c, setup_base);
        c.bus.write32(GAME_GP.wrapping_sub(0x238), DATA + 0x5000);
        let setup = setup_base + 0xb_5abc;
        c.bus.write32(setup, seed / 4 % 2);
        c.bus.write32(setup + 4, 0x77);
        c.g[A0][0] = sx(self_);
        c.pc = 0x0025_eed8;
    }

    #[test]
    fn lobby_man_cancel_quick_play_matches() {
        check_paths(
            ee::s06::f_0025eed8__generated,
            lobby_man_cancel_quick_play,
            120,
            CANCEL_QUICK_PLAY_PATHS,
            &cancel_quick_play_fixture,
        );
    }

    /// Distinct non-zero words in the 0x100 bytes below the stack frames
    /// the reply handlers parse their stat structures into.
    pub(crate) fn reply_stack_words(c: &mut Cpu, seed: u32) {
        let sp = c.g[SP][0] as u32;
        for i in 0..0x80u32 {
            c.bus
                .write32(sp - 0x300 + 4 * i, 0x5700_0000 + 0x101 * i + seed);
        }
    }

    /// `LobbyMan_OnUserStatsReply`: reply type `[0, uusr, other][seed % 3]`
    /// (other = `7 + seed`); a type-0 reply's record is the full tag set
    /// (`seed / 3 % 2 == 1`; names, F/P/R counts and a hex stat string) or
    /// empty (every field at its default). The game image supplies the tag
    /// names and the case-fold table.
    pub(crate) fn user_stats_reply_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x25eb00, 6);
        elf_image(c);
        allocator(c);
        reply_stack_words(c, seed);
        let self_ = DATA + 0x100;
        msg_list(c, self_);
        let msg = DATA + 0x800;
        let record = DATA + 0x400;
        let ty = [0u32, 0x7575_7372, 7 + seed][(seed % 3) as usize];
        c.bus.write32(msg.wrapping_add(8), ty);
        c.bus.write32(msg.wrapping_add(0xc), record);
        if seed / 3 % 2 == 1 {
            let text = format!(
                "M=mike\nN=nina\nA=anna\nF={}\nP={}\nS=$0a0b0c0d1a1b1c1d2a\nR={}\n",
                11 + seed,
                200 + seed,
                3000 + seed
            );
            put_str(c, record, text.as_bytes());
        } else {
            put_str(c, record, b"");
        }
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = sx(msg);
        c.pc = 0x0025_eb00;
    }

    #[test]
    fn lobby_man_on_user_stats_reply_matches() {
        check_paths(
            ee::s06::f_0025eb00__generated,
            lobby_man_on_user_stats_reply,
            90,
            USER_STATS_REPLY_PATHS,
            &user_stats_reply_fixture,
        );
    }

    #[test]
    fn lobby_man_query_user_stats_matches() {
        check(
            ee::s06::f_0025eaa0__generated,
            lobby_man_query_user_stats,
            60,
            &|c, seed| {
                let _r = machine(c, seed, 0x25eaa0, 2);
                let self_ = DATA + 0x100;
                c.bus.write32(
                    self_.wrapping_add(LOBBY_API),
                    if seed % 2 == 0 { 0 } else { DATA + 0x400 },
                );
                put_str(c, DATA + 0x500, b"bob");
                c.g[A0][0] = sx(self_);
                c.g[A1][0] = sx(DATA + 0x500);
                c.pc = 0x0025_eaa0;
            },
        );
    }

    /// `LobbyMan_OnLookupUserReply`: `seed % 3` 0 success with the full
    /// record, 1 success with an empty record (defaults), 2 error code
    /// `1 + seed / 3 % 7`; the full record's ADDR count is 0 or 4
    /// (`seed / 3 % 2`, the online flag). The game image supplies the tag
    /// names and the case-fold table.
    pub(crate) fn lookup_user_reply_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x25e7f0, 6);
        elf_image(c);
        allocator(c);
        reply_stack_words(c, seed);
        let self_ = DATA + 0x100;
        msg_list(c, self_);
        let msg = DATA + 0x800;
        let record = DATA + 0x400;
        let err = match seed % 3 {
            0 | 1 => 0,
            _ => 1 + seed / 3 % 7,
        };
        c.bus.write32(msg.wrapping_add(8), err);
        c.bus.write32(msg.wrapping_add(0xc), record);
        if seed % 3 == 0 {
            let text = format!(
                "PERS=bob\nSTAT=$0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c\nRANK={}\nADDR={}\nROOM=lodge\n",
                40 + seed,
                4 * (seed / 3 % 2)
            );
            put_str(c, record, text.as_bytes());
        } else {
            put_str(c, record, b"");
        }
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = sx(msg);
        c.pc = 0x0025_e7f0;
    }

    #[test]
    fn lobby_man_on_lookup_user_reply_matches() {
        check_paths(
            ee::s06::f_0025e7f0__generated,
            lobby_man_on_lookup_user_reply,
            90,
            LOOKUP_USER_REPLY_PATHS,
            &lookup_user_reply_fixture,
        );
    }

    /// `LobbyMan_LookupUser`: down (`seed % 3 == 0`); otherwise the persona
    /// name at `self + 0x80` equals the queried name case-insensitively
    /// (`seed % 3 == 1`, the 0x10E notice) or differs (the request). The
    /// queried name is "bob" or "Bob" (`seed / 3 % 2`).
    pub(crate) fn lookup_user_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x25e6d0, 3);
        elf_image(c);
        allocator(c);
        let self_ = DATA + 0x100;
        c.bus.write32(self_, if seed % 3 == 0 { 0 } else { 1 });
        c.bus
            .write32(self_.wrapping_add(LOBBY_PERSONA_NAME), DATA + 0x600);
        c.bus.write32(self_.wrapping_add(LOBBY_API), DATA + 0x400);
        put_str(c, DATA + 0x600, if seed % 3 == 1 { b"bob" } else { b"amy" });
        put_str(
            c,
            DATA + 0x500,
            if seed / 3 % 2 == 0 { b"bob" } else { b"Bob" },
        );
        msg_list(c, self_);
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = sx(DATA + 0x500);
        c.pc = 0x0025_e6d0;
    }

    #[test]
    fn lobby_man_lookup_user_matches() {
        check_paths(
            ee::s06::f_0025e6d0__generated,
            lobby_man_lookup_user,
            90,
            LOOKUP_USER_PATHS,
            &lookup_user_fixture,
        );
    }

    // Cycle totals of the arms each fixture above claims (generated body,
    // callees and fakes included).

    /// down 27; live: the six totals the formatted digits give.
    const SEND_CHALLENGE_PATHS: &[u64] = &[27, 12582, 12587, 12592, 12597, 12797, 12802];

    /// down 12, no user 1093, wrapped record address 1095, user 1611.
    const ROOM_USER_STATS_PATHS: &[u64] = &[12, 1093, 1095, 1611];
    /// down 15, idle 437, quick play without setup 459, quick play with an
    /// active setup (abort) 517, other state ("quik" request) 820.
    const CANCEL_QUICK_PLAY_PATHS: &[u64] = &[15, 437, 459, 517, 820];
    /// `uusr` 29, error 445, record with defaults 1905, full record 4426.
    const USER_STATS_REPLY_PATHS: &[u64] = &[29, 445, 1905, 4426];
    /// error 444, empty record 1876, full record 6237 / 6261 (two- and
    /// three-digit RANK).
    const LOOKUP_USER_REPLY_PATHS: &[u64] = &[444, 1876, 6237, 6261];
    /// down 15, request 544, 0x10E notice 561.
    const LOOKUP_USER_PATHS: &[u64] = &[15, 544, 561];

    /// Lobby object at `DATA`, reply message at `DATA+0x800` with its tag
    /// record at `LOBBY_REPLY_TAGS` (empty unless the test writes tags), the
    /// game image (tag keys, default strings and the tag parser's case table),
    /// and the allocator, BELibrary dummy and world the real callees need.
    pub(crate) fn lobby_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let _r = machine(c, seed, entry as u64, 0);
        elf_image(c);
        pool_allocator(c);
        heap_init_2(c);
        c.pc = entry;
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x3800);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), DATA + 0x3900);
        c.bus.write32(GAME_GP + 0x238, DATA + 0x3400);
        let self_ = DATA;
        let msg = DATA + 0x800;
        c.bus.write32(self_ + 0x54, DATA + 0x3000);
        c.bus.write32(self_ + 0x60, DATA + 0x2800);
        c.bus.write32(self_ + 0xf0, DATA + 0x2000);
        c.bus.write32(DATA + 0x2000, DATA + 0x2000);
        c.bus.write32(DATA + 0x2004, DATA + 0x2000);
        c.bus.write32(msg + 0xc, LOBBY_REPLY_TAGS);
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = sx(msg);
    }

    /// The reply's tag record in [`lobby_setup`].
    pub(crate) const LOBBY_REPLY_TAGS: u32 = DATA + 0x1000;

    /// Inactive (seed % 4 == 0); the slot's list present or created
    /// ((seed / 4) % 2); slot (seed / 8) % 3 and previous slot (seed / 24) % 3
    /// independent, over distinct request handles per slot.
    #[test]
    fn lobby_man_send_snapshot_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            lobby_setup(c, seed, 0x0025_e420);
            let slot = seed / 8 % 3;
            c.g[A1][0] = (100 + seed) as u64;
            c.g[A2][0] = (200 + seed) as u64;
            c.g[A3][0] = (seed / 24 % 3) as u64;
            c.bus.write32(DATA, if seed % 4 == 0 { 0 } else { 1 });
            c.bus.write32(DATA + 0xf8, slot);
            c.bus.write32(
                DATA + 0x1ec + 4 * slot,
                if seed / 4 % 2 == 0 { 0 } else { DATA + 0x3200 },
            );
            for i in 0..3 {
                c.bus.write32(DATA + 0x178 + 4 * i, 0x100 + i);
            }
            c.bus.write32(DATA + 0x40, 0x200 + seed);
        };
        // 21: inactive; 15279 / 15301: list created (slot 0 / slots 1-2);
        // 2606 / 2628: list present (slot 0 / slots 1-2).
        check_paths(
            ee::s06::f_0025e420__generated,
            lobby_man_send_snapshot,
            72,
            &[21, 15279, 15301, 2606, 2628],
            &setup,
        );
    }

    /// Reply code seed % 4 ("new1", "new0", "new2", 0x2a); the buddy manager
    /// connected or not ((seed / 4) % 2); the four BUDDY* tags present or
    /// left to their defaults ((seed / 8) % 2).
    #[test]
    fn lobby_man_on_news_reply_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            lobby_setup(c, seed, 0x0025_e138);
            let code = match seed % 4 {
                0 => 0x6e65_7731,
                1 => 0x6e65_7730,
                2 => 0x6e65_7732,
                _ => 0x2a,
            };
            c.bus.write32(DATA + 0x800 + 0x8, code);
            if seed / 4 % 2 == 1 {
                // BuddyMan_IsConnected: +0xc8 set, +0xd8 != 1, +0xe0 set.
                c.bus.write32(DATA + 0x3400 + 0xc8, 1);
                c.bus.write32(DATA + 0x3400 + 0xe0, 1);
            }
            if seed / 8 % 2 == 1 {
                put_str(
                    c,
                    LOBBY_REPLY_TAGS,
                    b"BUDDYSERVERNAME=buddyhost\nBUDDYPORT=9000\nBUDDYRESOURCE=SSX3\nBUDDYMSGTIMEOUT=900\n",
                );
            }
            put_str(c, DATA + 0x3600, b"player");
            put_str(c, DATA + 0x3700, b"secret");
            c.bus.write32(DATA + 0x80, DATA + 0x3600);
            c.bus.write32(DATA + 0x4c, DATA + 0x3700);
        };
        // 26: other code; 514 / 1373: "new1" text (no tags / tags); 456: "new0"
        // connected; 22347 / 23376: "new0" connecting the buddy manager (tag
        // defaults / tags).
        check_paths(
            ee::s06::f_0025e138__generated,
            lobby_man_on_news_reply,
            64,
            &[26, 514, 1373, 456, 22347, 23376],
            &setup,
        );
    }

    /// Inactive (seed % 2 == 0) or the PERS/LANG record sent as "rept".
    #[test]
    fn lobby_man_report_user_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            lobby_setup(c, seed, 0x0025_df00);
            put_str(c, DATA + 0x1800, b"griefer");
            c.g[A1][0] = sx(DATA + 0x1800);
            c.bus.write32(DATA, if seed % 2 == 0 { 0 } else { 1 });
        };
        // 13: inactive; 1089: the request sent.
        check_paths(
            ee::s06::f_0025df00__generated,
            lobby_man_report_user,
            24,
            &[13, 1089],
            &setup,
        );
    }

    /// Success (seed % 2 == 0, the reply's PING) or error (0x7f90); NAME from
    /// the reply on both.
    #[test]
    fn lobby_man_on_ping_reply_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            lobby_setup(c, seed, 0x0025_dde0);
            c.bus.write32(
                DATA + 0x800 + 0x8,
                if seed % 2 == 0 { 0 } else { 0x30 + seed },
            );
            let tags = format!("NAME=pinger{}\nPING={}\n", seed % 10, 100 + seed);
            put_str(c, LOBBY_REPLY_TAGS, tags.as_bytes());
        };
        // 1541: success (PING read); 1230: error (0x7f90).
        check_paths(
            ee::s06::f_0025dde0__generated,
            lobby_man_on_ping_reply,
            24,
            &[1541, 1230],
            &setup,
        );
    }

    /// Success (seed % 2 == 0: the reply's NAME adopted, 0xe4) or error (0x102).
    #[test]
    fn lobby_man_on_create_room_reply_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            lobby_setup(c, seed, 0x0025_db80);
            c.bus.write32(
                DATA + 0x800 + 0x8,
                if seed % 2 == 0 { 0 } else { 0x50 + seed },
            );
            let tags = format!("NAME=room{}\n", seed % 10);
            put_str(c, LOBBY_REPLY_TAGS, tags.as_bytes());
        };
        // 1248: success (name adopted, 0xe4); 440: error (0x102).
        check_paths(
            ee::s06::f_0025db80__generated,
            lobby_man_on_create_room_reply,
            24,
            &[1248, 440],
            &setup,
        );
    }

    /// Success (seed % 2 == 0: the reply's NAME adopted, 0xdc) or error (the
    /// room name released, 0x102).
    #[test]
    fn lobby_man_on_move_to_room_reply_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            lobby_setup(c, seed, 0x0025_d8f8);
            c.bus.write32(
                DATA + 0x800 + 0x8,
                if seed % 2 == 0 { 0 } else { 0x60 + seed },
            );
            let tags = format!("NAME=room{}\n", seed % 10);
            put_str(c, LOBBY_REPLY_TAGS, tags.as_bytes());
        };
        // 1248: success (name adopted, 0xdc); 448: error (released, 0x102).
        check_paths(
            ee::s06::f_0025d8f8__generated,
            lobby_man_on_move_to_room_reply,
            24,
            &[1248, 448],
            &setup,
        );
    }

    driven!(
        gen_lobby_man_on_delete_persona_reply,
        ee::s06::f_0025d538__generated
    );

    pub(crate) fn put_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    pub(crate) fn pool_init(c: &mut Cpu) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x6000),
            (0x2a7c, 0x32000),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        put_w(c, GAME_GP.wrapping_add(0xdd8), 1);
        for (i, (slot, size)) in POOLS.into_iter().enumerate() {
            let i = i as u32;
            let start = DATA + 0x40_0000 + 0x4_0000 * i;
            for n in 0..8u32 {
                let node = start + 0x40 * (n + 1);
                put_w(c, node, if n == 7 { 0 } else { node + 0x40 });
            }
            put_w(c, start + size, start + 0x40);
            put_w(c, GAME_GP + slot, start);
        }
    }

    /// Lobby fixture: game image, heap+pool, BELibrary dummy (gp-0x1f04), world (gp-0x848),
    /// self at DATA+0x1000, msg at DATA+0x2000, list head at DATA+0x2100.
    pub(crate) fn lobby_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        // Tag keys, default strings, the TagFieldFind case table and the
        // static empty string come from the game image (below DATA; the
        // heap and pools sit outside it).
        elf_image(c);
        heap_init_2(c);
        pool_init(c);
        put_w(c, GAME_GP.wrapping_sub(0x1f04), DATA + 0x3_0000);
        put_w(c, GAME_GP.wrapping_sub(0x848), DATA + 0x8_0000);
        let self_ = DATA + 0x1000;
        let head = DATA + 0x2100;
        put_w(c, self_ + 0xf0, head);
        put_w(c, head, head);
        put_w(c, head + 4, head);
        put_w(c, self_ + 0xf0 + 4, head);
        r
    }

    /// A shared `cBXString` buffer at `at` holding `text`: reference count
    /// `refs` at -0xc, length at -8, capacity at -4.
    pub(crate) fn lobby_bx(c: &mut Cpu, at: u32, text: &[u8], refs: u32) {
        put_w(c, at - 0xc, refs);
        put_w(c, at - 8, text.len() as u32);
        put_w(c, at - 4, text.len() as u32);
        put_str(c, at, text);
    }

    /// Four persona names of different lengths (a wrong slot changes the
    /// tag text, the request and the cycle total).
    pub(crate) const PERSONA_NAMES: [&[u8]; 4] = [b"A", b"Bo", b"Cyd", b"Dana"];

    /// The four persona slots self+0x70.. as shared strings at
    /// DATA+0x5000.. holding [`PERSONA_NAMES`].
    pub(crate) fn persona_slots(c: &mut Cpu, self_: u32) {
        for i in 0..4u32 {
            let at = DATA + 0x5000 + 0x100 * i;
            lobby_bx(c, at, PERSONA_NAMES[i as usize], 2);
            put_w(c, self_ + 0x70 + 4 * i, at);
        }
    }

    /// `seed % 3 != 0`: the lobby is connected (self+0 non-zero);
    /// `seed / 3 % 2`: a room password is given.
    pub(crate) fn move_to_room_fixture(c: &mut Cpu, seed: u32) {
        let _r = lobby_machine(c, seed, 0x25d860);
        c.pc = 0x0025_d860;
        let self_ = DATA + 0x1000;
        c.g[A0][0] = sx(self_);
        put_str(c, DATA + 0x3000, b"RoomA");
        put_str(c, DATA + 0x3100, b"secret");
        c.g[A1][0] = sx(DATA + 0x3000);
        c.g[A2][0] = if seed / 3 % 2 == 0 {
            0
        } else {
            sx(DATA + 0x3100)
        };
        put_w(c, self_, if seed % 3 == 0 { 0 } else { 1 });
        put_w(c, self_ + 0x54, DATA + 0x4000);
    }

    #[test]
    fn lobby_man_move_to_room_matches() {
        // 13 not connected; 546 connected, no password; 1142 with PASS.
        const PATHS: &[u64] = &[13, 546, 1142];
        check_paths(
            ee::s06::f_0025d860__generated,
            lobby_man_move_to_room,
            60,
            PATHS,
            &move_to_room_fixture,
        );
    }

    /// Run `generated` and `hand` on two fresh machines for each event seed,
    /// require the same `next_event`, and pass both machines to the caller's
    /// delivery checks. `due` is the deadline before either side runs.
    pub(crate) fn same_event_cycles(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32) -> Events,
        each: &mut dyn FnMut(u32, Events, u64, &mut Cpu, &mut Cpu),
    ) {
        for seed in 0..seeds {
            let mut a = crate::difftest::fresh();
            let mode = setup(&mut a, seed);
            if mode == Events::Off {
                continue;
            }
            let due = a.next_event;
            let mut b = crate::difftest::fresh();
            setup(&mut b, seed);
            generated(&mut a);
            hand(&mut b);
            assert_eq!(a.next_event, b.next_event, "seed {seed}: next_event");
            each(seed, mode, due, &mut a, &mut b);
        }
    }

    /// [`same_event_cycles`], and the event was delivered (`next_event`
    /// moved) on every event seed: the seeds make the function's own check
    /// the first one due.
    pub(crate) fn own_check_delivers(
        name: &str,
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32) -> Events,
    ) {
        let (mut own, mut event_seeds) = (0, 0);
        same_event_cycles(generated, hand, seeds, setup, &mut |_, _, due, a, _| {
            event_seeds += 1;
            own += (a.next_event != due) as u32;
        });
        assert_eq!(
            own, event_seeds,
            "{name}: delivered on {own} of {event_seeds} seeds"
        );
        eprintln!("{name}: own check delivered on {own} of {event_seeds} event seeds");
    }

    /// `seed % 3 != 0`: connected; `seed / 3 % 4`: the persona index.
    pub(crate) fn delete_persona_fixture(c: &mut Cpu, seed: u32) {
        let _r = lobby_machine(c, seed, 0x25d428);
        c.pc = 0x0025_d428;
        let self_ = DATA + 0x1000;
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = (seed / 3 % 4) as u64;
        put_w(c, self_, if seed % 3 == 0 { 0 } else { 1 });
        put_w(c, self_ + 0x54, DATA + 0x4000);
        put_w(c, self_ + 0x50, 0x5a5a_5a5a);
        persona_slots(c, self_);
    }

    #[test]
    fn lobby_man_delete_persona_matches() {
        // 15 not connected; 816/855/898/930 PERS = slot 0/1/2/3.
        const PATHS: &[u64] = &[15, 816, 855, 898, 930];
        check_paths(
            ee::s06::f_0025d428__generated,
            lobby_man_delete_persona,
            60,
            PATHS,
            &delete_persona_fixture,
        );
    }

    /// `seed % 3 != 0`: connected; `seed / 3 % 4`: persona count (the slot
    /// the name goes to; the slots hold the static empty string).
    pub(crate) fn create_persona_fixture(c: &mut Cpu, seed: u32) {
        let _r = lobby_machine(c, seed, 0x25d1b8);
        c.pc = 0x0025_d1b8;
        let self_ = DATA + 0x1000;
        c.g[A0][0] = sx(self_);
        put_str(c, DATA + 0x3000, b"NewName");
        c.g[A1][0] = sx(DATA + 0x3000);
        put_w(c, self_, if seed % 3 == 0 { 0 } else { 1 });
        put_w(c, self_ + 0x54, DATA + 0x4000);
        put_w(c, self_ + 0x6c, seed / 3 % 4);
        for i in 0..4u32 {
            put_w(c, self_ + 0x70 + 4 * i, EMPTY_STRING);
        }
    }

    #[test]
    fn lobby_man_create_persona_matches() {
        // 15 not connected; 1514 request sent and slot written.
        const PATHS: &[u64] = &[15, 1514];
        check_paths(
            ee::s06::f_0025d1b8__generated,
            lobby_man_create_persona,
            60,
            PATHS,
            &create_persona_fixture,
        );
    }

    /// `seed % 2`: failure; `seed / 2 % 7`: the `R` number in the tag.
    pub(crate) fn own_stats_reply_fixture(c: &mut Cpu, seed: u32) {
        let _r = lobby_machine(c, seed, 0x25d048);
        c.pc = 0x0025_d048;
        let self_ = DATA + 0x1000;
        let msg = DATA + 0x2000;
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = sx(msg);
        put_w(c, msg + 8, if seed % 2 == 0 { 0 } else { 5 });
        put_w(c, msg + 0xc, DATA + 0x3000);
        let digit = [b'1' + (seed / 2 % 7) as u8];
        let parts: [&[u8]; 3] = [b"STAT=stats\nR=", &digit, b"\n"];
        let tag = parts.concat();
        put_str(c, DATA + 0x3000, &tag);
        put_w(c, self_ + 0x54, DATA + 0x4000);
        for off in (0xb8..=0xc8).step_by(4) {
            put_w(c, self_ + off, 0x5a5a_0000 + off);
        }
    }

    #[test]
    fn lobby_man_on_own_stats_reply_matches() {
        // 1992 success (STAT/R decoded, news requested); 442 failure post.
        const PATHS: &[u64] = &[1992, 442];
        check_paths(
            ee::s06::f_0025d048__generated,
            lobby_man_on_own_stats_reply,
            60,
            PATHS,
            &own_stats_reply_fixture,
        );
    }

    /// `seed % 2`: the CPAT hash at self+0x1c is set (self+0x18), so CDEV is
    /// tagged.
    pub(crate) fn select_persona_fixture(c: &mut Cpu, seed: u32) {
        let _r = lobby_machine(c, seed, 0x25cd50);
        c.pc = 0x0025_cd50;
        let self_ = DATA + 0x1000;
        c.g[A0][0] = sx(self_);
        put_str(c, DATA + 0x3000, b"PersonaX");
        c.g[A1][0] = sx(DATA + 0x3000);
        put_w(c, self_ + 0x18, seed % 2);
        put_str(c, self_ + 0x1c, b"saved");
        put_w(c, self_ + 0x54, DATA + 0x4000);
        put_w(c, self_ + 0x80, EMPTY_STRING);
    }

    #[test]
    fn lobby_man_select_persona_matches() {
        // 3585 without CDEV; 4435 with CDEV.
        const PATHS: &[u64] = &[3585, 4435];
        check_paths(
            ee::s06::f_0025cd50__generated,
            lobby_man_select_persona,
            60,
            PATHS,
            &select_persona_fixture,
        );
    }

    /// PERSONAS values for OnLoginReply: empty, one name, a ',' inside,
    /// a leading ',', a doubled ',', a trailing ',', five names (the
    /// four-name cap) and exactly four names.
    pub(crate) const LOGIN_LISTS: [&[u8]; 8] = [
        b"",
        b"a",
        b"ab,c",
        b",a",
        b"a,,bb",
        b"a,",
        b"a,b,c,d,e",
        b"pat,sam,lee,kim",
    ];

    /// SPAM values (two flag bytes, 'Y' = set; 'NN' is what the server
    /// sends, 'XX' decodes both flags clear like 'NN', while exercising
    /// the `0x58` boundary).
    pub(crate) const LOGIN_SPAM: [&[u8]; 5] = [b"YY", b"YN", b"NY", b"NN", b"XX"];

    /// LobbyMan_OnLoginReply: `kind` 0 success, 1 "lock" (the word
    /// 0x6c6f636b), 2 another error. The tag text at msg+0xc carries
    /// PERSONAS=`list`, MAIL, SPAM=`spam`, CPAT when `cpat`, DATE and INTRO
    /// (keys from the game image). Every field the reply writes starts
    /// non-zero; the string fields hold the static empty string, the two
    /// sources self+0x48/+0x4c distinct shared strings.
    pub(crate) fn login_reply_fixture(
        c: &mut Cpu,
        seed: u32,
        kind: u32,
        list: &[u8],
        cpat: bool,
        spam: &[u8],
    ) {
        let _r = lobby_machine(c, seed, 0x25c8a8);
        c.pc = 0x0025_c8a8;
        let self_ = DATA + 0x1000;
        let msg = DATA + 0x2000;
        c.g[A0][0] = sx(self_);
        c.g[A1][0] = sx(msg);
        put_w(c, msg + 8, [0, 0x6c6f_636b, 9][kind as usize]);
        let cpat: &[u8] = if cpat { b"\nCPAT=9f3c2a71" } else { b"" };
        let parts: [&[u8]; 6] = [
            b"PERSONAS=",
            list,
            b"\nMAIL=rider@example.com\nSPAM=",
            spam,
            cpat,
            b"\nDATE=2004.10.12\nINTRO=welcome back\n",
        ];
        let tag = parts.concat();
        put_str(c, DATA + 0x3000, &tag);
        put_w(c, msg + 0xc, DATA + 0x3000);
        for i in 0..4u32 {
            put_w(c, self_ + 0x70 + 4 * i, EMPTY_STRING);
        }
        for off in [0x2b0, 0x2b4, 0x2b8, 0x2bc] {
            put_w(c, self_ + off, EMPTY_STRING);
        }
        lobby_bx(c, DATA + 0x5000, b"acct-name", 2);
        lobby_bx(c, DATA + 0x5100, b"acct-alias", 2);
        put_w(c, self_ + 0x48, DATA + 0x5000);
        put_w(c, self_ + 0x4c, DATA + 0x5100);
        put_w(c, self_ + 8, 0x77);
        put_w(c, self_ + 0x18, 0x66);
        put_w(c, self_ + 0x6c, 0x5a);
        put_w(c, self_ + 0x2e8, 0x55);
        put_w(c, self_ + 0x2ec, 0x55);
        for i in 0..10u32 {
            put_w(c, self_ + 0x1c + 4 * i, 0xa5a5_0000 + i);
        }
        put_w(c, self_ + 0x54, DATA + 0x4000);
    }

    /// `seed % 3`: kind; `seed / 3 % 8`: [`LOGIN_LISTS`]; `seed / 24 % 2`:
    /// CPAT present; `seed / 48 % 5`: [`LOGIN_SPAM`].
    pub(crate) fn login_reply_seed(c: &mut Cpu, seed: u32) {
        login_reply_fixture(
            c,
            seed,
            seed % 3,
            LOGIN_LISTS[(seed / 3 % 8) as usize],
            seed / 24 % 2 == 1,
            LOGIN_SPAM[(seed / 48 % 5) as usize],
        );
    }

    #[test]
    fn lobby_man_on_login_reply_matches() {
        // Success per LOGIN_LISTS entry without CPAT: 3134 empty, 3576 "a",
        // 4065 "ab,c", 3675 ",a", 4200 "a,,bb", 3590 "a,", 4971 the cap
        // exit, 5372 four names; with CPAT: 5569, 6008, 6484, 6129, 6628,
        // 6032, 7416, 7802. 2931 "lock" (empty list); 446 other error.
        const PATHS: &[u64] = &[
            3134, 3576, 4065, 3675, 4200, 3590, 4971, 5372, 5569, 6008, 6484, 6129, 6628, 6032,
            7416, 7802, 2931, 446,
        ];
        check_paths(
            ee::s06::f_0025c8a8__generated,
            lobby_man_on_login_reply,
            240,
            PATHS,
            &login_reply_seed,
        );
    }

    driven!(gen_lobby_man_on_login_reply, ee::s06::f_0025c8a8__generated);

    driven!(hand_lobby_man_on_login_reply, lobby_man_on_login_reply);

    thread_local! {
        /// `(pc, cycles)` of every event check a dry run passed.
        static LOGIN_CHECKS: std::cell::RefCell<Vec<(u32, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Dry-run event hook: log the check, deliver nothing.
    pub(crate) fn login_check_log(c: &mut Cpu) -> bool {
        LOGIN_CHECKS.with(|v| v.borrow_mut().push((c.pc, c.cycles)));
        false
    }

    /// Success with three long names (no CPAT), entered on a guest thread.
    pub(crate) fn login_reply_events_base(c: &mut Cpu, seed: u32) -> Events {
        login_reply_fixture(
            c,
            seed,
            0,
            b"snowboarder_number_one,trickster_two,peak_rider_three",
            false,
            b"YN",
        );
        let mut r = Rng(0x25c8a8 ^ seed as u64);
        schedule(c, &mut r, seed, 0x0025_c8a8)
    }

    /// `seed % 3`: event mode. `seed / 3 % 4`: the check of the body that is
    /// the first one due: 0 the first scan check (0x25c980, first name), 1
    /// the eighth scan check of the second name, 2 the first name-loop check
    /// (0x25c968), 3 the second. A dry run of the generated body with every
    /// check logged gives the cycle of the check before it; the event is due
    /// one cycle later, so no callee check (TagFieldFind, strlen, the heap)
    /// sees it first.
    pub(crate) fn login_reply_events_seed(c: &mut Cpu, seed: u32) -> Events {
        let mode = login_reply_events_base(c, seed);
        if mode == Events::Off {
            return mode;
        }
        let mut dry = crate::difftest::fresh();
        login_reply_events_base(&mut dry, seed);
        dry.next_event = 0;
        dry.hooks.event = login_check_log;
        LOGIN_CHECKS.with(|v| v.borrow_mut().clear());
        crate::difftest::run_generated(&mut dry, ee::s06::f_0025c8a8__generated);
        let checks = LOGIN_CHECKS.with(|v| std::mem::take(&mut *v.borrow_mut()));
        let nth = |head: u32, from: usize, n: usize| {
            (from..checks.len())
                .filter(|&i| checks[i].0 == head)
                .nth(n)
                .expect("check")
        };
        let target = match seed / 3 % 4 {
            0 => nth(0x0025_c980, 0, 0),
            1 => nth(0x0025_c980, nth(0x0025_c968, 0, 0), 7),
            2 => nth(0x0025_c968, 0, 0),
            _ => nth(0x0025_c968, 0, 1),
        };
        c.next_event = checks[target - 1].1 + 1;
        mode
    }

    /// The scan loop 0x25c980 and the name loop 0x25c968 deliver the event
    /// themselves (structured loops: no re-entry, resumes `{}`).
    #[test]
    fn lobby_man_on_login_reply_events() {
        check_events(
            gen_lobby_man_on_login_reply,
            hand_lobby_man_on_login_reply,
            60,
            &login_reply_events_seed,
        );
        own_check_delivers(
            "lobby_man_on_login_reply_events",
            gen_lobby_man_on_login_reply,
            hand_lobby_man_on_login_reply,
            60,
            &login_reply_events_seed,
        );
    }

    driven!(gen_lobby_man_update, ee::s06::f_0025ac50__generated);

    driven!(gen_lobby_man_create_lists, ee::s06::f_0025a778__generated);

    driven!(gen_lobby_man_login, ee::s06::f_0025c610__generated);

    driven!(hand_lobby_man_login, lobby_man_login);

    /// Lobby object at `DATA+0x1000`, session at `DATA+0x2000`, a self-linked
    /// message-list head at `DATA+0x3000`; the game image (tag keys, format
    /// strings, the tag parser's tables), BELibrary dummy, world, pool
    /// allocator and DLHeap arena set up like the tagsunk lobby tests.
    pub(crate) fn lobby_base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        elf_image(c);
        crate::game::fe::feasyncfile::tests::globals_13(c);
        crate::game::fe::feasyncfile::tests::pool_11(c);
        crate::game::dirtysock::tagsunk::tests::heap_init(c);
        let self_ = DATA + 0x1000;
        let head = DATA + 0x3000;
        c.bus.write32(self_ + LOBBY_API, DATA + 0x2000);
        c.bus.write32(self_ + LOBBY_MSG_LIST, head);
        c.bus.write32(head, head);
        c.bus.write32(head + 4, head);
        r
    }

    pub(crate) fn put_str_at(c: &mut Cpu, at: u32, seed: u32) {
        for i in 0..8u32 {
            c.bus.write8(at + i, b'a' + ((seed + i) % 26) as u8);
        }
        c.bus.write8(at + 8, 0);
    }

    /// [`same_event_cycles`], and for `Deliver` seeds with `own(seed)`, whose
    /// due cycle the setup put on one of the function's own loop checks, the
    /// generated body delivered exactly there (the machine polls again 20000
    /// cycles later). Returns the number of those seeds.
    pub(crate) fn lobby_own_check_delivers(
        gen: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32) -> Events,
        own: &dyn Fn(u32) -> bool,
    ) -> u32 {
        let mut delivered = 0;
        same_event_cycles(gen, hand, seeds, setup, &mut |seed, mode, due, a, _| {
            if mode == Events::Deliver && own(seed) {
                assert_eq!(a.next_event, due + 20_000, "seed {seed}: own check");
                delivered += 1;
            }
        });
        delivered
    }

    #[test]
    fn lobby_man_create_lobby_api_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let _r = lobby_base(c, seed, 0x25a948);
            c.pc = 0x0025_a948;
            c.g[A0][0] = sx(DATA + 0x1000);
        };
        // One path (no branches of its own).
        check_paths(
            ee::s06::f_0025a948__generated,
            lobby_man_create_lobby_api,
            24,
            &[51729],
            &setup,
        );
    }

    #[test]
    fn lobby_man_post_chat_event_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let _r = lobby_base(c, seed, 0x25ab40);
            c.pc = 0x0025_ab40;
            put_str_at(c, DATA + 0x6000, seed);
            put_str_at(c, DATA + 0x6100, seed.wrapping_add(3));
            c.g[A0][0] = sx(DATA + 0x1000);
            c.g[A1][0] = sx(DATA + 0x6000);
            c.g[A2][0] = sx(DATA + 0x6100);
        };
        // One path (the node+8 == 0 arm needs an allocator failure).
        check_paths(
            ee::s06::f_0025ab40__generated,
            lobby_man_post_chat_event,
            24,
            &[1515],
            &setup,
        );
    }

    /// NAME, PASS and MAIL three different strings; PMAIL empty or set
    /// (seed % 2); GEND (seed / 2) % 2 and the two SPAM letters (seed / 4) % 2
    /// and (seed / 8) % 2 independent; BORN from fixed-width year, month, day.
    #[test]
    fn lobby_man_create_account_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let _r = lobby_base(c, seed, 0x25b9c8);
            c.pc = 0x0025_b9c8;
            let info = DATA + 0x4000;
            put_str_at(c, DATA + 0x6000, seed);
            put_str_at(c, DATA + 0x6100, seed.wrapping_add(5));
            put_str_at(c, DATA + 0x6200, seed.wrapping_add(11));
            c.bus.write32(info, DATA + 0x6000);
            c.bus.write32(info + 4, DATA + 0x6100);
            c.bus.write32(info + 0xc, DATA + 0x6200);
            // PMAIL: the string at *(info+0x10), skipped when the word at -8 is 0.
            put_str_at(c, DATA + 0x5000, seed.wrapping_add(17));
            c.bus.write32(info + 0x10, DATA + 0x5000);
            c.bus
                .write32(DATA + 0x5000 - 8, if seed % 2 == 0 { 0 } else { 0x11 });
            c.bus.write32(info + 0x28, 1 + seed % 12);
            c.bus.write32(info + 0x2c, 1 + seed % 28);
            c.bus.write32(info + 0x30, 1970 + seed % 30);
            c.bus.write32(info + 0x34, seed / 2 % 2);
            c.bus.write32(info + 0x38, seed / 4 % 2);
            c.bus.write32(info + 0x3c, seed / 8 % 2);
            c.g[A0][0] = sx(DATA + 0x1000);
            c.g[A1][0] = sx(info);
        };
        // PMAIL skipped: 12203 / 12336 / 12479; PMAIL sent: 13976 / 14112 / 14257
        // (the three by BORN's month and day widths in sprintf).
        check_paths(
            ee::s06::f_0025b9c8__generated,
            lobby_man_create_account,
            32,
            &[12203, 12336, 12479, 13976, 14112, 14257],
            &setup,
        );
    }

    #[test]
    fn lobby_man_send_lost_by_email_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let _r = lobby_base(c, seed, 0x25c1e0);
            c.pc = 0x0025_c1e0;
            put_str_at(c, DATA + 0x6000, seed);
            c.g[A0][0] = sx(DATA + 0x1000);
            c.g[A1][0] = sx(DATA + 0x6000);
        };
        // One path (the node+8 == 0 arm needs an allocator failure).
        check_paths(
            ee::s06::f_0025c1e0__generated,
            lobby_man_send_lost_by_email,
            24,
            &[1064],
            &setup,
        );
    }

    #[test]
    fn lobby_man_send_lost_by_name_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let _r = lobby_base(c, seed, 0x25c3f8);
            c.pc = 0x0025_c3f8;
            put_str_at(c, DATA + 0x6000, seed);
            c.g[A0][0] = sx(DATA + 0x1000);
            c.g[A1][0] = sx(DATA + 0x6000);
        };
        // One path (the node+8 == 0 arm needs an allocator failure).
        check_paths(
            ee::s06::f_0025c3f8__generated,
            lobby_man_send_lost_by_name,
            24,
            &[1064],
            &setup,
        );
    }

    /// Connection flags words for [`login_fixture`]: plain (== 1) or
    /// capability bits (0x10, 0x8, 0x4).
    pub(crate) const LOGIN_FLAGS: [u32; 5] = [1, 0x1c, 0x14, 0x8, 0];

    /// `LobbyMan_Login` on the lobby of [`lobby_base`]: NAME and PASS two
    /// strings; connection flags `LOGIN_FLAGS[seed % 5]`; peer slot
    /// `(seed / 15) % 9` flagged (8: none; the others hold even words); VoIP
    /// status with or without 0x10 (`(seed / 135) % 2`). With `events`,
    /// entered on a guest thread with the event schedule for `seed`.
    pub(crate) fn login_fixture(c: &mut Cpu, seed: u32, events: bool) -> Events {
        let mut r = lobby_base(c, seed, 0x25c610);
        c.pc = 0x0025_c610;
        let self_ = DATA + 0x1000;
        put_str_at(c, DATA + 0x6000, seed);
        put_str_at(c, DATA + 0x6100, seed.wrapping_add(7));
        c.bus.write32(self_ + 0x48, DATA + 0x6000);
        c.bus.write32(self_ + 0x4c, DATA + 0x6100);
        let conn = DATA + 0x7000;
        c.bus.write32(GAME_GP.wrapping_sub(0x238), conn);
        c.bus.write32(conn + 0x30, LOGIN_FLAGS[(seed % 5) as usize]);
        let slots = DATA + 0x8000;
        c.bus.write32(GAME_GP.wrapping_add(0x300), slots);
        c.bus.write32(GAME_GP.wrapping_add(0x304), DATA + 0x2000);
        let flagged = seed / 15 % 9;
        for i in 0..8 {
            c.bus.write32(
                slots + 0x8c * i + 0x88,
                if i == flagged { 1 } else { 2 * (i + 1) },
            );
        }
        let voip = DATA + 0x7100;
        c.bus.write32(GAME_GP.wrapping_add(0x2a28), voip);
        c.bus
            .write32(voip, if seed / 135 % 2 == 0 { 0x2 } else { 0x12 });
        c.g[A0][0] = sx(self_);
        if !events {
            return Events::Off;
        }
        let m = schedule(c, &mut r, seed, 0x0025_c610);
        if m != Events::Off {
            c.next_event = c.cycles + login_scan_check(seed, 1 + seed / 3 % 7);
        }
        m
    }

    /// Cycles from entry to the slot scan's check after slot `k` (1-7): the
    /// 4169 cycles before the flags block (its callees cost the same at any
    /// start), the flags block, 13 + 1 to the loop, then 9 per slot.
    pub(crate) fn login_scan_check(seed: u32, k: u32) -> u64 {
        let flags = LOGIN_FLAGS[(seed % 5) as usize];
        let block = match flags {
            1 => 0,
            f if f & 0x10 != 0 => 9,
            _ => 7,
        };
        4169 + block + 14 + 9 * k as u64
    }

    /// The scan checks after slots 1 .. f-1 (all seven with no flagged slot),
    /// so `1 + (seed / 3) % 7` lands on one of them when it is below the
    /// flagged slot `f`.
    pub(crate) fn login_own_check(seed: u32) -> bool {
        let f = seed / 15 % 9;
        let k = 1 + seed / 3 % 7;
        f >= 2 && (f == 8 || k < f)
    }

    /// Every slot flagged in turn (or none), crossed with the flags words and
    /// the event modes (`seed % 3` against `seed % 5` and `(seed / 15) % 9`);
    /// event seeds have the event due at one of the scan's checks, so with a
    /// clear slot ahead the port's own check delivers it. Totals (events off):
    /// flags plain, slot 0..7 / none: 6882 6890 6889 6896 6902 6919 6927 6943
    /// / 6804 (6901 with the VoIP bit); flags 0x1c or 0x14: 6962 6962 6977
    /// 6990 6993 7004 7019 7018 / 7018; flags 0x8 or 0: 6923 6919 6928 6937
    /// 6950 6962 6962 6983 / 6950 (0x8: 6901, 0: 6846 without the VoIP bit).
    #[test]
    fn lobby_man_login_events() {
        check_events(
            gen_lobby_man_login,
            hand_lobby_man_login,
            270,
            &|c, seed| login_fixture(c, seed, true),
        );
        crate::difftest::require_paths(
            ee::s06::f_0025c610__generated,
            270,
            &[
                6804, 6846, 6882, 6889, 6890, 6896, 6901, 6902, 6919, 6923, 6927, 6928, 6937, 6943,
                6950, 6962, 6977, 6983, 6990, 6993, 7004, 7018, 7019,
            ],
            &|c, seed| {
                login_fixture(c, seed, false);
            },
        );
        let own = lobby_own_check_delivers(
            gen_lobby_man_login,
            hand_lobby_man_login,
            270,
            &|c, seed| login_fixture(c, seed, true),
            &login_own_check,
        );
        eprintln!("login: {own} deliver seeds at the own scan check");
        assert_eq!(own, 40);
    }

    /// Gate word for this fixture's callee fakes (its own cell).
    pub(crate) const ONMSG_CTRL: u32 = DATA + 0xc_0000;

    /// The gate value (the bytes "OnMs").
    pub(crate) const ONMSG_MAGIC: u32 = 0x734d_6e4f;

    /// A forced result that makes the fake run the real callee.
    pub(crate) const ONMSG_REAL: u32 = 0xffff_fffe;

    /// Per-fake cells, 0x50 apart: count at +0x00, unwind index at +0x04,
    /// forced `v0` results at +0x08 + 4*idx (idx modulo 16).
    pub(crate) const fn onmsg_cell(i: u32) -> u32 {
        DATA + 0xc_0100 + 0x50 * i
    }

    pub(crate) const R_STRCMP: u32 = onmsg_cell(0);

    pub(crate) const R_IS_BLOCKED: u32 = onmsg_cell(1);

    pub(crate) const R_HAS_CHALLENGER: u32 = onmsg_cell(2);

    pub(crate) const R_VERSION_TAG: u32 = onmsg_cell(3);

    pub(crate) const R_SENDPRIV: u32 = onmsg_cell(4);

    pub(crate) const R_HOST: u32 = onmsg_cell(5);

    pub(crate) const R_JOIN: u32 = onmsg_cell(6);

    pub(crate) const R_RESET: u32 = onmsg_cell(7);

    pub(crate) const R_DISCONNECT: u32 = onmsg_cell(8);

    pub(crate) const R_CREATE: u32 = onmsg_cell(9);

    pub(crate) const R_ISCONN: u32 = onmsg_cell(10);

    pub(crate) const R_RECONN: u32 = onmsg_cell(11);

    pub(crate) const R_ALLOC: u32 = onmsg_cell(12);

    pub(crate) const R_BXCTOR: u32 = onmsg_cell(13);

    pub(crate) const R_BXOP: u32 = onmsg_cell(14);

    pub(crate) const R_BXDTOR: u32 = onmsg_cell(15);

    pub(crate) const R_ON_CHALLENGE: u32 = onmsg_cell(16);

    pub(crate) const R_REMOVE_CHALLENGER: u32 = onmsg_cell(17);

    pub(crate) const R_BXCOPY: u32 = onmsg_cell(18);

    /// The fakes' cells, for the per-scenario reset.
    pub(crate) const ONMSG_CELLS: [u32; 19] = [
        R_STRCMP,
        R_IS_BLOCKED,
        R_HAS_CHALLENGER,
        R_VERSION_TAG,
        R_SENDPRIV,
        R_HOST,
        R_JOIN,
        R_RESET,
        R_DISCONNECT,
        R_CREATE,
        R_ISCONN,
        R_RECONN,
        R_ALLOC,
        R_BXCTOR,
        R_BXOP,
        R_BXDTOR,
        R_ON_CHALLENGE,
        R_REMOVE_CHALLENGER,
        R_BXCOPY,
    ];

    /// A gated fake: under the gate it unwinds at the cell's unwind index,
    /// runs the real callee for an `ONMSG_REAL` result, or else applies
    /// `$effect(c, result)` and returns the result in `v0` (3 cycles).
    macro_rules! onmsg_gated {
        ($name:ident, $prev:ident, $cell:expr, $gen:path) => {
            onmsg_gated!($name, $prev, $cell, $gen, |_: &mut Cpu, _: u32| {});
        };
        ($name:ident, $prev:ident, $cell:expr, $gen:path, $effect:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(ONMSG_CTRL) == ONMSG_MAGIC {
                    let idx = c.bus.read32($cell);
                    c.bus.write32($cell, idx + 1);
                    if idx == c.bus.read32($cell + 4) {
                        c.pc = 0xdead_0000 | idx << 4;
                        return;
                    }
                    let v = c.bus.read32($cell + 8 + 4 * (idx & 15));
                    if v != ONMSG_REAL {
                        ($effect)(c, v);
                        c.cycles += 3;
                        c.g[V0][0] = sx(v);
                        c.pc = r32(c, RA);
                        return;
                    }
                }
                fall_back(c, &$prev, $gen)
            }
        };
    }

    onmsg_gated!(
        onmsg_fake_strcmp,
        ONMSG_PREV_STRCMP,
        R_STRCMP,
        ee::s15::f_004165a8__generated
    );

    onmsg_gated!(
        onmsg_fake_is_blocked,
        ONMSG_PREV_IS_BLOCKED,
        R_IS_BLOCKED,
        ee::s07::f_002623b0__generated
    );

    onmsg_gated!(
        onmsg_fake_has_challenger,
        ONMSG_PREV_HAS_CHALLENGER,
        R_HAS_CHALLENGER,
        ee::s07::f_00263128__generated
    );

    onmsg_gated!(
        onmsg_fake_version_tag,
        ONMSG_PREV_VERSION_TAG,
        R_VERSION_TAG,
        ee::s06::f_00255a10__generated
    );

    onmsg_gated!(
        onmsg_fake_sendpriv,
        ONMSG_PREV_SENDPRIV,
        R_SENDPRIV,
        ee::s06::f_0025fb80__generated
    );

    onmsg_gated!(
        onmsg_fake_host,
        ONMSG_PREV_HOST,
        R_HOST,
        ee::s06::f_0025fa48__generated
    );

    onmsg_gated!(
        onmsg_fake_join,
        ONMSG_PREV_JOIN,
        R_JOIN,
        ee::s06::f_0025fad0__generated
    );

    onmsg_gated!(
        onmsg_fake_reset,
        ONMSG_PREV_RESET,
        R_RESET,
        ee::s06::f_0025f858__generated
    );

    onmsg_gated!(
        onmsg_fake_disconnect,
        ONMSG_PREV_DISCONNECT,
        R_DISCONNECT,
        ee::s06::f_0025b800__generated
    );

    onmsg_gated!(
        onmsg_fake_create,
        ONMSG_PREV_CREATE,
        R_CREATE,
        ee::s06::f_00260f80__generated
    );

    onmsg_gated!(
        onmsg_fake_isconn,
        ONMSG_PREV_ISCONN,
        R_ISCONN,
        ee::s06::f_00261460__generated
    );

    onmsg_gated!(
        onmsg_fake_reconn,
        ONMSG_PREV_RECONN,
        R_RECONN,
        ee::s06::f_002613c8__generated
    );

    onmsg_gated!(
        onmsg_fake_alloc,
        ONMSG_PREV_ALLOC,
        R_ALLOC,
        ee::s10::f_00317d70__generated
    );

    // The string fakes keep the C string pointer as the string's only word
    // (`cBXString_ctor_cstr`: `*a0 = a1`; `cBXString_ctor_copy`: `*a0 =
    // *a1`), so the strings `LobbyMan_PostChatEvent` stores show in RAM.
    onmsg_gated!(
        onmsg_fake_bxctor,
        ONMSG_PREV_BXCTOR,
        R_BXCTOR,
        ee::s10::f_003182d8__generated,
        |c: &mut Cpu, _: u32| {
            let (at, text) = (r32(c, A0), r32(c, A1));
            c.bus.write32(at, text);
        }
    );

    onmsg_gated!(
        onmsg_fake_bxcopy,
        ONMSG_PREV_BXCOPY,
        R_BXCOPY,
        ee::s10::f_00317fe8__generated,
        |c: &mut Cpu, _: u32| {
            let (at, from) = (r32(c, A0), r32(c, A1));
            let text = c.bus.read32(from);
            c.bus.write32(at, text);
        }
    );

    // `cBXString_OpPlusStrCStr` leaves its result string in `*a0`.
    onmsg_gated!(
        onmsg_fake_bxop,
        ONMSG_PREV_BXOP,
        R_BXOP,
        ee::s10::f_00318630__generated,
        |c: &mut Cpu, v: u32| {
            let at = r32(c, A0);
            c.bus.write32(at, v);
        }
    );

    onmsg_gated!(
        onmsg_fake_bxdtor,
        ONMSG_PREV_BXDTOR,
        R_BXDTOR,
        ee::s10::f_00318260__generated
    );

    onmsg_gated!(
        onmsg_fake_on_challenge,
        ONMSG_PREV_ON_CHALLENGE,
        R_ON_CHALLENGE,
        ee::s07::f_00262af0__generated,
        |c: &mut Cpu, _: u32| {
            c.bus.write32(ONMSG_ARGS, c.g[A0][0] as u32);
            c.bus.write32(ONMSG_ARGS + 4, c.g[A1][0] as u32);
            c.bus.write32(ONMSG_ARGS + 8, c.g[A2][0] as u32);
            c.bus.write32(ONMSG_ARGS + 12, c.g[A3][0] as u32);
            c.bus.write32(ONMSG_ARGS + 16, c.g[T0][0] as u32);
            c.bus.write32(ONMSG_ARGS + 20, c.g[T1][0] as u32);
            c.bus.write32(ONMSG_ARGS + 24, c.g[T2][0] as u32);
            c.bus.write32(ONMSG_ARGS + 28, c.g[T3][0] as u32);
        }
    );

    onmsg_gated!(
        onmsg_fake_remove_challenger,
        ONMSG_PREV_REMOVE_CHALLENGER,
        R_REMOVE_CHALLENGER,
        ee::s07::f_00263018__generated
    );

    pub(crate) fn onmsg_install() {
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_004165A8),
            onmsg_fake_strcmp,
            &ONMSG_PREV_STRCMP,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_002623B0),
            onmsg_fake_is_blocked,
            &ONMSG_PREV_IS_BLOCKED,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00263128),
            onmsg_fake_has_challenger,
            &ONMSG_PREV_HAS_CHALLENGER,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_00255A10),
            onmsg_fake_version_tag,
            &ONMSG_PREV_VERSION_TAG,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025FB80),
            onmsg_fake_sendpriv,
            &ONMSG_PREV_SENDPRIV,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025FA48),
            onmsg_fake_host,
            &ONMSG_PREV_HOST,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025FAD0),
            onmsg_fake_join,
            &ONMSG_PREV_JOIN,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025F858),
            onmsg_fake_reset,
            &ONMSG_PREV_RESET,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025B800),
            onmsg_fake_disconnect,
            &ONMSG_PREV_DISCONNECT,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_00260F80),
            onmsg_fake_create,
            &ONMSG_PREV_CREATE,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_00261460),
            onmsg_fake_isconn,
            &ONMSG_PREV_ISCONN,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_002613C8),
            onmsg_fake_reconn,
            &ONMSG_PREV_RECONN,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            onmsg_fake_alloc,
            &ONMSG_PREV_ALLOC,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_003182D8),
            onmsg_fake_bxctor,
            &ONMSG_PREV_BXCTOR,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317FE8),
            onmsg_fake_bxcopy,
            &ONMSG_PREV_BXCOPY,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318630),
            onmsg_fake_bxop,
            &ONMSG_PREV_BXOP,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318260),
            onmsg_fake_bxdtor,
            &ONMSG_PREV_BXDTOR,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00262AF0),
            onmsg_fake_on_challenge,
            &ONMSG_PREV_ON_CHALLENGE,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00263018),
            onmsg_fake_remove_challenger,
            &ONMSG_PREV_REMOVE_CHALLENGER,
        );
    }

    pub(crate) const ONMSG_SELF: u32 = DATA + 0x1000;

    pub(crate) const ONMSG_MSG: u32 = DATA + 0x1800;

    pub(crate) const ONMSG_MGR: u32 = DATA + 0x2000;

    pub(crate) const ONMSG_HEAD: u32 = DATA + 0x3000;

    /// The message's tag record (`N=` sender, `T=` text).
    pub(crate) const ONMSG_TAGS: u32 = DATA + 0x4000;

    pub(crate) const ONMSG_PEER: u32 = DATA + 0x5000;

    /// Our version tag (what the faked `cCommSystem_GetVersionTag` returns).
    pub(crate) const ONMSG_VERSION: u32 = DATA + 0x6000;

    /// The string the faked `cBXString_OpPlusStrCStr` leaves in `*a0`.
    pub(crate) const ONMSG_CAST_TEXT: u32 = DATA + 0x6800;

    /// Log words for the args `BuddyMan_OnChallengeReceived` gets
    /// (a0-a3, t0-t3): the fake drops them, so without this the t1/t2/t3
    /// setup (`<` vs `==`/`>`/`<=`) is unobservable downstream.
    pub(crate) const ONMSG_ARGS: u32 = DATA + 0x7400;

    pub(crate) fn onmsg_results(c: &mut Cpu, cell: u32, results: &[u32]) {
        c.bus.write32(cell + 4, u32::MAX);
        for (i, v) in results.iter().enumerate() {
            c.bus.write32(cell + 8 + 4 * i as u32, *v);
        }
    }

    /// Machine for one scenario: the game image (the command, reply and
    /// format strings, the tag parser's tables), game gp, BELibrary dummy at
    /// gp-0x1f04, world at gp-0x848, lobby instance at gp-0xc8, comm system at
    /// gp-0x238, a self-linked list head at self+0xF0, the peer string behind
    /// self+0x98, the tag record behind msg+0xC and the whole 0x430-byte frame
    /// below `sp` filled with noise (so a dropped or misplaced store shows).
    pub(crate) fn onmsg_base(c: &mut Cpu, seed: u32) {
        onmsg_install();
        let mut r = Rng(0x259b_1000 ^ seed as u64);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;
        c.pc = 0x0025_9b10;
        c.g[RA][0] = crate::difftest::RA as u64;
        c.bus.write32(ONMSG_CTRL, ONMSG_MAGIC);
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x9000);
        c.bus.write32(GAME_GP - 0x848, DATA + 0x9800);
        c.bus
            .write32(GAME_GP.wrapping_add(LOBBY_INSTANCE_GP as u32), ONMSG_SELF);
        c.bus.write32(GAME_GP - NET_COMM_SYSTEM_GP, DATA + 0x2800);
        c.bus.write32(ONMSG_SELF + 0xf0, ONMSG_HEAD);
        c.bus.write32(ONMSG_HEAD, ONMSG_HEAD);
        c.bus.write32(ONMSG_HEAD + 4, ONMSG_HEAD);
        c.bus.write32(ONMSG_SELF + 0x98, ONMSG_PEER);
        c.bus.write32(ONMSG_MSG + 0xc, ONMSG_TAGS);
        put_cstr(c, ONMSG_VERSION, b"v3.1");
        put_cstr(c, ONMSG_CAST_TEXT, b"*broadcast* hello all");
        let frame = crate::difftest::SP - 0x430;
        for off in (0..0x430).step_by(4) {
            c.bus.write32(frame + off, r.next_u32());
        }
        for cell in ONMSG_CELLS {
            onmsg_results(c, cell, &[]);
        }
        onmsg_results(c, R_STRCMP, &[ONMSG_REAL; 16]);
        onmsg_results(c, R_VERSION_TAG, &[ONMSG_VERSION]);
        onmsg_results(c, R_BXOP, &[ONMSG_CAST_TEXT]);
        onmsg_results(
            c,
            R_ALLOC,
            &[DATA + 0x7000, DATA + 0x7100, DATA + 0x7200, DATA + 0x7300],
        );
        c.g[A0][0] = ONMSG_SELF as u64;
        c.g[A1][0] = ONMSG_MSG as u64;
    }

    /// Unwind targets of class 20 (`(cell, call index)`, chosen by
    /// `seed / 21 % 12`) along `challenge` -> `BuddyMan_OnChallengeReceived`
    /// with both getters reconnecting (targets 10 and 11: manager absent).
    pub(crate) const ONMSG_UNWINDS: [(u32, u32); 12] = [
        (R_STRCMP, 0),       // the command compare
        (R_VERSION_TAG, 0),  // cCommSystem_GetVersionTag
        (R_STRCMP, 1),       // the version compare
        (R_ISCONN, 0),       // getter 1 IsConnected
        (R_RECONN, 0),       // getter 1 Reconnect
        (R_IS_BLOCKED, 0),   // BuddyMan_IsBlocked
        (R_STRCMP, 2),       // the peer compare
        (R_ISCONN, 1),       // getter 2 IsConnected
        (R_RECONN, 1),       // getter 2 Reconnect
        (R_ON_CHALLENGE, 0), // BuddyMan_OnChallengeReceived
        (R_CREATE, 0),       // getter 1 Create
        (R_DISCONNECT, 1),   // getter 2 Disconnect
    ];

    /// One `LobbyMan_OnMessage` scenario. Steering is independent seed
    /// digits: `sc = seed % 21` the path class (table below), `a = seed / 21
    /// % 2` its sub-arm, `m = seed / 42 % 3` the first getter (0 manager
    /// present and connected, 1 present and not connected, 2 absent),
    /// `n = seed / 126 % 2` the second getter's `IsConnected` answer,
    /// `e = seed / 252 % 2` `HasChallenger` and whether the 8th parsed int
    /// (the flag `OnChallengeReceived` gets) is non-zero, `p = seed / 504 % 2`
    /// whether `abortChal`'s sender is our peer (as "ALICE": strcasecmp);
    /// `e` and `p` also pick which of the other flag ints are zero.
    /// All compares are real (strcmp, strcasecmp, the tag parser, sscanf over
    /// the record's text); only the callees' answers above are forced.
    ///
    /// | sc | path |
    /// |---|---|
    /// | 0 / 1 / 2 | kind 0x1000 (below chat), 0x90000000 (negative: signed), above chat but not priv |
    /// | 3 | chat, blocked = a, getter m |
    /// | 4 | cast |
    /// | 5 / 6 | priv, flag 0x200000 exit / no 0x40000000 exit (a: other bits) |
    /// | 7 | challenge, version differs: badversion |
    /// | 8 | challenge, blocked: ignore (getter m) |
    /// | 9 | challenge, state 0x16, sender = peer: CancelChallenge |
    /// | 10 | challenge, a=0 state 0x16 other peer / a=1 state 3: getter m, getter 2 (n), OnChallengeReceived (flag e) |
    /// | 11 | lockChal, state 0x16: a=0 host / a=1 other peer: abortChal reply |
    /// | 12 | lockChal, state 0x17: join |
    /// | 13 | lockChal, state 3 / 0x18: abortChal reply |
    /// | 14 | decline, state 0x16 (to 1) / 3 |
    /// | 15 | abortChal, state 0x18 / 3; HasChallenger e (getter 2 n), peer p |
    /// | 16 | abortChal, state 0x16 / 0x17; HasChallenger e (getter 2 n), peer p |
    /// | 17 / 18 | ignore / badversion, state 0x16 (to 1) / 3 |
    /// | 19 | an unknown command |
    /// | 20 | class 10's path with a faked callee unwinding (`ONMSG_UNWINDS`) |
    pub(crate) fn onmsg_scenario(c: &mut Cpu, seed: u32) {
        onmsg_base(c, seed);
        let sc = seed % 21;
        let a = seed / 21 % 2;
        let m = seed / 42 % 3;
        let n = seed / 126 % 2;
        let e = seed / 252 % 2;
        let p = seed / 504 % 2;
        let kind: u32 = match sc {
            0 => 0x1000,
            1 => 0x9000_0000,
            2 => 0x7072_6977,
            3 => 0x6368_6174, // "chat"
            4 => 0x6361_7374, // "cast"
            _ => 0x7072_6976, // "priv"
        };
        c.bus.write32(ONMSG_MSG + 4, kind);
        let flags = match (sc, a) {
            (5, 0) => 0x4020_0000,
            (5, _) => 0x0020_0000,
            (6, 0) => 0,
            (6, _) => 0x8000_0001,
            _ => 0x4000_0000,
        };
        c.bus.write32(ONMSG_MSG + 8, flags);
        let (cmd, state) = match (sc, a) {
            (7 | 8, _) => ("challenge", 3),
            (9 | 20, _) | (10, 0) => ("challenge", 0x16),
            (10, _) => ("challenge", 3),
            (11, _) => ("lockChal", 0x16),
            (12, _) => ("lockChal", 0x17),
            (13, 0) => ("lockChal", 3),
            (13, _) => ("lockChal", 0x18),
            (14, 0) => ("decline", 0x16),
            (14, _) => ("decline", 3),
            (15, 0) => ("abortChal", 0x18),
            (15, _) => ("abortChal", 3),
            (16, 0) => ("abortChal", 0x16),
            (16, _) => ("abortChal", 0x17),
            (17, 0) => ("ignore", 0x16),
            (17, _) => ("ignore", 3),
            (18, 0) => ("badversion", 0x16),
            (18, _) => ("badversion", 3),
            (19, _) => ("challenged", 0x16),
            _ => ("hello", 0x16),
        };
        c.bus.write32(ONMSG_SELF, state);
        let peer: &[u8] = match (sc, a) {
            (9, _) | (11, 0) => b"alice",
            (15 | 16, _) if p == 1 => b"ALICE",
            _ => b"bob",
        };
        put_cstr(c, ONMSG_PEER, peer);
        // The text: command, eight ints, version tag, four ints. Fixed digits
        // (sscanf's cost varies with them), with zero/non-zero from `e` and
        // `p` in the four ints `OnChallengeReceived` gets as flags.
        let mut ints = [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 1, 2, 3];
        if p == 0 {
            ints[3] = 0;
        }
        if e == 1 {
            ints[4] = 0;
        }
        if e == 0 {
            ints[5] = 0;
            ints[7] = 0;
        }
        if sc == 20 {
            // Two digits: keeps class 20's totals apart from the others'.
            ints[0] = 10;
        }
        let version = if sc == 7 { "v2.0" } else { "v3.1" };
        let i = ints.map(|v| v.to_string());
        let text = format!(
            "{cmd} {} {} {} {} {} {} {} {} {version} {} {} {} {}",
            i[0], i[1], i[2], i[3], i[4], i[5], i[6], i[7], i[8], i[9], i[10], i[11]
        );
        put_cstr(c, ONMSG_TAGS, format!("N=alice\nT=\"{text}\"\n").as_bytes());
        // Callee answers.
        let blocked = match sc {
            3 => a,
            8 => 1,
            _ => 0,
        };
        onmsg_results(c, R_IS_BLOCKED, &[blocked]);
        onmsg_results(c, R_HAS_CHALLENGER, &[e]);
        let (present, connected) = match sc {
            20 => (seed / 21 % 12 < 10, [0, 0]),
            _ => (m != 2, [(m != 1) as u32, n]),
        };
        c.bus.write32(
            GAME_GP.wrapping_add(BUDDY_MAN_GP as u32),
            if present { ONMSG_MGR } else { 0 },
        );
        onmsg_results(c, R_ISCONN, &connected);
        if sc == 20 {
            let (cell, idx) = ONMSG_UNWINDS[(seed / 21 % 12) as usize];
            c.bus.write32(cell + 4, idx);
        }
    }

    /// Cycle totals of named arms of `onmsg_scenario` (the digits are
    /// `(a, m, n, e, p)`; each total is unique to its class unless noted).
    /// The `priv` totals include the real sscanf over the fixed text.
    pub(crate) const ONMSG_PATHS: &[u64] = &[
        1028,  // 0 and 1: below "chat" (0x1000, and the negative kind: signed)
        1026,  // 2: above "chat", not "priv"
        1040,  // 3: chat, blocked
        1051,  // 3: chat, blocked, manager absent: Create, Disconnect
        1138,  // 3: chat posted
        1144,  // 3: chat posted after a Reconnect
        1152,  // 4: cast
        1030,  // 5: priv, 0x200000 exit
        1034,  // 6: priv, no-0x40000000 exit
        11321, // 7: challenge, version differs: badversion
        11365, // 8: challenge, blocked: ignore
        11376, // 8: the same, manager absent
        11552, // 9: challenge, state 0x16, peer: CancelChallenge (getter reconnects)
        11557, // 9: the same, manager absent
        11450, // 10: OnChallengeReceived, state 0x16 other peer, getter 2 connected, flag set
        11456, // 10: the same, getter 2 reconnects
        11473, // 10: manager absent (getter 2 creates and disconnects), flag 0
        11481, // 10: manager absent, flag set
        11400, // 10: state 3, flag 0
        11341, // 11: lockChal, state 0x16, peer: host
        11300, // 11: lockChal, state 0x16, other peer: abortChal reply
        11253, // 12: lockChal, state 0x17: join
        11254, // 13: lockChal, state 3: abortChal reply
        11202, // 14: decline, state 0x16 -> 1
        11200, // 14: decline, state 3 kept
        11474, // 15: abortChal, 0x18, other peer: no post
        11636, // 15: abortChal, 0x18, peer: ResetChalState, post
        11501, // 15: HasChallenger: getter 2 reconnects, RemoveChallenger
        11495, // 15: HasChallenger, getter 2 connected
        11517, // 15: HasChallenger, manager absent at both getters
        11631, // 15: abortChal, state 3: post
        11484, // 16: abortChal, 0x16, other peer: no post
        11635, // 16: abortChal, 0x16, peer: state 1, post
        11301, // 17: ignore, state 0x16 -> 1
        11299, // 17: ignore, state 3 kept
        11573, // 18: badversion, state 0x16 -> 1
        11571, // 18: badversion, state 3 kept
        11525, // 19: unknown command
        11223, // 20: unwind at the command strcmp
        11355, // 20: unwind at cCommSystem_GetVersionTag
        11358, // 20: unwind at the version strcmp
        11440, // 20: unwind at getter 1 IsConnected
        11446, // 20: unwind at getter 1 Reconnect
        11455, // 20: unwind at BuddyMan_IsBlocked
        11513, // 20: unwind at getter 2 IsConnected
        11519, // 20: unwind at getter 2 Reconnect
        11556, // 20: unwind at BuddyMan_OnChallengeReceived
        11438, // 20: unwind at getter 1 Create
        11548, // 20: unwind at getter 2 Disconnect
    ];

    /// Every class, sub-arm and getter case of `onmsg_scenario`, crossed
    /// (1008 seeds = 21 * 2 * 3 * 2 * 2 * 2), compared in two halves to keep
    /// each test short: this one the first peer digit (`p` 0, seeds 0..504).
    #[test]
    fn lobby_man_on_message_matches() {
        check(
            ee::s06::f_00259b10__generated,
            lobby_man_on_message,
            504,
            &onmsg_scenario,
        );
    }

    /// The second half of [`lobby_man_on_message_matches`] (`p` 1, seeds
    /// 504..1008).
    #[test]
    fn lobby_man_on_message_peer_matches() {
        check(
            ee::s06::f_00259b10__generated,
            lobby_man_on_message,
            504,
            &|c, seed| onmsg_scenario(c, seed + 504),
        );
    }

    /// Every arm total of [`ONMSG_PATHS`] is taken over the 1008 seeds.
    #[test]
    fn lobby_man_on_message_paths() {
        crate::difftest::require_paths(
            ee::s06::f_00259b10__generated,
            1008,
            ONMSG_PATHS,
            &onmsg_scenario,
        );
    }

    pub(crate) const LOBBY_SELF: u32 = DATA + 0x1000;

    pub(crate) const LOBBY_HEAD: u32 = DATA + 0x1800;

    pub(crate) const GAME_START_MSG: u32 = DATA + 0x2000;

    pub(crate) const GAME_START_RECORD: u32 = DATA + 0x3000;

    driven!(gen_lobby_man_ctor, ee::s06::f_002594d0__generated);

    driven!(gen_lobby_man_dtor, ee::s06::f_00259628__generated);

    /// Tag-parser tables (stand-ins copied from the tags unit's fixture):
    /// the class table at 0x4964c0 and the hex tables at 0x4961c0/0x4962c0.
    pub(crate) fn tables(c: &mut Cpu) {
        c.bus.write8(0x004a_4a70, b'\n');
        for i in 0..256u32 {
            let cls = if (b'a'..=b'z').contains(&(i as u8))
                || (b'A'..=b'Z').contains(&(i as u8))
                || (b'0'..=b'9').contains(&(i as u8))
                || i == b'_' as u32
                || i == b'-' as u32
                || i == b'.' as u32
            {
                2
            } else if i == b'=' as u32 || i == b':' as u32 {
                1
            } else {
                0
            };
            c.bus.write8(0x0049_64c0 + i, cls);
            let v = (i as u8 as char).to_digit(16).unwrap_or(0) as u8;
            c.bus.write8(0x0049_61c0 + i, v << 4);
            c.bus.write8(0x0049_62c0 + i, v);
            c.bus
                .write8(0x0049_5fc0 + i, b"0123456789abcdef"[(i >> 4) as usize]);
            c.bus
                .write8(0x0049_60c0 + i, b"0123456789abcdef"[(i & 15) as usize]);
        }
    }

    /// Common machine: game gp, BELibrary dummy at gp-0x1f04, world at
    /// gp-0x848 (interface at +0x78, setup base at +0x7C), lobby instance
    /// at gp-0xC8, self-linked list head, pool/DLHeap allocator. With
    /// `image` the game image is loaded first (the tag tables, the
    /// case-fold table at 0x4963c0, tag names and formats, vtables), else
    /// the stand-in `tables` are written.
    pub(crate) fn lobby_fixture_base(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        entry: u32,
        image: bool,
    ) -> Rng {
        let mut r = Rng(salt ^ seed as u64);
        scramble(c, &mut r);
        if image {
            elf_image(c);
        }
        c.g[GP][0] = GAME_GP as u64;
        c.pc = entry;
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x9000);
        c.bus.write32(GAME_GP - 0x848, DATA + 0x9800);
        c.bus.write32(DATA + 0x9800 + 0x78, DATA + 0xa000);
        c.bus.write32(DATA + 0x9800 + 0x7c, DATA + 0xd000);
        c.bus.write32(GAME_GP - 0xc8, LOBBY_SELF);
        c.bus.write32(LOBBY_SELF + 0xf0, LOBBY_HEAD);
        c.bus.write32(LOBBY_HEAD, LOBBY_HEAD);
        c.bus.write32(LOBBY_HEAD + 4, LOBBY_HEAD);
        allocator(c);
        c.g[GP][0] = GAME_GP as u64;
        c.pc = entry;
        if !image {
            tables(c);
        }
        r
    }

    /// Rank texts at entry+0x28 and the rank the game's `l*` format decodes
    /// from each (hex digits, an optional leading '-').
    pub(crate) const RANK_TEXTS: [(&[u8], i32); 5] =
        [(b"9", 9), (b"2", 2), (b"1a", 0x1a), (b"-5", -5), (b"0", 0)];

    /// The two entries `a` (a2) and `b` (a3) for the rank comparators, their
    /// ranks from independent digits (`seed % 5`, `seed / 5 % 5`). The game
    /// image supplies the `l*` format at `LONG_LIST_FORMAT` and the hex table.
    /// The comparator's stack buffers start non-zero, so a decode that
    /// writes nothing still shows. Returns the two ranks.
    pub(crate) fn compare_rank_fixture(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        entry: u32,
    ) -> (i32, i32) {
        let mut r = lobby_fixture_base(c, seed, salt, entry, true);
        let a = DATA + 0x5000;
        let b = DATA + 0x5100;
        let (text_a, rank_a) = RANK_TEXTS[(seed % 5) as usize];
        let (text_b, rank_b) = RANK_TEXTS[(seed / 5 % 5) as usize];
        put_str(c, a + 0x28, text_a);
        put_str(c, b + 0x28, text_b);
        fill(c, &mut r, crate::difftest::SP - 0x50, 0x14);
        c.g[A2][0] = a as u64;
        c.g[A3][0] = b as u64;
        (rank_a, rank_b)
    }

    /// The generated comparator returns `expected(a, b)` on every seed (the
    /// decode really reads the ranks).
    pub(crate) fn compare_rank_decodes(
        generated: GuestFn,
        salt: u64,
        entry: u32,
        expected: fn(i32, i32) -> i32,
    ) {
        for seed in 0..25 {
            let mut c = crate::difftest::fresh();
            let (a, b) = compare_rank_fixture(&mut c, seed, salt, entry);
            crate::difftest::run_generated(&mut c, generated);
            assert_eq!(c.g[V0][0] as i32, expected(a, b), "seed {seed}");
        }
    }

    #[test]
    fn lobby_man_compare_rank_desc_matches() {
        check(
            ee::s06::f_00259400__generated,
            lobby_man_compare_rank_desc,
            25,
            &|c, seed| {
                compare_rank_fixture(c, seed, 0x2594_0000, 0x0025_9400);
            },
        );
        compare_rank_decodes(
            ee::s06::f_00259400__generated,
            0x2594_0000,
            0x0025_9400,
            |a, b| b.wrapping_sub(a),
        );
    }

    #[test]
    fn lobby_man_compare_rank_asc_matches() {
        check(
            ee::s06::f_00259468__generated,
            lobby_man_compare_rank_asc,
            25,
            &|c, seed| {
                compare_rank_fixture(c, seed, 0x2594_6800, 0x0025_9468);
            },
        );
        compare_rank_decodes(
            ee::s06::f_00259468__generated,
            0x2594_6800,
            0x0025_9468,
            |a, b| a.wrapping_sub(b),
        );
    }

    // ---- gated BE fakes for OnGameStart (gate: GAME_START_CTRL) ----
    pub(crate) const GAME_START_CTRL: u32 = DATA + 0xf_f000;

    /// Gate word for the OnGameStart fakes (the function's address).
    pub(crate) const GAME_START_MAGIC: u32 = 0x0025_a1d0;

    pub(crate) const R_BE: u32 = DATA + 0xf_f010;

    pub(crate) const R_IFACE: u32 = DATA + 0xf_f014;

    macro_rules! gated {
        ($name:ident, $prev:ident, $cell:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GAME_START_CTRL) == GAME_START_MAGIC {
                    c.cycles += 3;
                    c.g[V0][0] = sx(c.bus.read32($cell));
                    c.pc = r32(c, RA);
                    return;
                }
                crate::difftest::fakes::fall_back(c, &$prev, $gen)
            }
        };
    }

    /// Like `gated!`, and the fake charges `$per` cycles per unit of its
    /// argument (`a1 & 0x3f`), so each (event type, event) pair the
    /// OnGameStart kind arms pass has its own cycle total.
    macro_rules! gated_charge {
        ($name:ident, $prev:ident, $per:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GAME_START_CTRL) == GAME_START_MAGIC {
                    c.cycles += 3 + $per * (c.g[A1][0] & 0x3f);
                    c.g[V0][0] = sx(c.bus.read32(R_BE));
                    c.pc = r32(c, RA);
                    return;
                }
                crate::difftest::fakes::fall_back(c, &$prev, $gen)
            }
        };
    }

    gated!(
        fake_get_be_cell,
        PREV_GET_BE,
        R_BE,
        ee::s01::f_0014dc80__generated
    );

    gated!(
        fake_get_iface,
        PREV_GET_IFACE,
        R_IFACE,
        ee::s01::f_0014dd58__generated
    );

    gated_charge!(
        fake_set_event_type,
        PREV_SET_EVENT_TYPE,
        40,
        ee::s01::f_00144df0__generated
    );

    gated_charge!(
        fake_set_event,
        PREV_SET_EVENT,
        4,
        ee::s01::f_001451e8__generated
    );

    gated!(
        fake_set_ai,
        PREV_SET_AI,
        R_BE,
        ee::s01::f_00144d98__generated
    );

    pub(crate) fn install_game_start_fakes() {
        use crate::difftest::fakes::hook;
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            fake_get_be_cell,
            &PREV_GET_BE,
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            fake_get_iface,
            &PREV_GET_IFACE,
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00144DF0),
            fake_set_event_type,
            &PREV_SET_EVENT_TYPE,
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_001451E8),
            fake_set_event,
            &PREV_SET_EVENT,
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00144D98),
            fake_set_ai,
            &PREV_SET_AI,
        );
    }

    /// The comm system at gp-0x238: its first channel slot is taken, so
    /// `cCommSystem_CreateChannel` (from `Net_StartGameSetup` in the post
    /// block) returns -1 without opening a DirtySock channel.
    pub(crate) const LOBBY_COMM: u32 = DATA + 0xe_1000;

    /// The game setup `Net_GetGameSetup` returns (world+0x7C + 0xB5ABC).
    pub(crate) const GAME_START_SETUP: u32 = DATA + 0xd000 + 0xb_5abc;

    /// P2 (kind) texts for `seed % 6` and P1 (event) texts for
    /// `seed / 6 % 5` (14 and 16 in range, 13 and 17 out, none: empty).
    pub(crate) const GAME_START_KINDS: [&str; 6] = ["0", "1", "2", "3", "7", "-1"];

    pub(crate) const GAME_START_EVENTS: [Option<&str>; 5] =
        [Some("14"), Some("16"), Some("13"), Some("17"), None];

    /// OnGameStart: kind by `seed % 6`, event by `seed / 6 % 5`, state
    /// 0x18/0x14/9 by `seed / 30 % 3`, the AI flag by `seed / 90 % 2`,
    /// SELF == HOST (we host) by `seed / 180 % 2`, and the option word
    /// (0 vs `0xffff`) by `seed / 360 % 2`. The game image supplies
    /// the tag names, the case-fold table and the empty string; self starts
    /// non-zero except the fields the code reads.
    pub(crate) fn game_start_fixture(c: &mut Cpu, seed: u32) {
        install_game_start_fakes();
        let mut r = lobby_fixture_base(c, seed, 0x25a1_d000, 0x0025_a1d0, true);
        let kind = GAME_START_KINDS[(seed % 6) as usize];
        let event = GAME_START_EVENTS[(seed / 6 % 5) as usize];
        let state = [0x18, 0x14, 9][(seed / 30 % 3) as usize];
        let ai = seed / 90 % 2;
        let host = seed / 180 % 2 == 1;
        let (host_name, oppo) = if host {
            ("hero", "rival")
        } else {
            ("rival", "hero")
        };
        let mut record = format!(
            "NAME=race1\nSELF=hero\nHOST={host_name}\nOPPO={oppo}\nAUTH=key1\n\
             WHEN=1066000000\nP2={kind}\nFROM=10.0.0.2\nADDR=10.0.0.3\nSEED={}\n",
            1000 + seed
        );
        if let Some(e) = event {
            record.push_str(&format!("P1={e}\n"));
        }
        put_str(c, GAME_START_RECORD, record.as_bytes());
        for i in 0..0xc0u32 {
            c.bus.write32(LOBBY_SELF + i * 4, r.next_u32() | 1);
        }
        let empty = c.bus.read32(GAME_GP + 0xda0);
        for off in [0x88u32, 0x90, 0x94, 0x98, 0x9c] {
            c.bus.write32(LOBBY_SELF + off, empty);
        }
        c.bus.write32(LOBBY_SELF, state);
        c.bus.write32(LOBBY_SELF + 0xa4, 5);
        c.bus.write32(LOBBY_SELF + 0xf0, LOBBY_HEAD);
        c.bus.write32(LOBBY_SELF + 0xf4, 0);
        c.bus.write32(GAME_START_MSG + 0xc, GAME_START_RECORD);
        // Globals the configure and post blocks store to start non-zero.
        fill(c, &mut r, crate::state::race_setup::TRACK_INDEX.0, 1);
        fill(c, &mut r, GAME_GP - 0x1f38, 1);
        fill(c, &mut r, GAME_START_SETUP + 4, 4);
        c.bus.write32(GAME_START_SETUP, 0);
        c.bus.write32(GAME_GP - 0x238, LOBBY_COMM);
        c.bus.write32(LOBBY_COMM, 1);
        // Gated BE fakes: getBE -> DATA+0x9000, getInterface -> RI.
        let ri = DATA + 0xa800;
        let vt = DATA + 0xb000;
        c.bus.write32(ri + 0xc, vt);
        c.bus.write16(vt + 8, 0);
        c.bus.write32(vt + 0xc, 0x0014_06c0);
        c.bus.write32(GAME_START_CTRL, GAME_START_MAGIC);
        c.bus.write32(R_BE, DATA + 0x9000);
        c.bus.write32(R_IFACE, ri);
        c.bus.write32(GAME_START_AI_FLAG, ai);
        // A set option word on half the seeds (the `+0x18` address and the
        // `| 0x1c0` bits matter); the all-clear case runs on the rest.
        c.bus.write32(
            BE_OPTION_STATE + 0x18,
            if seed / 360 % 2 == 0 { 0 } else { 0xffff },
        );
        c.g[A0][0] = LOBBY_SELF as u64;
        c.g[A1][0] = GAME_START_MSG as u64;
    }

    /// Did the run post the kind-0xEF event (a node linked at the list tail)?
    pub(crate) fn game_start_posted(c: &mut Cpu) -> bool {
        let node = c.bus.read32(LOBBY_HEAD + 4);
        if node == LOBBY_HEAD {
            return false;
        }
        let event = c.bus.read32(node + 8);
        c.bus.read32(event) == 0xef
    }

    /// OnGameStart cycle totals, each one arm (digits as in
    /// `game_start_fixture`; state 0x18, no AI riders and hosting unless
    /// said). The event-type and event fakes charge by argument, so kinds 1
    /// and 2, or 3 and negative, differ although their blocks cost the same.
    pub(crate) const GAME_START_PATHS: &[u64] = &[
        14179, // kind 0, event 14: type 5, event 4
        13963, // kind 0, event 13: type 0, event 0
        14219, // kind 1, event 14: type 6, event 5
        14003, // kind 1, event 13: type 1, event 1
        14087, // kind 2: type 3, event 2
        14052, // kind 3: type 2, event 3
        13990, // kind 7: type 0, event 7
        14250, // kind -1: type 0, event -1
        13710, // no P1 (empty text): no race configuration
        14182, // kind 0, event 14, state 0x14
        14196, // kind 0, event 14, AI riders
        14184, // kind 0, event 14, not the host
        12011, // state 9: abort (P1 present)
        11823, // state 9: abort (no P1)
    ];

    #[test]
    fn lobby_man_on_game_start_matches() {
        check_paths(
            ee::s06::f_0025a1d0__generated,
            lobby_man_on_game_start,
            720,
            GAME_START_PATHS,
            &game_start_fixture,
        );
    }

    /// The post block runs to the end (the kind-0xEF node is linked) on
    /// every state-0x18/0x14 seed.
    #[test]
    fn lobby_man_on_game_start_posts_to_end_matches() {
        for seed in (0..720).filter(|s| s / 30 % 3 != 2) {
            let mut c = crate::difftest::fresh();
            game_start_fixture(&mut c, seed);
            crate::difftest::run_generated(&mut c, ee::s06::f_0025a1d0__generated);
            assert!(game_start_posted(&mut c), "seed {seed}: no 0xEF event");
        }
    }

    /// `STRCMP(SELF, HOST) == +1`: with HOST one apart ("heqo"), the `< 1`
    /// boundary is tried (the fixture's own names only give 0 or far below).
    /// Seeds 180/181: the first hosting pair (kind 0/1, event 14,
    /// state 0x18, no AI riders).
    #[test]
    fn lobby_man_on_game_start_host_name_plus_one_matches() {
        crate::difftest::check(
            ee::s06::f_0025a1d0__generated,
            lobby_man_on_game_start,
            2,
            &|c, seed| {
                game_start_fixture(c, [180, 181][seed as usize]);
                // The STRCMP result is only observed down the configured
                // path: force the option word set (the fixture leaves it
                // clear on these seeds).
                c.bus.write32(BE_OPTION_STATE + 0x18, 0xffff);
                // Patch the HOST= value ("hero") to "heqo" by searching the
                // record instead of trusting a fixed offset.
                let record = GAME_START_RECORD;
                let mut off = 0u32;
                while !(c.bus.read8(record + off) == b'H'
                    && c.bus.read8(record + off + 1) == b'O'
                    && c.bus.read8(record + off + 2) == b'S'
                    && c.bus.read8(record + off + 3) == b'T'
                    && c.bus.read8(record + off + 4) == b'=')
                {
                    off += 1;
                    assert!(off < 64, "HOST= not found");
                }
                assert_eq!(c.bus.read8(record + off + 7), b'r');
                c.bus.write8(record + off + 7, b'q');
            },
        );
    }
    /// Gate word all of this module's fakes check in the machine's RAM.
    pub(crate) const LOBBY_RIG_CTRL: u32 = DATA + 0x30_0000;

    /// Magic value arming the fakes for this module's machines.
    pub(crate) const LOBBY_RIG_MAGIC: u32 = 0x4741_5447;

    /// Mailbox area: forced `v0` per faked callee address.
    pub(crate) const LOBBY_RIG_MAIL: u32 = DATA + 0x31_0000;

    /// Mailbox cell forcing the result of the callee at `addr`.
    pub(crate) fn lobbyrig_mail(addr: u32) -> u32 {
        LOBBY_RIG_MAIL + (addr & 0xfff)
    }

    macro_rules! lobbyrig_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(LOBBY_RIG_CTRL) != LOBBY_RIG_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake_call(c, $addr);
                    if c.pc == ra {
                        c.g[V0][0] = c.bus.read32(lobbyrig_mail($addr)) as u64;
                    }
                }
            )*
            pub(crate) fn lobbyrig_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }
    lobbyrig_fakes!(
        (
            lobbyrig_fake_uistate_find_state,
            LOBBY_RIG_PREV_UISTATE_FIND_STATE,
            ee::s13::OVERRIDE_0039F9D8,
            ee::s13::f_0039f9d8__generated,
            0x0039_f9d8
        ),
        (
            lobbyrig_fake_be_get_instance,
            LOBBY_RIG_PREV_BE_GET_INSTANCE,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            lobbyrig_fake_get_character_by_slot,
            LOBBY_RIG_PREV_GET_CHARACTER_BY_SLOT,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x0014_7488
        ),
        (
            lobbyrig_fake_set_net_string_a,
            LOBBY_RIG_PREV_SET_NET_STRING_A,
            ee::s01::OVERRIDE_0014EBB8,
            ee::s01::f_0014ebb8__generated,
            0x0014_ebb8
        ),
        (
            lobbyrig_fake_set_net_string_b,
            LOBBY_RIG_PREV_SET_NET_STRING_B,
            ee::s01::OVERRIDE_0014EBD8,
            ee::s01::f_0014ebd8__generated,
            0x0014_ebd8
        ),
        (
            lobbyrig_fake_start_game_setup,
            LOBBY_RIG_PREV_START_GAME_SETUP,
            ee::s07::OVERRIDE_002639E0,
            ee::s07::f_002639e0__generated,
            0x0026_39e0
        ),
        (
            lobbyrig_fake_on_user_stats_reply,
            LOBBY_RIG_PREV_ON_USER_STATS_REPLY,
            ee::s06::OVERRIDE_0025EB00,
            ee::s06::f_0025eb00__generated,
            0x0025_eb00
        ),
        (
            lobbyrig_fake_ea_mem_alloc_named,
            LOBBY_RIG_PREV_EA_MEM_ALLOC_NAMED,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            lobbyrig_fake_ea_mem_free,
            LOBBY_RIG_PREV_EA_MEM_FREE,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            lobbyrig_fake_builtin_delete,
            LOBBY_RIG_PREV_BUILTIN_DELETE,
            ee::s10::OVERRIDE_00317E50,
            ee::s10::f_00317e50__generated,
            0x0031_7e50
        ),
        (
            lobbyrig_fake_bxstring_dtor,
            LOBBY_RIG_PREV_BXSTRING_DTOR,
            ee::s10::OVERRIDE_00318260,
            ee::s10::f_00318260__generated,
            0x0031_8260
        ),
        (
            lobbyrig_fake_uilist_first,
            LOBBY_RIG_PREV_UILIST_FIRST,
            ee::s13::OVERRIDE_0039FAE8,
            ee::s13::f_0039fae8__generated,
            0x0039_fae8
        ),
        (
            lobbyrig_fake_net_event_dtor,
            LOBBY_RIG_PREV_NET_EVENT_DTOR,
            ee::s07::OVERRIDE_00267E18,
            ee::s07::f_00267e18__generated,
            0x0026_7e18
        ),
        (
            lobbyrig_fake_static_init,
            LOBBY_RIG_PREV_STATIC_INIT,
            ee::s07::OVERRIDE_00267468,
            ee::s07::f_00267468__generated,
            0x0026_7468
        ),
    );

    /// `UStr_Copy` bounded like the real thing: the source is a miss-hook
    /// result pointing into the test data area, so copy at most 255 bytes
    /// up to the NUL. The call arguments come from the harness log: the
    /// hook scrambles `a0`-`a3` (see `difftest/fakes.rs`), so reading them
    /// after `fake_call` would copy between two garbage addresses.
    pub(crate) static LOBBY_RIG_PREV_USTR_COPY: AtomicUsize = AtomicUsize::new(0);

    /// Log slot holding the low word of GPR `r` for the most recent fake
    /// call (each entry is `0x220` bytes; GPR `r`'s low word sits at
    /// `+0x10 + 16 * r`).
    pub(crate) fn lobbyrig_logged_arg(c: &mut Cpu, r: usize) -> u32 {
        let n = c.bus.read32(fakes::LOG_COUNT).wrapping_sub(1);
        c.bus
            .read32(fakes::LOG_START + 0x220 * n + 0x10 + 16 * r as u32)
    }

    pub(crate) fn lobbyrig_fake_ustr_copy(c: &mut Cpu) {
        if c.bus.read32(LOBBY_RIG_CTRL) != LOBBY_RIG_MAGIC {
            return fakes::fall_back(c, &LOBBY_RIG_PREV_USTR_COPY, ee::s08::f_002c2508__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, 0x002c_2508);
        if c.pc != ra {
            return;
        }
        let (mut dst, mut src) = (lobbyrig_logged_arg(c, A0), lobbyrig_logged_arg(c, A1));
        for _ in 0..256 {
            let b = c.lbu(src);
            c.sb(dst, b);
            if b == 0 {
                break;
            }
            dst = dst.wrapping_add(1);
            src = src.wrapping_add(1);
        }
        c.g[V0][0] = c.g[A0][0];
    }

    /// `BE_GetInterface`: interface 1 is the player interface, anything
    /// else the race interface. The index comes from the harness log (see
    /// `lobbyrig_logged_arg`): after `fake_call` `a1` is scrambled, so the
    /// old test could never see index 1 and a port that swapped the two
    /// interfaces would still pass.
    pub(crate) static LOBBY_RIG_PREV_BE_GET_INTERFACE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn lobbyrig_fake_be_get_interface(c: &mut Cpu) {
        if c.bus.read32(LOBBY_RIG_CTRL) != LOBBY_RIG_MAGIC {
            return fakes::fall_back(
                c,
                &LOBBY_RIG_PREV_BE_GET_INTERFACE,
                ee::s01::f_0014dd58__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, 0x0014_dd58);
        if c.pc == ra {
            c.g[V0][0] = if lobbyrig_logged_arg(c, A1) == 1 {
                LOBBY_RIG_PI as u64
            } else {
                LOBBY_RIG_RI as u64
            };
        }
    }

    /// Player interface block handed out by the `BE_GetInterface` fake.
    pub(crate) const LOBBY_RIG_PI: u32 = DATA + 0x1_4000;

    /// Race interface block handed out by the `BE_GetInterface` fake.
    pub(crate) const LOBBY_RIG_RI: u32 = DATA + 0x1_5000;

    /// Arm this module's fakes for the machine `c` (both diff sides get
    /// their own machine, so the gate is per-machine).
    pub(crate) fn lobbyrig_arm(c: &mut Cpu) {
        lobbyrig_install_fakes();
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2508),
            lobbyrig_fake_ustr_copy,
            &LOBBY_RIG_PREV_USTR_COPY,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            lobbyrig_fake_be_get_interface,
            &LOBBY_RIG_PREV_BE_GET_INTERFACE,
        );
        c.bus.write32(LOBBY_RIG_CTRL, LOBBY_RIG_MAGIC);
    }

    // ------------------------------------------------------------------
    // `LobbyMan_SetupNetRace` (0x259098).

    // ------------------------------------------------------------------
    // `LobbyMan_ForwardEventToUI` (0x259230).

    // ------------------------------------------------------------------
    // `LobbyMan_InitStringFields` (0x268890).

    driven!(gen_init_string_fields, ee::s07::f_00268890__generated);

    // ------------------------------------------------------------------
    // `BuddyMan_dtor` (0x2689b8).

    // ------------------------------------------------------------------
    // `LobbyMan_OnUserStatsReply_Thunk` (0x268e50).

    use ssx3_ee_rt::cpu::sx;
}
