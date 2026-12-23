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
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::gp_7 as gp_11;

pub(crate) use crate::game::fe::feasyncfile::gpa;

pub(crate) use crate::game::fe::fepopupmisc::lw_2;
pub(crate) use crate::game::fe::fepopupmisc::p_2 as p_4;
pub(crate) use crate::game::fe::fepopupmisc::sw as sw_2;
pub(crate) use crate::game::fe::festatetrophyroom::r;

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
        0x0026_3128,
        buddy_man_has_challenger,
        "BuddyMan_HasChallenger",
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
    (0x0026_42b8, c_setup_man_update, "cSetupMan_Update"),
    (0x0026_4be8, c_setup_man_send_packet, "cSetupMan_SendPacket"),
    (
        0x0026_5a68,
        c_shared_login_man_update,
        "cSharedLoginMan_Update",
    ),
    (0x0025_9b10, lobby_man_on_message, "LobbyMan_OnMessage"),
    (
        0x0025_ab40,
        lobby_man_post_chat_event,
        "LobbyMan_PostChatEvent",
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

    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::be::beintmission::callee::BE_LIBRARY_GET_INTERFACE;
    pub(crate) use crate::game::be::beintmission::callee::BUDDY_MAN_GET_ROSTER_ENTRY;

    pub(crate) use crate::game::bx::bxstringctor::callee::EA_MEM_ALLOC_NAMED;

    pub(crate) use crate::game::fe::feasyncfile::callee::C_COMM_SYSTEM_CHANNEL_SEND;

    pub(crate) use crate::game::fe::feasyncfile::callee::LOBBY_MAN_SEND_DECLINE;

    pub(crate) use crate::game::fe::feasyncfile::callee::STRCMP;

    pub(crate) use crate::game::movie::movieplayer::callee::TAG_FIELD_GET_STRING;

    pub(crate) use crate::game::sound::bankmonitor::callee::MEMCARD_REQUEST_GET_INFO_NOW;
    pub(crate) use crate::game::sound::bankmonitor::callee::SLOGIN_MC_GET_PORT_SLOT;
    pub(crate) use crate::game::sound::bankmonitor::callee::STR_CASE_CMP;

    pub const LOBBY_LIST_VISIBLE_COUNT: Callee = Callee {
        addr: 0x003e_e558,
        f: ee::s14::Lobby_ListGetVisibleCount,
    };

    pub const LOBBY_LIST_GET_AT: Callee = Callee {
        addr: 0x003e_e560,
        f: ee::s14::Lobby_ListGetAt,
    };

    pub const BUDDY_IS_TEMP_AT: Callee = Callee {
        addr: 0x0026_2400,
        f: ee::s07::BuddyMan_IsTempAt,
    };

    pub const SCRIPT_LIST_ADD: Callee = Callee {
        addr: 0x0027_5dd8,
        f: ee::s07::ScriptList_Add,
    };

    pub const EA_MEM_ALLOC: Callee = Callee {
        addr: 0x0031_7d70,
        f: ee::s10::f_00317d70,
    };

    pub const CSETUP_MAN_SEND_PACKET: Callee = Callee {
        addr: 0x0026_4be8,
        f: ee::s07::f_00264be8,
    };

    pub const MC_MANAGER_REQUEST_CARD_INFO: Callee = Callee {
        addr: 0x0023_fb20,
        f: ee::s06::f_0023fb20,
    };

    pub const NET_FE_STATE_ON_CHILD_EVENT_2: Callee = Callee {
        addr: 0x001a_97b8,
        f: ee::s03::NetFEState_OnChildEvent,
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

    pub const LOBBY_MAN_DISCONNECT: Callee = Callee {
        addr: 0x0025_b800,
        f: ee::s06::f_0025b800,
    };

    pub const EA_MEM_ALLOC_NAMED_2: u32 = 0x0031_7d70;

    // s03

    // s04
    pub const KEYBOARD_POPUP_UPDATE_CURSOR: Callee = Callee {
        addr: 0x001c_cc30,
        f: ee::s04::f_001ccc30,
    };

    // s05

    // s06

    // s07

    // s08

    pub const C_PS2_MEM_CARD_GET_SAVE_NAME: Callee = Callee {
        addr: 0x002c_54d0,
        f: ee::s08::f_002c54d0,
    };

    pub const C_PS2_MEM_CARD_REQUEST_READ_SAVE: Callee = Callee {
        addr: 0x002c_4788,
        f: ee::s08::f_002c4788,
    };

    // s09

    // s10

    // Fixed cross-shard `call_indirect` targets.

    pub const UI_STATE_ON_ACTIVATE: u32 = 0x0039_e4c0;

    pub const C_BX_STRING_DTOR: u32 = 0x0031_8260;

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

    // Audio speech helpers.

    // Network teardown.

    // Text layout helpers for the popup description.

    // Rider reset transition effect.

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

    /// `BuddyMan_IsBlocked` through the function table.
    pub const BUDDY_MAN_IS_BLOCKED: u32 = 0x0026_23b0;

    pub const TAG_FIELD_GET_STRING_UNESCAPED: Callee = Callee {
        addr: 0x0025_9310,
        f: ee::s06::TagFieldGetStringUnescaped,
    };

    pub const LOBBY_MAN_RESET_CHAL_STATE: Callee = Callee {
        addr: 0x0025_f858,
        f: ee::s06::LobbyMan_ResetChalState,
    };

    pub const LOBBY_MAN_SEND_PRIVATE_MESSAGE: Callee = Callee {
        addr: 0x0025_fb80,
        f: ee::s06::LobbyMan_SendPrivateMessage,
    };

    pub const C_COMM_SYSTEM_GET_VERSION_TAG: Callee = Callee {
        addr: 0x0025_5a10,
        f: ee::s06::cCommSystem_GetVersionTag,
    };

    pub const C_BX_STRING_CTOR_CSTR: Callee = Callee {
        addr: 0x0031_82d8,
        f: ee::s10::f_003182d8,
    };

    /// `cBXString` constructor from a C string (0x317fe8).
    pub const C_BX_STRING_CTOR_COPY: Callee = Callee {
        addr: 0x0031_7fe8,
        f: ee::s10::f_00317fe8,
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
}

// ---------------------------------------------------------------------------
// Buddy list.

pub(crate) mod usbkb {}

pub(crate) mod usbk {}

pub(crate) mod usb_kb {}

pub(crate) mod table {}

pub(crate) mod addr {}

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

// ---------------------------------------------------------------------------
// Lobby.

// ---------------------------------------------------------------------------
// Singletons: destroy.

// ---------------------------------------------------------------------------
// Shared login manager: memory-card requests (one wrapper per request code).

// ---------------------------------------------------------------------------
// Shared login manager: card slots (virtual getters on the login object at_3
// `*(gp + 0x2e8)`).

// ---------------------------------------------------------------------------
// Deleting destructors.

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

// ---------------------------------------------------------------------------
// Lobby manager.

// ---------------------------------------------------------------------------
// Login and voice managers.

// ---------------------------------------------------------------------------
// Lobby.

/// `D_004A3028`: the lobby instance; `D_004A2EEC`: the game comm object.
pub(crate) const LOBBY_INSTANCE_GP: i32 = -0xc8;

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

// ---------------------------------------------------------------------------
// Network events.

// ---------------------------------------------------------------------------
// Net / lobby / UI.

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

// ---------------------------------------------------------------------------
// Buddy manager.

// ---------------------------------------------------------------------------
// Network lock message.

// ---------------------------------------------------------------------------
// Buddy and script engine lookups.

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

// ---------------------------------------------------------------------------
// Lobby quick play.

// ---------------------------------------------------------------------------
// LobbyMan reply handlers
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Net_UpdateConnect (0x263828)

/// `gp-0x238`: the comm system (`+0x20` its state: 5 connected, 6 failed;
/// `+0x28` the connection error); `gp-0xc8`: the lobby manager (`+0xf0` its
/// message list head); `gp-0x848`: the app (`+0x14` the frame time).
pub(crate) const NET_COMM_SYSTEM_GP: u32 = 0x238;

/// `gp+0x238`: the buddy manager (`BuddyMan`).
pub(crate) const BUDDY_MAN_GP: i32 = 0x238;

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

/// BuddyMan message vector begin (`self + 0xac`).
#[cfg(test)]
pub(crate) const BUDDY_MESSAGES_BEGIN: u32 = 0xac;

/// BuddyMan message vector end (`self + 0xb0`).
#[cfg(test)]
pub(crate) const BUDDY_MESSAGES_END: u32 = 0xb0;

/// BuddyMan message vector capacity end (`self + 0xb4`).
#[cfg(test)]
pub(crate) const BUDDY_MESSAGES_CAP: u32 = 0xb4;

/// BuddyMan challenger vector object (`self + 0xb8`).
pub(crate) const BUDDY_CHALLENGERS_VEC: u32 = 0xb8;

/// BuddyMan challenger vector begin (`self + 0xbc`).
pub(crate) const BUDDY_CHALLENGERS_BEGIN: u32 = 0xbc;

/// BuddyMan challenger vector end (`self + 0xc0`).
pub(crate) const BUDDY_CHALLENGERS_END: u32 = 0xc0;

/// BuddyMan challenger vector capacity end (`self + 0xc4`).
#[cfg(test)]
pub(crate) const BUDDY_CHALLENGERS_CAP: u32 = 0xc4;

/// BuddyMan session/api object (`self + 0xc8`).
pub(crate) const BUDDY_SESSION: u32 = 0xc8;

/// BuddyMan local name/id pointer (`self + 0xec`).
#[cfg(test)]
pub(crate) const BUDDY_NAME_PTR: u32 = 0xec;

/// The number `BuddyMan_SendMessage` sends under the `SECS` tag and passes
/// to `BuddyApi_Send` (`self + 0xa4`).
#[cfg(test)]
pub(crate) const BUDDY_SEND_SECS: u32 = 0xa4;

/// Flags word of a roster record (`record + 0xa8`; the record starts with the
/// name text): bit 2 buddy, bit 9 blocked, bit 20 temporary.
#[cfg(test)]
pub(crate) const BUDDY_ENTRY_FLAGS: u32 = 0xa8;

/// `BuddyMan_OnRosterRemoveReplyThunk`, the reply callback `BuddyApi_Del` gets.
pub(crate) const ROSTER_REMOVE_REPLY_THUNK: u32 = 0x0026_8f90;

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

// ---------------------------------------------------------------------------
// Lobby manager (`LobbyMan`) field offsets: one name per offset, shared by
// every port and fixture in this module (the same offsets the merged unit
// `game/dirtysock/tagsunk.rs` uses).

/// Lobby API object (`+0x54`).
#[cfg(test)]
pub(crate) const LOBBY_API: u32 = 0x54;

/// Head node of the outbound message list (`+0xf0`).
pub(crate) const LOBBY_MSG_LIST: u32 = 0xf0;

// ---------------------------------------------------------------------------
// Challenge send / cancel.

// ---------------------------------------------------------------------------
// Rank list and room-user accessors.

// ---------------------------------------------------------------------------
// Quick play.

// ---------------------------------------------------------------------------
// User stats and lookup-user request/reply pairs.

// The LobbyMan fields `LobbyMan_Update` reads and writes.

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

// ---------------------------------------------------------------------------
// LobbyMan_ctor (0x2594d0): two structured loops (heads 0x259538 / 0x2595e8).

// ---------------------------------------------------------------------------
// LobbyMan_dtor (0x259628): three structured loops (heads 0x259688 /
// 0x259758 / 0x259838). Loops 1/2 keep s0 on exit, loop 3 decrements it
// after the last call too, so each loop is written out.

#[cfg(test)]
/// Non-zero when the race gets AI riders (`LobbyMan_OnGameStart` then sets
/// bits 0x1C0 in the option state and calls `BENewRaceInt_SetNumAIRiders`).
pub(crate) const GAME_START_AI_FLAG: u32 = 0x0053_4b34;

#[cfg(test)]
/// The race option state (`0x5308b8`, see `beintoption`); OnGameStart ORs
/// 0x1C0 into its word at +0x18.
pub(crate) const BE_OPTION_STATE: u32 = 0x0053_08b8;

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

    use crate::difftest::elf_image;
    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fill;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as SENTINEL_RA;
    use crate::difftest::RA as TEST_RA;

    pub(crate) use crate::game::be::beintstat::tests::allocator;

    pub(crate) use crate::game::bx::bxstringctor::tests::alloc_base as ctor_alloc_base;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_16 as async_world_base;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_6 as async_ui_phase_base;

    pub(crate) use crate::game::fe::feasyncfile::tests::globals_4 as async_globals;

    pub(crate) use crate::game::fe::feasyncfile::tests::w_3;

    pub(crate) use crate::game::fe::feasyncfile::tests::wb;

    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ2;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ3;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::clear;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::gp_at;

    pub(crate) use crate::game::sound::bankmonitor::tests::SEEDS_4;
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

    // ------------------------------------------------------------ destructors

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

    /// Scrambled registers, the game's `gp_8`, the fake-call hooks and a zeroed
    /// BELibrary dummy.
    pub(crate) fn base_8(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(gp_at(-0x1f04), DATA + 0x3_e000);
        r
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

    pub(crate) fn put_text(c: &mut Cpu, at_3: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(at_3 + i as u32, *b);
        }
        c.bus.write8(at_3 + text.len() as u32, 0);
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

    // -------------------------------------------------------- lobby reply

    // -- LobbyMan reply handlers ----------------------------------------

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

    // Branch steering is all seed arithmetic: `seed % 7` the *report==0 exit,
    // `b = seed/7` residues for auth, the race+0x18/+0x9c flags, the table
    // player order, the +0xa0 player and the zero timers; the +0xa4 player
    // and the +0x3c timer from `seed / 17` and `seed / 19`; finishes seed % 3.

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

    driven!(gen_buddy_man_add_message, ee::s06::f_00261cd0__generated);

    /// Roster record flag bits (`record + BUDDY_ENTRY_FLAGS`).
    pub(crate) const BUDDY_FLAG_BUDDY: u32 = 4;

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

    driven!(
        gen_buddy_man_on_message_received,
        ee::s06::f_00261a28__generated
    );

    driven!(
        gen_buddy_man_add_message_senders_to_roster,
        ee::s06::f_002610d0__generated
    );

    // ---- gated buddy-manager fakes (gate: BUDDY_FAKES_CTRL) ----

    // ---- BuddyMan_OnMessageReceived ----

    // ---- roster replies and events ----

    // ---- connection ----

    // ---- BuddyMan_AddMessageSendersToRoster ----

    // ---- lobby replies ----

    // The lobby is down for every seed, so the name lookup and the send
    // both take their early-outs; `index`/`flag` still vary by seed.

    // Cycle totals of the arms each fixture above claims (generated body,
    // callees and fakes included).

    driven!(
        gen_lobby_man_on_delete_persona_reply,
        ee::s06::f_0025d538__generated
    );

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

    driven!(gen_lobby_man_on_login_reply, ee::s06::f_0025c8a8__generated);

    thread_local! {
        /// `(pc, cycles)` of every event check a dry run passed.
        static LOGIN_CHECKS: std::cell::RefCell<Vec<(u32, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    driven!(gen_lobby_man_update, ee::s06::f_0025ac50__generated);

    driven!(gen_lobby_man_create_lists, ee::s06::f_0025a778__generated);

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
