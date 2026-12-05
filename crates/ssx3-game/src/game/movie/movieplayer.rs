//! `src/movie/movieplayer.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::Unwound;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::dirtysock::tagsunk::at_3 as at;
use crate::game::fe::fememcardcallbacks::MEMCARD_CARD_VT_SAVE_SIZE;
use crate::game::fe::fememcardcallbacks::MEMCARD_CARD_VT_SLOT_NAME;
pub(crate) use crate::game::fe::festatetrophyroom::r;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0023_cf38, mc_manager_v01, "MCManager_v01"),
    (
        0x0023_f698,
        mc_manager_state07_check,
        "MCManager_State07_Check",
    ),
    (
        0x0024_02d0,
        mc_manager_state1d_check,
        "MCManager_State1D_Check",
    ),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::MC_MANAGER_REQUEST_CARD_INFO;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::OPERATOR_NEW_NAMED;

    pub(crate) use crate::game::fe::feasyncfile::callee::MC_MANAGER_ON_CARD_SCANNED;
    pub(crate) use crate::game::fe::feasyncfile::callee::MC_MANAGER_UPDATE_MODE1;
    pub(crate) use crate::game::fe::feasyncfile::callee::MC_MANAGER_UPDATE_STATES;

    pub(crate) use crate::game::fe::fepopupmisc::callee::MC_MANAGER_SET_MODE;

    pub(crate) use crate::game::be::beintoption::callee::USTR_FROM_ASCII_2;

    pub(crate) use crate::game::fe::feasyncfile::callee::U_STR_SPRINTF;

    /// `MEM_PoolNNFree(base, block)`: push the block onto the size class's
    /// free list.
    pub const POOL8_FREE: Callee = Callee {
        addr: 0x0032_0488,
        f: ee::s10::MEM_Pool8Free,
    };

    pub const POOL16_FREE: Callee = Callee {
        addr: 0x0032_0498,
        f: ee::s10::MEM_Pool16Free,
    };

    pub const POOL32_FREE: Callee = Callee {
        addr: 0x0032_04a8,
        f: ee::s10::MEM_Pool32Free,
    };

    pub const POOL64_FREE: Callee = Callee {
        addr: 0x0032_04b8,
        f: ee::s10::MEM_Pool64Free,
    };

    pub const POOL128_FREE: Callee = Callee {
        addr: 0x0032_04d0,
        f: ee::s10::MEM_Pool128Free,
    };

    pub const POOL256_FREE: Callee = Callee {
        addr: 0x0032_04e8,
        f: ee::s10::MEM_Pool256Free,
    };

    pub const POOL512_FREE: Callee = Callee {
        addr: 0x0032_0500,
        f: ee::s10::MEM_Pool512Free,
    };

    pub const REMOVE_HUD_MESSAGE: Callee = Callee {
        addr: 0x0011_79e0,
        f: ee::s00::RiderMetrix_RemoveHUDMessage,
    };

    pub const SET_TIMED_EVENT: Callee = Callee {
        addr: 0x0010_e028,
        f: ee::s00::Rider_SetTimedEvent,
    };

    pub const PACK_POSITION: Callee = Callee {
        addr: 0x0038_5a38,
        f: ee::s12::cPS2GridMesh_PackPosition,
    };

    pub const MATH_DET3X3: Callee = Callee {
        addr: 0x0031_b098,
        f: ee::s10::Math_Det3x3,
    };

    /// Cross-shard calls the generator emitted through the function table.
    pub const SHOW_HUD_NUMBER: u32 = 0x0011_7b88;

    pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;

    pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;

    pub const BE_CHAR_ATTRIB_FACTOR: u32 = 0x0014_9690;

    pub const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;

    pub const AUDIO_RESET_BOOST_PITCH: u32 = 0x0029_ab08;

    pub const AIR_APPLY_WIND: u32 = 0x0012_5970;

    pub const AIR_PREDICTOR_UPDATE: u32 = 0x0011_3648;

    pub const RIDER_GET_SUBSTATE: u32 = 0x0011_fee8;

    pub const RIDER_UPDATE_ORIENTATION: u32 = 0x0012_1aa0;

    pub const RIDER_ORIENTATION_IMPLICIT: u32 = 0x0011_e098;

    pub const OVERLAP_LIST_FIND_CLOSEST: u32 = 0x0033_42d0;

    pub const BUDDY_MAN_IS_CONNECTED: Callee = Callee {
        addr: 0x0026_1460,
        f: ee::s06::f_00261460,
    };

    pub const LOBBY_MAN: Callee = Callee {
        addr: 0x0026_0f80,
        f: ee::s06::f_00260f80,
    };

    pub const BUDDY_MAN_RECONNECT: Callee = Callee {
        addr: 0x0026_13c8,
        f: ee::s06::f_002613c8,
    };

    pub const LOBBY_MAN_DISCONNECT: Callee = Callee {
        addr: 0x0025_b800,
        f: ee::s06::f_0025b800,
    };

    pub const BUDDY_MAN_DISCONNECT: Callee = Callee {
        addr: 0x0026_1408,
        f: ee::s06::f_00261408,
    };

    pub const NET_FE_SET_QUALITY_ICONS: Callee = Callee {
        addr: 0x001a_ad50,
        f: ee::s03::f_001aad50,
    };

    pub const GET_HASH_VALUE_32: Callee = Callee {
        addr: 0x0031_7670,
        f: ee::s10::f_00317670,
    };

    pub const UI_SCREEN_FIND_OBJECT: Callee = Callee {
        addr: 0x0039_d860,
        f: ee::s13::f_0039d860,
    };

    pub const UI_TEXT_SET_UNICODE_STRING_BY_ID: Callee = Callee {
        addr: 0x003a_1000,
        f: ee::s13::f_003a1000,
    };

    pub const NET_FE_STATE_HANDLE_NET_EVENT: Callee = Callee {
        addr: 0x001a_8e40,
        f: ee::s03::f_001a8e40,
    };

    pub const LOBBY_MENU_ON_CREATE_ROOM_RESULT: Callee = Callee {
        addr: 0x001b_da88,
        f: ee::s03::f_001bda88,
    };

    pub const LOBBY_MENU_ON_JOIN_ROOM_RESULT: Callee = Callee {
        addr: 0x001b_d8c8,
        f: ee::s03::f_001bd8c8,
    };

    pub const NET_FE_STATE_CTOR_5: Callee = Callee {
        addr: 0x001a_8500,
        f: ee::s03::f_001a8500,
    };

    pub const UI_ENGINE_ADD_SCREEN_BY_HASH_NAME: Callee = Callee {
        addr: 0x0039_7cc0,
        f: ee::s13::f_00397cc0,
    };

    pub const UI_SCREEN_PLAY_FRAME: Callee = Callee {
        addr: 0x0039_c870,
        f: ee::s13::f_0039c870,
    };

    pub const NET_FE_STATE_SHOW_DISCONNECTED_POPUP: Callee = Callee {
        addr: 0x001a_9930,
        f: ee::s03::f_001a9930,
    };

    pub const TAG_FIELD_GET_STRING: Callee = Callee {
        addr: 0x003e_d378,
        f: ee::s14::f_003ed378,
    };

    pub const STRCPY_2: Callee = Callee {
        addr: 0x0041_66f4,
        f: ee::s15::f_004166f4,
    };

    pub const MEM_FREE: Callee = Callee {
        addr: 0x0025_23a8,
        f: ee::s06::f_002523a8,
    };

    pub const BE_SCORE_INT_UPDATE_BEST_STATS: Callee = Callee {
        addr: 0x0015_4a58,
        f: ee::s01::f_00154a58,
    };

    pub const RIDER_METRIX_RESET_STATS: Callee = Callee {
        addr: 0x0011_75b8,
        f: ee::s00::f_001175b8,
    };

    pub const MC_MANAGER_GET_PRODUCT_CODE: Callee = Callee {
        addr: 0x0024_1aa0,
        f: ee::s06::MCManager_GetProductCode,
    };

    pub const MC_MANAGER_GET_SAVE_TYPE_TAG: Callee = Callee {
        addr: 0x0024_1d40,
        f: ee::s06::MCManager_GetSaveTypeTag,
    };

    pub const MC_MANAGER_SET_SLOT: Callee = Callee {
        addr: 0x0023_fb18,
        f: ee::s06::MCManager_SetSlot,
    };

    pub const MC_MANAGER_REFRESH_SLOT: Callee = Callee {
        addr: 0x0023_fae0,
        f: ee::s06::MCManager_RefreshSlot,
    };

    pub const FE_POPUP_CONFIRM_RESET_LAYOUT: Callee = Callee {
        addr: 0x001c_8a38,
        f: ee::s03::f_001c8a38,
    };

    pub const FE_POPUP_CONFIRM_APPLY_CONFIG: Callee = Callee {
        addr: 0x001c_6b08,
        f: ee::s03::f_001c6b08,
    };

    pub const FE_POPUP_CONFIRM_APPLY_BACKGROUND_SCALE: Callee = Callee {
        addr: 0x001c_7738,
        f: ee::s03::f_001c7738,
    };

    pub const BUILTIN_DELETE_4: Callee = Callee {
        addr: 0x0031_7e50,
        f: ee::s10::f_00317e50,
    };

    pub const PARENT_MODIFIER_CTOR: Callee = Callee {
        addr: 0x0035_7038,
        f: ee::s11::f_00357038,
    };

    pub const ROLLER_MODIFIER_CTOR: Callee = Callee {
        addr: 0x0035_da70,
        f: ee::s11::f_0035da70,
    };

    pub const MOD_OBJ_SET_TRANSFORM_MODIFIER: Callee = Callee {
        addr: 0x0035_54b0,
        f: ee::s11::f_003554b0,
    };

    pub const MULTI_SPLINE_MODIFIER_ADD_REF: Callee = Callee {
        addr: 0x0035_aad0,
        f: ee::s11::f_0035aad0,
    };

    pub const MEM_ALLOC_NAMED: Callee = Callee {
        addr: 0x0031_7d70,
        f: ee::s10::f_00317d70,
    };

    pub const MEM_FREE_2: Callee = Callee {
        addr: 0x0031_7e98,
        f: ee::s10::f_00317e98,
    };

    pub const C_FE_STATE_CHAR_EQUIP_SET_EQUIP_ROW: Callee = Callee {
        addr: 0x0019_b7e0,
        f: ee::s03::f_0019b7e0,
    };

    pub const C_FE_STATE_CHAR_EQUIP_SET_BUY_ROW: Callee = Callee {
        addr: 0x0019_ba60,
        f: ee::s03::f_0019ba60,
    };

    pub const STREAM_BUFFER_CTOR: Callee = Callee {
        addr: 0x002a_99d8,
        f: ee::s08::f_002a99d8,
    };

    pub const RIDER_METRIX_ON_SPLIT_MARKER: Callee = Callee {
        addr: 0x0011_94c0,
        f: ee::s00::f_001194c0,
    };

    pub const BX_STRING_ALLOC_COPY: Callee = Callee {
        addr: 0x0031_81e8,
        f: ee::s10::f_003181e8,
    };

    pub const BX_STRING_CTOR_COPY: Callee = Callee {
        addr: 0x0031_7fe8,
        f: ee::s10::f_00317fe8,
    };

    pub const BX_STRING_DTOR: Callee = Callee {
        addr: 0x0031_8260,
        f: ee::s10::f_00318260,
    };

    pub const FONT_PARSE_GLYPHS: Callee = Callee {
        addr: 0x0039_1788,
        f: ee::s12::f_00391788,
    };

    pub const SPRINTF_2: Callee = Callee {
        addr: 0x0041_7828,
        f: ee::s15::f_00417828,
    };

    pub const FILE_LOAD: Callee = Callee {
        addr: 0x003e_18c8,
        f: ee::s14::f_003e18c8,
    };

    pub const UI_ENGINE_STORE_WORD: Callee = Callee {
        addr: 0x0039_7138,
        f: ee::s13::f_00397138,
    };

    pub const UI_ENGINE_LOAD_TEXTURES: Callee = Callee {
        addr: 0x0039_8138,
        f: ee::s13::f_00398138,
    };

    pub const FLEX_BRIDGE_ALLOC_SPRING_NODES: Callee = Callee {
        addr: 0x0035_3f00,
        f: ee::s11::f_00353f00,
    };

    pub const CBE_GET_BE: Callee = Callee {
        addr: 0x0014_dc80,
        f: ee::s01::f_0014dc80,
    };

    pub const CBE_GET_INTERFACE: Callee = Callee {
        addr: 0x0014_dd58,
        f: ee::s01::f_0014dd58,
    };

    pub const C_OV_STATE_OVERLAY_INIT: Callee = Callee {
        addr: 0x0020_a380,
        f: ee::s05::f_0020a380,
    };

    pub const EVENT_SELECT_INIT: Callee = Callee {
        addr: 0x0020_0700,
        f: ee::s05::f_00200700,
    };

    pub const C_FLAG_MANAGER_GROUP_INIT_KEY: Callee = Callee {
        addr: 0x0034_af20,
        f: ee::s11::f_0034af20,
    };

    pub const OV_SCREEN_PDA_TEMPLATE_OPEN: Callee = Callee {
        addr: 0x0020_d110,
        f: ee::s05::f_0020d110,
    };

    pub const OV_SCREEN_PROFILE_SAVE_PDA_INIT_SLOT_LABELS: Callee = Callee {
        addr: 0x0021_2080,
        f: ee::s05::f_00212080,
    };

    pub const GAME_MODULE_REQUEST_STATE: Callee = Callee {
        addr: 0x0023_1250,
        f: ee::s06::f_00231250,
    };

    pub const GAME_MODULE_REQUEST_OVERLAY_STATE: Callee = Callee {
        addr: 0x0023_1278,
        f: ee::s06::f_00231278,
    };

    pub const UI_STATE_CTOR_2: Callee = Callee {
        addr: 0x0039_e2a0,
        f: ee::s13::f_0039e2a0,
    };

    pub const UI_STATE_MGR_ADD_BACKGROUND_STATE: Callee = Callee {
        addr: 0x0039_f238,
        f: ee::s13::f_0039f238,
    };

    pub const BEREWARD_INT_IS_PEAK_COMPLETE: Callee = Callee {
        addr: 0x0015_7a78,
        f: ee::s01::f_00157a78,
    };

    pub const MC_MANAGER_READ_CURRENT_DIR_INFO: Callee = Callee {
        addr: 0x0024_1fb0,
        f: ee::s06::f_00241fb0,
    };

    pub const MC_MANAGER_BUILD_SAVE_TITLE: Callee = Callee {
        addr: 0x0023_cdb0,
        f: ee::s06::f_0023cdb0,
    };

    /// `MCManager_PollCardStatus(self)`: `MCManager_ReadCardStatus`, then 0
    /// when the flags equal `+0x43c` and the word at `+0x440` is set;
    /// otherwise stores the flags at `+0x43c` (when they changed, `+0x440` is
    /// first set from the hook at `+0xb0`) and returns `+0x440 ^ 1`.
    pub const MC_MANAGER_POLL_CARD_STATUS: Callee = Callee {
        addr: 0x0024_1cd8,
        f: ee::s06::f_00241cd8,
    };

    /// `MCManager_SetStateNoCard(self)`: post state 4.
    pub const MC_MANAGER_SET_STATE_NO_CARD: Callee = Callee {
        addr: 0x0023_eb50,
        f: ee::s06::f_0023eb50,
    };

    /// `MCManager_ReturnToSlotState(self)`: post state 2 or 3.
    pub const MC_MANAGER_RETURN_TO_SLOT_STATE: Callee = Callee {
        addr: 0x0024_2050,
        f: ee::s06::f_00242050,
    };

    /// `MCManager_FinishLoad(self)`: card driver slot 0x108, post 0x24, then
    /// the hook at `+0x2c`.
    pub const MC_MANAGER_FINISH_LOAD: Callee = Callee {
        addr: 0x0024_1240,
        f: ee::s06::f_00241240,
    };

    /// `MCManager_CardSetState1E(self)`: card driver slot 0x100.
    pub const MC_MANAGER_CARD_SET_STATE_1E: Callee = Callee {
        addr: 0x0023_ca70,
        f: ee::s06::f_0023ca70,
    };

    /// `UStr_Cmp(a, b)` (through the function table).
    pub const USTR_CMP: u32 = 0x003d_bdb0;
}

// ---------------------------------------------------------------------------
// Occlusion manager.

/// `OcclusionMan` fields.
pub(crate) mod occl {}

/// `View` fields used here: the position (w = 1) and the outward normal.
pub(crate) mod view {}

/// Cross-shard calls the generator emitted as `call_indirect` (no alias).
pub(crate) mod table {

    pub const UI_STATE_ON_ACTIVATE: u32 = 0x0039_e4c0;

    pub const UI_STATE_SHUTDOWN: u32 = 0x0039_e4a0;

    pub const UI_LIST_SET_FIRST_FLAGS: u32 = 0x0039_f190;

    pub const SSX_AUDIO_SYSTEM_GET_INSTANCE: u32 = 0x0028_b180;

    pub const SSX_AUDIO_SYSTEM_SET_GAME_STATE: u32 = 0x0028_fc58;

    pub const LOBBY_LIST_GET_NAME: u32 = 0x003e_e560;

    pub const VOIP_RPC_GET_STATUS: u32 = 0x003f_6ba0;
}

// ---------------------------------------------------------------------------
// Memory-card manager.

// ---------------------------------------------------------------------------
// Occlusion manager.

// ---------------------------------------------------------------------------
// Small helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

/// `lw` at `base + off` (sign-extended).
#[inline(always)]
pub(crate) fn lw_at(c: &mut Cpu, base: u64, off: u32) -> u64 {
    Addr((base as u32).wrapping_add(off)).lw(c)
}

// ---------------------------------------------------------------------------
// Memory-card manager state hooks.

// ---------------------------------------------------------------------------
// MC (memory card) manager.

/// `MCManager` fields read by the short card screens option.
mod mc {
    /// Selects the update step; the state machine runs while it is 0.
    pub const UPDATE_STEP: u32 = 0xb8;
    /// The manager's general state timer, in updates.
    pub const WAIT: u32 = 0x108;
    /// Current state of the state machine.
    pub const STATE: u32 = 0x130;

    /// The states the option caps.
    pub mod state {
        /// `MCManager_State02` (0x23e4f8): waits 90 updates, then enters state
        /// 3, which runs the real card check.
        pub const PRE_CHECK_WAIT: u32 = 0x02;
        /// `MCManager_State06_Check` (0x23ec00): after the countdown it
        /// inherited, polls the card list that SetState(6) requested, then
        /// acts on it.
        pub const LIST_DIR: u32 = 0x06;
        /// `MCManager_State12_Save` (0x23fbb8): waits for the card to go idle
        /// and for the rest of the 60-update hold state 0x11 started, then
        /// enters state 0x13.
        pub const SAVE_FINISH: u32 = 0x12;
        /// `MCManager_State21_Load` (0x2405d0): waits for the card to go idle
        /// and for the rest of the 60-update hold state 0x20 started, then
        /// enters state 0x22.
        pub const LOAD_FINISH: u32 = 0x21;
    }
}

/// The longest these states wait with the option on: 0.25 s of updates.
const SHORT_CARD_WAIT_UPDATES: i32 = 15;

fn short_card_screens() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        ssx3_core::config::var("SSX3_SHORT_MEMCARD_SCREENS")
            .is_some_and(|v| !v.is_empty() && v != "0")
    })
}

/// The wait to use in `state`: capped in four of the states, unchanged
/// elsewhere. Negative: already expired, leave it.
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

/// `void MCManager_Update(self)` (0x23d618): the memory card manager's
/// per-frame update; `+0xb8` selects the update step (0: the state machine,
/// 1: mode 1, anything else: nothing).
///
/// The states wait in 60 Hz frames (`+0x108`: 60, 90, 120 set by
/// `MCManager_v01`, counted down or up by the state handlers), so above 60 Hz
/// the update runs once per `rate / 60` ticks (`tick::frame60_due`, one clock
/// per manager): the boot "Checking for memory card" screen and the save and
/// load messages stay up as long as at 60. Every call runs at 60.
///
/// With `SSX3_SHORT_MEMCARD_SCREENS=1` (the engine's default; the headless
/// runner and the tests leave it off), states 0x02/0x06/0x12/0x21 wait at
/// most 15 more updates (about 0.25 s); the handlers still wait for the card
/// where they do card I/O.
pub fn mc_manager_update(c: &mut Cpu) {
    let self_ = abi::r32(c, A0);
    if !crate::tick::frame60_due(c, self_, 0) {
        abi::ret(c);
        return;
    }
    if short_card_screens() {
        shorten_card_wait(c, Addr(self_));
    }
    mc_manager_update_step(c);
}

/// The step of [`mc_manager_update`] (the original).
fn mc_manager_update_step(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 5;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        let self_ = abi::r32(c, A0);
        c.g[V1][0] = Addr(self_.wrapping_add(0xb8)).lw(c);
        let step0 = c.g[V1][0] == 0;
        c.g[V0][0] = 1;
        if step0 {
            c.cycles += 4;
            callee::MC_MANAGER_UPDATE_STATES.call(c, 0x0023_d644)?;
            frame.restore_ra(c, 0);
            c.cycles += 2;
            frame.close(c);
            return Ok(());
        }
        let step1 = c.g[V1][0] == c.g[V0][0];
        c.cycles += 2;
        frame.restore_ra(c, 0);
        if !step1 {
            // The unknown-step block charges 2 cycles and then breaks out of
            // the outer label, which lands on the epilogue's own charge: it
            // pays both.
            c.cycles += 4;
            frame.close(c);
            return Ok(());
        }
        c.cycles += 3;
        callee::MC_MANAGER_UPDATE_MODE1.call(c, 0x0023_d654)?;
        frame.restore_ra(c, 0);
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Save-game writing.

// ---------------------------------------------------------------------------
// Memory-card manager states.

// ---------------------------------------------------------------------------
// Sort comparator and stream helpers.

/// A 32-bit `arg` (the low word of a GPR).
#[inline(always)]
pub(crate) fn word(c: &Cpu, reg: usize) -> u32 {
    r32(c, reg)
}

/// `addu dst, a, b` of two low words, sign-extended.
#[inline(always)]
pub(crate) fn add32(a: u32, b: u32) -> u64 {
    sx(a.wrapping_add(b))
}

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

/// `void MCManager_State12_Save(MCManager* m)` (0x23fbb8): drop the pending
/// action count, ask the device whether it is busy and otherwise mark the
/// save finished.
pub fn mc_manager_state12_save(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        let this = r(c, A0);
        c.g[S0][0] = sx(this);
        c.g[V0][0] = Addr(p(this, 0x108)).lw(c);
        c.g[A1][0] = Addr(p(this, 0x434)).lw(c);
        c.g[V0][0] = sx(r(c, V0).wrapping_sub(1));
        Addr(p(this, 0x108)).sw(c, c.g[V0][0]);
        c.g[V1][0] = Addr(r(c, A1)).lw(c);
        c.g[A0][0] = Addr(p(r(c, V1), 0x58)).lh(c);
        c.g[V0][0] = Addr(p(r(c, V1), 0x5c)).lw(c);
        let target = r(c, V0);
        c.g[RA][0] = sx(0x0023_fbec);
        c.g[A0][0] = sx(r(c, A1).wrapping_add(r(c, A0)));
        call_ptr(c, target, 0x0023_fbec)?;
        'outer: {
            if c.g[V0][0] != 0 {
                frame.restore(c, 16, 0x10);
                break 'outer;
            }
            'busy: {
                c.cycles += 8;
                c.g[A1][0] = Addr(p(r(c, S0), 0x434)).lw(c);
                c.g[V1][0] = Addr(r(c, A1)).lw(c);
                c.g[A0][0] = Addr(p(r(c, V1), 0x248)).lh(c);
                c.g[V0][0] = Addr(p(r(c, V1), 0x24c)).lw(c);
                let target = r(c, V0);
                c.g[RA][0] = sx(0x0023_fc0c);
                c.g[A0][0] = sx(r(c, A1).wrapping_add(r(c, A0)));
                call_ptr(c, target, 0x0023_fc0c)?;
                let idle = c.g[V0][0] == 0;
                c.g[A1][0] = 0x14;
                if idle {
                    break 'busy;
                }
                c.cycles += 7;
                c.g[V0][0] = Addr(p(r(c, S0), 0x748)).lw(c);
                c.g[A0][0] = Addr(p(r(c, V0), 8)).lh(c);
                c.g[V1][0] = Addr(p(r(c, V0), 0xc)).lw(c);
                let target = r(c, V1);
                c.g[RA][0] = sx(0x0023_fc28);
                c.g[A0][0] = sx(p(r(c, S0), r(c, A0)));
                call_ptr(c, target, 0x0023_fc28)?;
                frame.restore(c, 16, 0x10);
                break 'outer;
            }
            c.cycles += 3;
            c.g[V0][0] = Addr(p(r(c, S0), 0x108)).lw(c);
            if (c.g[V0][0] as i64) > 0 {
                frame.restore(c, 16, 0x10);
                break 'outer;
            }
            c.cycles += 10;
            c.g[V0][0] = Addr(p(r(c, S0), 0xc)).lw(c);
            let target = r(c, V0);
            c.g[RA][0] = sx(0x0023_fc48);
            call_ptr(c, target, 0x0023_fc48)?;
            c.g[V1][0] = Addr(p(r(c, S0), 0x748)).lw(c);
            c.g[A1][0] = 0x13;
            c.g[A0][0] = Addr(p(r(c, V1), 8)).lh(c);
            c.g[V0][0] = Addr(p(r(c, V1), 0xc)).lw(c);
            let target = r(c, V0);
            c.g[RA][0] = sx(0x0023_fc60);
            c.g[A0][0] = sx(p(r(c, S0), r(c, A0)));
            call_ptr(c, target, 0x0023_fc60)?;
            frame.restore(c, 16, 0x10);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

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

pub(crate) mod mcus {

    /// `mState`: the state machine's current state.
    pub const STATE: u32 = 0x130;

    /// `mSaveOk`, `mLoadOk`, `mDeleteOk`, `mCancelOk`: what the screen offers.
    pub const SAVE_OK: u32 = 0xcc;

    pub const LOAD_OK: u32 = 0xd0;

    pub const DELETE_OK: u32 = 0xd4;

    #[cfg(test)]
    pub const CANCEL_OK: u32 = 0xd8;

    /// `mCardChanged`.
    pub const CARD_CHANGED: u32 = 0xc8;

    /// `mFileCursor`: the highlighted save file.
    pub const FILE_CURSOR: u32 = 0xf8;

    /// `mSave`, `mDelete`: an operation is pending.
    pub const SAVE: u32 = 0xbc;

    pub const DELETE: u32 = 0xc0;

    /// The word `MCManager_BuildSaveTitle` and `MCManager_FormatSaveDesc`
    /// switch on (0, 2 and other values); the constructor sets it to 2.
    pub const SAVE_MODE: u32 = 0xb4;

    /// The floats at +0x110 (set to 1.0) and +0x114 (set to one of the
    /// `gp - 0x5120..=0x5148` constants).
    pub const RAMP: u32 = 0x110;

    pub const RAMP_STEP: u32 = 0x114;

    /// Input callbacks (`bool (*)(void)`).
    pub const CB_SAVE_PRESSED: u32 = 0x64;

    pub const CB_DELETE_PRESSED: u32 = 0x68;

    pub const CB_LOAD_PRESSED: u32 = 0x78;

    /// `mCheckCard`, `mCheckDeviceTicks`: the periodic card poll.
    pub const CHECK_CARD: u32 = 0x338;

    /// `mDevices[]`: 0xe0 bytes each; `bPluggedIn` at +0xc.
    pub const DEVICES: u32 = 0x344;

    pub const DEVICE_SIZE: u64 = 0xe0;

    pub const DEVICE_PLUGGED_IN: u32 = DEVICES + 0xc;

    /// `mSelectedDevice`, `mCurrCheckDevice`, `mLastCheckDevice`.
    pub const SELECTED: u32 = 0x428;

    pub const CURR_CHECK: u32 = 0x42c;

    #[cfg(test)]
    pub const LAST_CHECK: u32 = 0x430;

    /// `mpMemCard`: the card driver object (its vtable holds
    /// `{short delta; fn}` slots).
    pub const CARD: u32 = 0x434;

    /// The card status flags (`MCManager_ReadCardStatus`) as the last
    /// `MCManager_PollCardStatus` stored them.
    pub const CARD_STATUS: u32 = 0x43c;

    /// The message object: slot 8 of the vtable it points at posts a state.
    pub const MSG: u32 = 0x748;

    pub const VT_BUSY: u32 = 0x58;

    pub const VT_SET_CHECK_DEVICE: u32 = 0x28;

    pub const VT_CAN_SAVE: u32 = 0x1a8;

    pub const VT_CAN_LOAD: u32 = 0x1b8;

    pub const VT_FILE_EXISTS: u32 = 0x218;

    /// A count compared with the space a new save needs; kept in
    /// `DEVICE_FREE_SPACE` for the current slot.
    pub const VT_FREE_SPACE: u32 = 0xa0;

    /// The status flag slots of `MCManager_ReadCardStatus`: bit 0 is the low
    /// bit of `VT_STATUS_BIT0`, bit 1 is set when `VT_STATUS_BIT1_A` or
    /// `VT_STATUS_BIT1_B` is true, bit 4 when `VT_CAN_LOAD` or
    /// `VT_STATUS_BIT4` is false.
    #[cfg(test)]
    pub const VT_STATUS_BIT0: u32 = 0x188;

    pub const VT_STATUS_BIT1_A: u32 = 0x198;

    pub const VT_STATUS_BIT1_B: u32 = 0x1d8;

    pub const VT_STATUS_BIT4: u32 = 0x1d0;
}

pub(crate) mod mcus_callee {}

/// `m + off`.
#[inline]
pub(crate) fn mcus_at(m: u32, off: u32) -> Addr {
    Addr(m.wrapping_add(off))
}

/// A card driver method: `vt_r = *obj`, `a0 = obj + vt[off].delta`,
/// `fn_r = vt[off].fn`, call it returning to `ret`. `obj_r` holds the object.
pub(crate) fn mcus_card_call(
    c: &mut Cpu,
    obj_r: usize,
    vt_r: usize,
    fn_r: usize,
    off: u32,
    ret: u32,
) -> Flow {
    let obj = r32(c, obj_r);
    c.g[vt_r][0] = Addr(obj).lw(c);
    let vt = r32(c, vt_r);
    c.g[A0][0] = Addr(vt.wrapping_add(off)).lh(c);
    c.g[fn_r][0] = Addr(vt.wrapping_add(off + 4)).lw(c);
    c.g[A0][0] = sx(obj.wrapping_add(r32(c, A0)));
    let target = r32(c, fn_r);
    call_ptr(c, target, ret)
}

/// `a1 = m->mpMemCard` (the object register of most card calls).
#[inline]
pub(crate) fn mcus_load_card(c: &mut Cpu, m: u32, reg: usize) {
    c.g[reg][0] = mcus_at(m, mcus::CARD).lw(c);
}

/// Reload s1..s3 and `ra`, pop the 0x50 frame and return.
pub(crate) fn mcus_epilogue(c: &mut Cpu, frame: Frame) {
    c.cycles += 6;
    frame.restore(c, S1, 0x30);
    frame.restore(c, S2, 0x20);
    frame.restore(c, S3, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
}

/// `void MCManager_NextSlot(MCManager *self)` (0x241400): step the chapter
/// at `+0x428` forward to the next chapter that has content (wrapping past
/// the end back to the current one), then record it and refresh the slot.
/// The back edge re-enters at 0x241430, so that address is an entry too.
pub fn mc_manager_next_slot(c: &mut Cpu) {
    // The frame size must equal the size `Frame::open` uses on the entry arm.
    let frame = Frame { size: 0x30 };
    // Entry, or re-entry at the loop head after a back-edge unwind (the
    // loop state is in the registers and the saved frame).
    let mut first = false;
    match c.pc {
        0x0024_1400 => {
            c.cycles += 9;
            Frame::open(c, 0x30);
            c.g[V0][0] = 0xffff_ffff_ffff_ffff;
            frame.save(c, S1, 0x10);
            frame.save(c, S0, 0x20);
            c.g[S1][0] = c.g[A0][0];
            frame.save_ra(c, 0);
            c.g[V1][0] = Addr(c.g[S1][0] as u32).off(0x424).lw(c);
            let no_slot = c.g[V1][0] == c.g[V0][0];
            c.g[S0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
            if no_slot {
                c.cycles += 5;
                frame.restore(c, S0, 0x20);
                frame.restore(c, S1, 0x10);
                frame.restore_ra(c, 0);
                frame.close(c);
                return;
            }
            c.cycles += 2;
            c.g[A0][0] = c.g[V1][0];
            first = true;
        }
        0x0024_1430 => {}
        pc => {
            c.jump_out(pc, 0x0024_1400, 0x0024_1540);
            return;
        }
    }
    // Scan forward from the candidate in s0 until a chapter has content.
    'scan: loop {
        if first {
            first = false;
            c.cycles += 1;
            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(1));
        } else {
            c.cycles += 4;
            c.g[A0][0] = c.g[V0][0];
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
            let mut probe = false;
            if c.g[S0][0] == c.g[V0][0] {
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
                probe = true;
            } else {
                c.cycles += 3;
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
                let list_done = c.g[V0][0] == 0;
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(1));
                if !list_done {
                    c.cycles += 1;
                    c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
                    probe = true;
                }
            }
            if probe {
                c.cycles += 2;
                let wrapped = c.g[S0][0] == c.g[V0][0];
                c.g[V0][0] = 1;
                if wrapped {
                    c.cycles += 1;
                    c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
                    break 'scan;
                }
                c.cycles += 3;
                c.g[V1][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
                if c.g[V1][0] != c.g[V0][0] {
                    c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
                    break 'scan;
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(1));
            }
        }
        c.cycles += 3;
        c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
        if c.g[V0][0] == 0 {
            c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
            c.cycles += 1;
            if c.g[V0][0] != 0 {
                c.g[S0][0] = 0;
            }
        } else {
            c.cycles += 2;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(1));
        }
        c.cycles += 9;
        c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x434).lw(c);
        c.g[A1][0] = c.g[S0][0];
        c.g[V1][0] = Addr(c.g[A2][0] as u32).lw(c);
        c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x1a0).lh(c);
        c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x1a4).lw(c);
        let target = r32(c, V0);
        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
        if call_ptr(c, target, 0x0024_149c).is_err() {
            return;
        }
        if c.g[V0][0] != 0 {
            c.cycles += 1;
            c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
            break 'scan;
        }
        c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x424).lw(c);
        if back_edge_unwinds(c, 0x0024_1430) {
            return;
        }
    }
    c.cycles += 2;
    if c.g[V0][0] != 0 {
        c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
    } else {
        c.cycles += 4;
        c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x424).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
        if c.g[S0][0] != c.g[V0][0] {
            c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
        } else {
            c.cycles += 9;
            c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x434).lw(c);
            c.g[A1][0] = c.g[S0][0];
            c.g[V1][0] = Addr(c.g[A2][0] as u32).lw(c);
            c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x1a0).lh(c);
            c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x1a4).lw(c);
            let target = r32(c, V0);
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            if call_ptr(c, target, 0x0024_14dc).is_err() {
                return;
            }
            if c.g[V0][0] != 0 {
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
            } else {
                c.cycles += 10;
                c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x434).lw(c);
                c.g[S0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
                c.g[V1][0] = Addr(c.g[A2][0] as u32).lw(c);
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x1a0).lh(c);
                c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x1a4).lw(c);
                let target = r32(c, V0);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, target, 0x0024_1504).is_err() {
                    return;
                }
                if c.g[V0][0] == 0 {
                    c.g[S0][0] = 0;
                }
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
            }
        }
    }
    c.cycles += 2;
    if c.g[V0][0] == c.g[S0][0] {
        Addr(c.g[S1][0] as u32).off(0xe0).sw(c, 0);
    } else {
        c.cycles += 6;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[S0][0];
        if callee::MC_MANAGER_SET_SLOT.call(c, 0x0024_1520).is_err() {
            return;
        }
        c.g[A0][0] = c.g[S1][0];
        if callee::MC_MANAGER_REFRESH_SLOT
            .call(c, 0x0024_1528)
            .is_err()
        {
            return;
        }
        Addr(c.g[S1][0] as u32).off(0xe0).sw(c, 0);
    }
    c.cycles += 5;
    frame.restore(c, S0, 0x20);
    frame.restore(c, S1, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
}

/// `void MCManager_PrevSlot(MCManager *self)` (0x241540): step the chapter
/// at `+0x428` back to the previous chapter that has content (wrapping
/// past the start back to the current one), then record it and refresh
/// the slot. The back edge re-enters at 0x241570, so that address is an
/// entry too.
pub fn mc_manager_prev_slot(c: &mut Cpu) {
    // The frame size must equal the size `Frame::open` uses on the entry arm.
    let frame = Frame { size: 0x40 };
    // Entry, or re-entry at the loop head after a back-edge unwind (the
    // loop state is in the registers and the saved frame).
    let mut first = false;
    match c.pc {
        0x0024_1540 => {
            c.cycles += 10;
            Frame::open(c, 0x40);
            c.g[V1][0] = 0xffff_ffff_ffff_ffff;
            frame.save(c, S1, 0x20);
            frame.save(c, S0, 0x30);
            c.g[S1][0] = c.g[A0][0];
            frame.save(c, S2, 0x10);
            frame.save_ra(c, 0);
            c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x424).lw(c);
            let no_slot = c.g[V0][0] == c.g[V1][0];
            c.g[S0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
            if no_slot {
                c.cycles += 6;
                frame.restore(c, S0, 0x30);
                frame.restore(c, S1, 0x20);
                frame.restore(c, S2, 0x10);
                frame.restore_ra(c, 0);
                frame.close(c);
                return;
            }
            c.cycles += 2;
            c.g[S2][0] = 1;
            first = true;
        }
        0x0024_1570 => {}
        pc => {
            c.jump_out(pc, 0x0024_1540, 0x0024_1674);
            return;
        }
    }
    // Scan backward from the candidate in s0 until a chapter has content.
    'scan: loop {
        if first {
            first = false;
        } else {
            c.cycles += 2;
            let mut probe = false;
            if c.g[S0][0] == 0 {
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
                probe = true;
            } else {
                c.cycles += 3;
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
                if c.g[V0][0] != 0 {
                    c.cycles += 1;
                    c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
                    probe = true;
                }
            }
            if probe {
                c.cycles += 2;
                let wrapped = c.g[S0][0] == c.g[V0][0];
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
                if wrapped {
                    break 'scan;
                }
                c.cycles += 2;
                if c.g[V0][0] != c.g[S2][0] {
                    break 'scan;
                }
            }
        }
        c.cycles += 2;
        if (c.g[S0][0] as i64) <= 0 {
            c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
            c.cycles += 2;
            if c.g[V0][0] == 0 {
                c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x434).lw(c);
            } else {
                c.cycles += 2;
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x424).lw(c);
                c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                c.cycles += 1;
                c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x434).lw(c);
            }
        } else {
            c.cycles += 2;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(1));
            c.cycles += 1;
            c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x434).lw(c);
        }
        c.cycles += 8;
        c.g[A1][0] = c.g[S0][0];
        c.g[V1][0] = Addr(c.g[A2][0] as u32).lw(c);
        c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x1a0).lh(c);
        c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x1a4).lw(c);
        let target = r32(c, V0);
        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
        if call_ptr(c, target, 0x0024_15d4).is_err() {
            return;
        }
        if c.g[V0][0] != 0 {
            c.cycles += 1;
            c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x100).lw(c);
            break 'scan;
        }
        if back_edge_unwinds(c, 0x0024_1570) {
            return;
        }
    }
    c.cycles += 2;
    if c.g[V0][0] != 0 {
        c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
    } else {
        c.cycles += 2;
        if c.g[S0][0] != 0 {
            c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
        } else {
            c.cycles += 9;
            c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x434).lw(c);
            c.g[A1][0] = 0;
            c.g[V1][0] = Addr(c.g[A2][0] as u32).lw(c);
            c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x1a0).lh(c);
            c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x1a4).lw(c);
            let target = r32(c, V0);
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            if call_ptr(c, target, 0x0024_160c).is_err() {
                return;
            }
            if c.g[V0][0] != 0 {
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
            } else {
                c.cycles += 10;
                c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x434).lw(c);
                c.g[S0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
                c.g[V1][0] = Addr(c.g[A2][0] as u32).lw(c);
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x1a0).lh(c);
                c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x1a4).lw(c);
                let target = r32(c, V0);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, target, 0x0024_1634).is_err() {
                    return;
                }
                if c.g[V0][0] == 0 {
                    c.g[S0][0] = 0;
                }
                c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x428).lw(c);
            }
        }
    }
    c.cycles += 2;
    if c.g[V0][0] == c.g[S0][0] {
        Addr(c.g[S1][0] as u32).off(0xe0).sw(c, 0);
    } else {
        c.cycles += 6;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[S0][0];
        if callee::MC_MANAGER_SET_SLOT.call(c, 0x0024_1650).is_err() {
            return;
        }
        c.g[A0][0] = c.g[S1][0];
        if callee::MC_MANAGER_REFRESH_SLOT
            .call(c, 0x0024_1658)
            .is_err()
        {
            return;
        }
        Addr(c.g[S1][0] as u32).off(0xe0).sw(c, 0);
    }
    c.cycles += 6;
    frame.restore(c, S0, 0x30);
    frame.restore(c, S1, 0x20);
    frame.restore(c, S2, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
}

pub(crate) mod mc_v01 {

    /// The function's first instruction and its end (for `jump_out`).
    pub const ENTRY: u32 = 0x0023_cf38;

    pub const END: u32 = 0x0023_d570;

    /// The switch's jump table (states 1..=0x38) in `.rodata`.
    pub const JUMP_TABLE: u32 = 0x0047_c1a0;

    /// The word at `gp - 0x478` that most states set to 1 or clear.
    pub const GP_FLAG: u32 = 0x478;

    /// The jump table's length: states 1..=0x38, indexed by `state - 1`.
    pub const JUMP_TABLE_LEN: u64 = 0x38;

    /// The UStr buffer state 0xf prints the save's file name into.
    pub const SAVE_NAME: u32 = 0x134;

    /// `"%s-%s%04d"` and `"data/icon"` in `.rodata`.
    pub const NAME_FORMAT: u32 = 0x0047_c178;

    pub const ICON_PATH: u32 = 0x0047_c188;
}

/// The paths out of `MCManager_v01`'s switch, in the order the compiled
/// tails run them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum McV01Tail {
    /// 0x23d548: clear the `gp - 0x478` word, then record the state.
    Clear,
    /// 0x23d54c: record the state at `mState` (+0x130).
    Record,
    /// 0x23d550: the state is already recorded (by the arm, often in a
    /// delay slot).
    AlreadyRecorded,
    /// The state is left as it was (s0 reloaded in the delay slot).
    Kept,
}

/// The word at `gp - 0x478`.
#[inline]
pub(crate) fn mcv01_flag(c: &Cpu) -> Addr {
    Addr((c.g[GP][0] as u32).wrapping_sub(mc_v01::GP_FLAG))
}

/// `mState = state` (the state is in s4).
#[inline]
pub(crate) fn mcv01_record(c: &mut Cpu) {
    let state = c.g[S4][0];
    mcus_at(r32(c, S3), mcus::STATE).sw(c, state);
}

/// `lui at, 0x3f80; mtc1 at, $f`: 1.0f in FPU register `f`.
#[inline]
pub(crate) fn mcv01_one(c: &mut Cpu, f: usize) {
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, f);
}

/// `lwc1 $f, -off(gp)`.
#[inline]
pub(crate) fn mcv01_gp_float(c: &mut Cpu, f: usize, off: u32) {
    let a = (c.g[GP][0] as u32).wrapping_sub(off);
    c.lwc1(f, a);
}

/// 0x23d404: f0 and f1 to +0x110 and +0x114.
pub(crate) fn mcv01_ramp(c: &mut Cpu) {
    c.cycles += 3;
    let a = mcus_at(r32(c, S3), mcus::RAMP).0;
    c.swc1(0, a);
    let a = mcus_at(r32(c, S3), mcus::RAMP_STEP).0;
    c.swc1(1, a);
}

/// 0x23d394: the card driver call shared by several states (the driver in a2,
/// its vtable in v0): `a0 = a2 + vt[off].delta`, call `vt[off].fn`, then record
/// the state.
pub(crate) fn mcv01_card_call(c: &mut Cpu, off: u32) -> Flow {
    c.cycles += 4;
    let vt = r32(c, V0);
    c.g[A0][0] = Addr(vt.wrapping_add(off)).lh(c);
    c.g[V1][0] = Addr(vt.wrapping_add(off + 4)).lw(c);
    let target = r32(c, V1);
    c.g[A0][0] = sx(r32(c, A2).wrapping_add(r32(c, A0)));
    call_ptr(c, target, 0x0023_d39c)?;
    mcv01_record(c);
    Ok(())
}

/// 0x23d35c: the state timer = v0, call the callback in v1, record the state.
pub(crate) fn mcv01_wait_call(c: &mut Cpu) -> Flow {
    c.cycles += 4;
    let target = r32(c, V1);
    let wait = c.g[V0][0];
    mcus_at(r32(c, S3), mc::WAIT).sw(c, wait);
    call_ptr(c, target, 0x0023_d364)?;
    mcv01_record(c);
    Ok(())
}

/// 0x23d3f0: call the callback in v0, then 1.0f and the `gp - 0x5138`
/// constant to +0x110/+0x114.
pub(crate) fn mcv01_call_ramp(c: &mut Cpu) -> Flow {
    c.cycles += 5;
    let target = r32(c, V0);
    call_ptr(c, target, 0x0023_d3f8)?;
    mcv01_one(c, 0);
    mcv01_gp_float(c, 1, 0x5138);
    mcv01_ramp(c);
    Ok(())
}

/// 0x23d540: call the callback in v0 (the `gp - 0x478` word is cleared after).
pub(crate) fn mcv01_call_clear(c: &mut Cpu) -> Flow {
    c.cycles += 2;
    let target = r32(c, V0);
    call_ptr(c, target, 0x0023_d548)
}

/// Call the callback word at `self + off` returning to `ret`, then record the
/// state.
pub(crate) fn mcv01_callback(c: &mut Cpu, off: u32, ret: u32) -> Flow {
    c.cycles += 5;
    c.g[V0][0] = mcus_at(r32(c, S3), off).lw(c);
    let target = r32(c, V0);
    call_ptr(c, target, ret)?;
    mcv01_record(c);
    Ok(())
}

/// State 0xf's format string: `s2 = self + 0x134`, `s1 = sp + 0x400`,
/// `UStr_FromAscii_2(s1, "%s-%s%04d")` returning to `ret`, then
/// `s0 = sp + 0x200`.
pub(crate) fn mcv01_name_format(c: &mut Cpu, ret: u32) -> Flow {
    c.g[S2][0] = sx(r32(c, S3).wrapping_add(mc_v01::SAVE_NAME));
    c.g[S1][0] = sx(sp(c).wrapping_add(0x400));
    c.g[A1][0] = sx(mc_v01::NAME_FORMAT);
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, callee::USTR_FROM_ASCII_2.addr, ret)?;
    c.g[S0][0] = sx(sp(c).wrapping_add(0x200));
    Ok(())
}

/// The shared tails (0x23d548, 0x23d54c, 0x23d550) and the epilogue: reload
/// s0..s4 and `ra`, pop the 0x660 frame and return.
pub(crate) fn mcv01_finish(c: &mut Cpu, frame: Frame, tail: McV01Tail) {
    let mut tail = tail;
    if tail == McV01Tail::Clear {
        c.cycles += 1;
        mcv01_flag(c).sw(c, 0);
        tail = McV01Tail::Record;
    }
    if tail == McV01Tail::Record {
        c.cycles += 1;
        mcv01_record(c);
        tail = McV01Tail::AlreadyRecorded;
    }
    if tail == McV01Tail::AlreadyRecorded {
        c.cycles += 1;
    }
    frame.restore(c, S0, 0x650);
    c.cycles += 7;
    frame.restore(c, S1, 0x640);
    frame.restore(c, S2, 0x630);
    frame.restore(c, S3, 0x620);
    frame.restore(c, S4, 0x610);
    frame.restore_ra(c, 0x600);
    frame.close(c);
}

/// `void MCManager_v01(MCManager *self, int state)` (0x23cf38): enter `state`
/// (virtual method 1, slot +8 of the vtable at `mcus::MSG`). Runs the state's
/// entry work through `mc_v01::JUMP_TABLE` (read from guest memory, as the
/// compiled `jr` does), then records the state in `mcus::STATE`. States 0x32
/// and 0x34, and 0x33 while the card is busy (it posts 0x35 instead), leave
/// `mcus::STATE` as it was; values outside 1..=0x38 only record the state.
pub fn mc_manager_v01(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame { size: 0x660 };
        let tail = loop {
            c.cycles += 12;
            Frame::open(c, 0x660);
            frame.save(c, S4, 0x610);
            c.g[S4][0] = c.g[A1][0];
            frame.save(c, S3, 0x620);
            c.g[V1][0] = sx(r32(c, S4).wrapping_sub(1));
            frame.save(c, S0, 0x650);
            frame.save(c, S1, 0x640);
            c.g[S3][0] = c.g[A0][0];
            frame.save(c, S2, 0x630);
            c.g[V0][0] = (c.g[V1][0] < mc_v01::JUMP_TABLE_LEN) as u64;
            let in_table = c.g[V0][0] != 0;
            frame.save_ra(c, 0x600);
            if !in_table {
                break McV01Tail::Record;
            }
            c.cycles += 7;
            c.g[V0][0] = 0x48_0000;
            c.g[V1][0] = sx(r32(c, V1) << 2);
            c.g[V0][0] = sx(mc_v01::JUMP_TABLE);
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
            c.g[A0][0] = Addr(r32(c, V1)).lw(c);
            let block = r32(c, A0);
            let tail = match block {
                mc_v01::ENTRY => {
                    // A table word naming the entry restarts the function
                    // (prologue and all), after any due event.
                    if event_due(c) {
                        deliver_event_here(c, mc_v01::ENTRY);
                    }
                    continue;
                }
                0x0023_cf84 => {
                    // State 1: update step 1, clear the pending operations.
                    c.cycles += 10;
                    mcv01_flag(c).sw(c, 0);
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = 1;
                    callee::MC_MANAGER_SET_MODE.call(c, 0x0023_cf94)?;
                    c.g[V0][0] = 0xffff_ffff_ffff_ffff;
                    mcus_at(r32(c, S3), 0xc4).sw(c, 0);
                    let none = c.g[V0][0];
                    mcus_at(r32(c, S3), 0xfc).sw(c, none);
                    mcus_at(r32(c, S3), mcus::SAVE).sw(c, 0);
                    mcus_at(r32(c, S3), mcus::DELETE).sw(c, 0);
                    McV01Tail::Record
                }
                0x0023_cfac => {
                    // State 0x31: ask for the selected slot's card info.
                    c.cycles += 6;
                    mcus_at(r32(c, S3), mcus::CARD_CHANGED).sw(c, 0);
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = mcus_at(r32(c, S3), mcus::SELECTED).lw(c);
                    callee::MC_MANAGER_REQUEST_CARD_INFO.call(c, 0x0023_cfbc)?;
                    c.g[V0][0] = 1;
                    c.cycles += 2;
                    let one = c.g[V0][0];
                    mcus_at(r32(c, S3), mcus::CHECK_CARD).sw(c, one);
                    McV01Tail::Record
                }
                0x0023_cfc4 => {
                    // State 0x32: reread the selected slot's directory; clear
                    // its plugged-in flag when driver slot 0x1a8 says no; run
                    // the callback at +0x90. mState is left alone.
                    c.cycles += 12;
                    c.g[V0][0] = mcus_at(r32(c, S3), mcus::SELECTED).lw(c);
                    c.g[A0][0] = c.g[S3][0];
                    let slot = c.g[V0][0];
                    mcus_at(r32(c, S3), mcus::CURR_CHECK).sw(c, slot);
                    callee::MC_MANAGER_READ_CURRENT_DIR_INFO.call(c, 0x0023_cfd4)?;
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A1);
                    mcus_card_call(c, A1, V1, V0, mcus::VT_CAN_SAVE, 0x0023_cfec)?;
                    if c.g[V0][0] == 0 {
                        c.cycles += 6;
                        c.g[V0][0] = mcus_at(r32(c, S3), mcus::CURR_CHECK).lw(c);
                        c.g[V1][0] = mcus::DEVICE_SIZE;
                        c.mult(0, A0, V0, V1);
                        c.g[V0][0] = sx(r32(c, A0).wrapping_add(r32(c, S3)));
                        Addr(r32(c, V0).wrapping_add(mcus::DEVICE_PLUGGED_IN)).sw(c, 0);
                    }
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x90).lw(c);
                    c.cycles += 4;
                    let target = r32(c, V0);
                    call_ptr(c, target, 0x0023_d014)?;
                    McV01Tail::Kept
                }
                0x0023_d01c => {
                    // State 0x33: while the card is busy post state 0x35
                    // (mState left alone), else ask for the directory list.
                    c.cycles += 9;
                    mcus_at(r32(c, S3), mcus::CARD_CHANGED).sw(c, 0);
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A1);
                    mcus_card_call(c, A1, V1, V0, mcus::VT_BUSY, 0x0023_d038)?;
                    let idle = c.g[V0][0] == 0;
                    c.g[A1][0] = 0x35;
                    if !idle {
                        c.cycles += 7;
                        c.g[V0][0] = mcus_at(r32(c, S3), mcus::MSG).lw(c);
                        let vt = r32(c, V0);
                        c.g[A0][0] = Addr(vt.wrapping_add(8)).lh(c);
                        c.g[V1][0] = Addr(vt.wrapping_add(0xc)).lw(c);
                        let target = r32(c, V1);
                        c.g[A0][0] = sx(r32(c, S3).wrapping_add(r32(c, A0)));
                        call_ptr(c, target, 0x0023_d054)?;
                        McV01Tail::Kept
                    } else {
                        c.cycles += 6;
                        let m = r32(c, S3);
                        mcus_load_card(c, m, A2);
                        c.g[A1][0] = sx(r32(c, S3).wrapping_add(0x1b4));
                        c.g[V0][0] = Addr(r32(c, A2)).lw(c);
                        mcv01_card_call(c, 0x38)?;
                        McV01Tail::AlreadyRecorded
                    }
                }
                0x0023_d074 => {
                    // State 0x34: the callback at +0x94; mState is left alone.
                    c.cycles += 5;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x94).lw(c);
                    let target = r32(c, V0);
                    call_ptr(c, target, 0x0023_d080)?;
                    McV01Tail::Kept
                }
                0x0023_d088 => {
                    // State 2: wait 90 updates.
                    c.cycles += 6;
                    mcv01_one(c, 0);
                    c.g[V0][0] = 0x5a;
                    mcv01_gp_float(c, 1, 0x5148);
                    let wait = c.g[V0][0];
                    mcus_at(r32(c, S3), mc::WAIT).sw(c, wait);
                    mcv01_ramp(c);
                    McV01Tail::Record
                }
                0x0023_d0a0 => {
                    // State 3: unless the card is busy or a check is already
                    // pending, start a check of the selected slot.
                    c.cycles += 8;
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A1);
                    mcus_card_call(c, A1, V1, V0, mcus::VT_BUSY, 0x0023_d0b8)?;
                    if c.g[V0][0] != 0 {
                        mcv01_record(c);
                        McV01Tail::AlreadyRecorded
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = mcus_at(r32(c, S3), mcus::CHECK_CARD).lw(c);
                        if c.g[V0][0] != 0 {
                            mcv01_record(c);
                            McV01Tail::AlreadyRecorded
                        } else {
                            c.cycles += 8;
                            let m = r32(c, S3);
                            mcus_load_card(c, m, A2);
                            c.g[A1][0] = mcus_at(r32(c, S3), mcus::SELECTED).lw(c);
                            mcus_card_call(c, A2, V0, V1, mcus::VT_SET_CHECK_DEVICE, 0x0023_d0e8)?;
                            c.g[V0][0] = 1;
                            c.cycles += 2;
                            let one = c.g[V0][0];
                            mcus_at(r32(c, S3), mcus::CHECK_CARD).sw(c, one);
                            McV01Tail::Record
                        }
                    }
                }
                0x0023_d0f4 => {
                    // State 0x18: delete pending; the callback at +0x54.
                    c.cycles += 11;
                    mcv01_one(c, 1);
                    c.g[V0][0] = 1;
                    mcv01_gp_float(c, 0, 0x5144);
                    c.g[V1][0] = mcus_at(r32(c, S3), 0x54).lw(c);
                    let one = c.g[V0][0];
                    mcus_at(r32(c, S3), mcus::DELETE).sw(c, one);
                    let a = mcus_at(r32(c, S3), mcus::RAMP).0;
                    c.swc1(1, a);
                    let a = mcus_at(r32(c, S3), mcus::RAMP_STEP).0;
                    c.swc1(0, a);
                    let target = r32(c, V1);
                    call_ptr(c, target, 0x0023_d118)?;
                    mcv01_record(c);
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d120 => {
                    // State 6: list the card's directory into +0x1b4.
                    c.cycles += 7;
                    mcus_at(r32(c, S3), mcus::CARD_CHANGED).sw(c, 0);
                    c.g[A1][0] = sx(r32(c, S3).wrapping_add(0x1b4));
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A2);
                    c.g[V0][0] = Addr(r32(c, A2)).lw(c);
                    mcv01_card_call(c, 0x38)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d13c => {
                    // State 0xb: start the format (driver slot 0x40), wait 120.
                    c.cycles += 16;
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A1);
                    c.g[V0][0] = 1;
                    let one = c.g[V0][0];
                    mcv01_flag(c).sw(c, one);
                    mcus_card_call(c, A1, V1, V0, 0x40, 0x0023_d15c)?;
                    mcv01_one(c, 1);
                    c.g[V0][0] = 0x78;
                    mcv01_gp_float(c, 0, 0x5140);
                    let a = mcus_at(r32(c, S3), mcus::RAMP).0;
                    c.swc1(1, a);
                    let a = mcus_at(r32(c, S3), mcus::RAMP_STEP).0;
                    c.swc1(0, a);
                    let wait = c.g[V0][0];
                    mcus_at(r32(c, S3), mc::WAIT).sw(c, wait);
                    McV01Tail::Record
                }
                0x0023_d17c => {
                    // State 0xd: build the save title for the file cursor,
                    // then (as state 0x23) clear the timer.
                    c.cycles += 7;
                    c.g[V0][0] = 1;
                    c.g[A1][0] = mcus_at(r32(c, S3), mcus::FILE_CURSOR).lw(c);
                    let one = c.g[V0][0];
                    mcv01_flag(c).sw(c, one);
                    c.g[A0][0] = c.g[S3][0];
                    callee::MC_MANAGER_BUILD_SAVE_TITLE.call(c, 0x0023_d190)?;
                    mcus_at(r32(c, S3), 0x10c).sw(c, 0);
                    mcus_at(r32(c, S3), 0xe4).sw(c, 0);
                    c.cycles += 2;
                    mcus_at(r32(c, S3), mc::WAIT).sw(c, 0);
                    McV01Tail::Record
                }
                0x0023_d198 => {
                    // State 0x23: clear the timer.
                    c.cycles += 2;
                    mcus_at(r32(c, S3), mc::WAIT).sw(c, 0);
                    McV01Tail::Record
                }
                0x0023_d1a0 => {
                    // State 0xe: delete pending; driver slot 0x50 with the
                    // file cursor.
                    c.cycles += 7;
                    c.g[V1][0] = 1;
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A2);
                    let one = c.g[V1][0];
                    mcus_at(r32(c, S3), mcus::DELETE).sw(c, one);
                    c.g[A1][0] = mcus_at(r32(c, S3), mcus::FILE_CURSOR).lw(c);
                    c.g[V0][0] = Addr(r32(c, A2)).lw(c);
                    mcv01_flag(c).sw(c, one);
                    c.cycles += 2;
                    mcv01_card_call(c, 0x50)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d1bc => {
                    // State 0xf: print the save's file name into +0x134
                    // (`"%s-%s%04d"`: product code, the save type tag for
                    // the save mode, and the file cursor + 1; in save mode 2
                    // the number is 1 and the two strings trade scratch
                    // buffers), then driver slot 0x138 with `"data/icon"`
                    // and slot 0x118 with the name.
                    c.cycles += 3;
                    c.g[V1][0] = mcus_at(r32(c, S3), mcus::SAVE_MODE).lw(c);
                    let mode = c.g[V1][0];
                    c.g[V0][0] = 2;
                    if mode == 0 {
                        c.cycles += 13;
                        c.g[A2][0] = c.g[SP][0];
                        c.g[A3][0] = 0x100;
                        c.g[A1][0] = 0;
                        c.g[A0][0] = c.g[S3][0];
                        callee::MC_MANAGER_GET_SAVE_TYPE_TAG.call(c, 0x0023_d1dc)?;
                        mcv01_name_format(c, 0x0023_d1f4)?;
                    } else {
                        c.cycles += 2;
                        c.g[A2][0] = c.g[SP][0];
                        if mode != c.g[V0][0] {
                            c.cycles += 11;
                            c.g[A3][0] = 0x100;
                            c.g[A1][0] = 1;
                            c.g[A0][0] = c.g[S3][0];
                            callee::MC_MANAGER_GET_SAVE_TYPE_TAG.call(c, 0x0023_d268)?;
                            mcv01_name_format(c, 0x0023_d280)?;
                        } else {
                            c.cycles += 21;
                            c.g[S1][0] = sx(sp(c).wrapping_add(0x400));
                            c.g[A1][0] = sx(mc_v01::NAME_FORMAT);
                            c.g[A0][0] = c.g[S1][0];
                            call_ptr(c, callee::USTR_FROM_ASCII_2.addr, 0x0023_d218)?;
                            c.g[S2][0] = sx(r32(c, S3).wrapping_add(mc_v01::SAVE_NAME));
                            c.g[A0][0] = c.g[SP][0];
                            c.g[A1][0] = 0x200;
                            callee::MC_MANAGER_GET_PRODUCT_CODE.call(c, 0x0023_d228)?;
                            c.g[S0][0] = sx(sp(c).wrapping_add(0x200));
                            c.g[A0][0] = c.g[S3][0];
                            c.g[A1][0] = 2;
                            c.g[A2][0] = c.g[S0][0];
                            c.g[A3][0] = 0x200;
                            callee::MC_MANAGER_GET_SAVE_TYPE_TAG.call(c, 0x0023_d240)?;
                            c.g[A1][0] = c.g[S1][0];
                            c.g[A3][0] = c.g[S0][0];
                            c.g[A2][0] = c.g[SP][0];
                            c.g[A0][0] = c.g[S2][0];
                            c.g[T0][0] = 1;
                        }
                    }
                    // Modes other than 2 continue at 0x23d284; mode 2 jumps
                    // past it.
                    if mode != 2 {
                        // 0x23d284: the product code, numbered cursor + 1.
                        c.cycles += 9;
                        c.g[A1][0] = 0x100;
                        c.g[A0][0] = c.g[S0][0];
                        callee::MC_MANAGER_GET_PRODUCT_CODE.call(c, 0x0023_d290)?;
                        c.g[T0][0] = mcus_at(r32(c, S3), mcus::FILE_CURSOR).lw(c);
                        c.g[A1][0] = c.g[S1][0];
                        c.g[A0][0] = c.g[S2][0];
                        c.g[A3][0] = c.g[SP][0];
                        c.g[A2][0] = c.g[S0][0];
                        c.g[T0][0] = sx(r32(c, T0).wrapping_add(1));
                    }
                    // 0x23d2a8: UStr_Sprintf(self+0x134, fmt, a2, a3, t0).
                    c.cycles += 20;
                    call_ptr(c, callee::U_STR_SPRINTF.addr, 0x0023_d2b0)?;
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A3);
                    c.g[A1][0] = sx(mc_v01::ICON_PATH);
                    c.g[A2][0] = 0;
                    mcus_card_call(c, A3, V0, V1, 0x138, 0x0023_d2d4)?;
                    c.g[A1][0] = c.g[S2][0];
                    c.g[V1][0] = 1;
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A2);
                    let one = c.g[V1][0];
                    mcv01_flag(c).sw(c, one);
                    mcus_at(r32(c, S3), 0x118).sw(c, one);
                    c.g[V0][0] = Addr(r32(c, A2)).lw(c);
                    mcv01_card_call(c, 0x118)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d2f8 => {
                    // State 0x11: wait 60 updates; the callback at +0x0.
                    c.cycles += 3;
                    c.g[V0][0] = 0x3c;
                    c.g[V1][0] = mcus_at(r32(c, S3), 0).lw(c);
                    mcv01_wait_call(c)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d304 => {
                    // State 0x1f: driver slot 0x70 with the file cursor and
                    // +0x234; word 0x4d at +0xe8; the callback at +0x14.
                    c.cycles += 20;
                    mcv01_one(c, 1);
                    c.g[A2][0] = sx(r32(c, S3).wrapping_add(0x234));
                    mcv01_gp_float(c, 0, 0x513c);
                    let a = mcus_at(r32(c, S3), mcus::RAMP).0;
                    c.swc1(1, a);
                    let a = mcus_at(r32(c, S3), mcus::RAMP_STEP).0;
                    c.swc1(0, a);
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A3);
                    c.g[A1][0] = mcus_at(r32(c, S3), mcus::FILE_CURSOR).lw(c);
                    mcus_card_call(c, A3, V0, V1, MEMCARD_CARD_VT_SLOT_NAME, 0x0023_d338)?;
                    c.g[A0][0] = 0x4d;
                    mcus_at(r32(c, S3), 0x10c).sw(c, 0);
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x14).lw(c);
                    let target = r32(c, V0);
                    let word = c.g[A0][0];
                    mcus_at(r32(c, S3), 0xe8).sw(c, word);
                    call_ptr(c, target, 0x0023_d34c)?;
                    mcv01_record(c);
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d354 => {
                    // State 0x20: wait 60 updates; the callback at +0x18.
                    c.cycles += 2;
                    c.g[V0][0] = 0x3c;
                    c.g[V1][0] = mcus_at(r32(c, S3), 0x18).lw(c);
                    mcv01_wait_call(c)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d36c => {
                    // State 0x19: delete pending, wait 60 updates; driver
                    // slot 0x50 with the file cursor.
                    c.cycles += 8;
                    c.g[V0][0] = 1;
                    c.g[V1][0] = 0x3c;
                    let one = c.g[V0][0];
                    mcus_at(r32(c, S3), mcus::DELETE).sw(c, one);
                    mcv01_flag(c).sw(c, one);
                    let wait = c.g[V1][0];
                    mcus_at(r32(c, S3), mc::WAIT).sw(c, wait);
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A2);
                    c.g[A1][0] = mcus_at(r32(c, S3), mcus::FILE_CURSOR).lw(c);
                    c.g[V0][0] = Addr(r32(c, A2)).lw(c);
                    c.cycles += 2;
                    mcv01_card_call(c, 0x50)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d3a4 => {
                    // State 0x1b: no delete pending.
                    c.cycles += 2;
                    mcus_at(r32(c, S3), mcus::DELETE).sw(c, 0);
                    McV01Tail::Clear
                }
                0x0023_d3ac => {
                    // State 0x1c: no delete pending; the callback at +0x34.
                    c.cycles += 6;
                    mcus_at(r32(c, S3), mcus::DELETE).sw(c, 0);
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x34).lw(c);
                    let target = r32(c, V0);
                    call_ptr(c, target, 0x0023_d3bc)?;
                    mcv01_flag(c).sw(c, 0);
                    McV01Tail::Record
                }
                0x0023_d3c4 => {
                    // State 0x13: word 1 at +0xdc, -1 at +0xfc.
                    c.cycles += 6;
                    mcv01_flag(c).sw(c, 0);
                    c.g[V0][0] = 1;
                    c.g[V1][0] = 0xffff_ffff_ffff_ffff;
                    let one = c.g[V0][0];
                    mcus_at(r32(c, S3), 0xdc).sw(c, one);
                    let none = c.g[V1][0];
                    mcus_at(r32(c, S3), 0xfc).sw(c, none);
                    McV01Tail::Record
                }
                0x0023_d3dc => {
                    // State 0xa: the callback at +0x48, then the floats.
                    c.cycles += 2;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x48).lw(c);
                    mcv01_call_ramp(c)?;
                    McV01Tail::Record
                }
                0x0023_d3e4 => {
                    // State 0xc: the callback at +0x4c.
                    c.cycles += 2;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x4c).lw(c);
                    mcv01_call_clear(c)?;
                    McV01Tail::Clear
                }
                0x0023_d3ec => {
                    // State 9: the callback at +0x44, then the floats.
                    c.cycles += 1;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x44).lw(c);
                    mcv01_call_ramp(c)?;
                    McV01Tail::Record
                }
                0x0023_d410 => {
                    // State 0x14: the callback at +0x10.
                    c.cycles += 2;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x10).lw(c);
                    mcv01_call_clear(c)?;
                    McV01Tail::Clear
                }
                0x0023_d418 => {
                    // State 0x15: the callback at +0x60.
                    mcv01_callback(c, 0x60, 0x0023_d424)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d42c => {
                    // State 0x17: the callback at +0x5c.
                    mcv01_callback(c, 0x5c, 0x0023_d438)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d440 => {
                    // State 4: the callback at +0x3c.
                    mcv01_callback(c, 0x3c, 0x0023_d44c)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d454 => {
                    // State 0x24: the callback at +0x24, clear the timer.
                    c.cycles += 5;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x24).lw(c);
                    let target = r32(c, V0);
                    call_ptr(c, target, 0x0023_d460)?;
                    mcus_at(r32(c, S3), mc::WAIT).sw(c, 0);
                    McV01Tail::Record
                }
                0x0023_d468 => {
                    // State 0x25: the callback at +0x40.
                    mcv01_callback(c, 0x40, 0x0023_d474)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d47c => {
                    // State 0x16: the callback at +0x8c.
                    mcv01_callback(c, 0x8c, 0x0023_d488)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d490 => {
                    // State 0x27: the callback at +0x48.
                    c.cycles += 2;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x48).lw(c);
                    mcv01_call_clear(c)?;
                    McV01Tail::Clear
                }
                0x0023_d498 => {
                    // State 0x28: wait 120 updates; driver slot 0x40.
                    c.cycles += 17;
                    c.g[V0][0] = 1;
                    mcv01_one(c, 0);
                    mcv01_gp_float(c, 1, 0x5134);
                    c.g[V1][0] = 0x78;
                    let one = c.g[V0][0];
                    mcv01_flag(c).sw(c, one);
                    let a = mcus_at(r32(c, S3), mcus::RAMP).0;
                    c.swc1(0, a);
                    let a = mcus_at(r32(c, S3), mcus::RAMP_STEP).0;
                    c.swc1(1, a);
                    let wait = c.g[V1][0];
                    mcus_at(r32(c, S3), mc::WAIT).sw(c, wait);
                    let m = r32(c, S3);
                    mcus_load_card(c, m, A1);
                    mcus_card_call(c, A1, V0, V1, 0x40, 0x0023_d4d4)?;
                    mcv01_record(c);
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d4dc => {
                    // State 0x29: the callback at +0x4c.
                    c.cycles += 2;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x4c).lw(c);
                    mcv01_call_clear(c)?;
                    McV01Tail::Clear
                }
                0x0023_d4e4 => {
                    // State 0x2a: the callback at +0x50.
                    c.cycles += 2;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x50).lw(c);
                    mcv01_call_clear(c)?;
                    McV01Tail::Clear
                }
                0x0023_d4ec => {
                    // State 0x2b: the callback at +0x54.
                    c.cycles += 2;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0x54).lw(c);
                    mcv01_call_clear(c)?;
                    McV01Tail::Clear
                }
                0x0023_d4f4 => {
                    // State 0x2c: wait 60 updates, clear the word at +0x438.
                    c.cycles += 11;
                    c.g[V0][0] = 1;
                    mcv01_one(c, 0);
                    mcv01_gp_float(c, 1, 0x5130);
                    c.g[V1][0] = 0x3c;
                    let one = c.g[V0][0];
                    mcv01_flag(c).sw(c, one);
                    let a = mcus_at(r32(c, S3), mcus::RAMP).0;
                    c.swc1(0, a);
                    let a = mcus_at(r32(c, S3), mcus::RAMP_STEP).0;
                    c.swc1(1, a);
                    let wait = c.g[V1][0];
                    mcus_at(r32(c, S3), mc::WAIT).sw(c, wait);
                    mcus_at(r32(c, S3), 0x438).sw(c, 0);
                    McV01Tail::Record
                }
                0x0023_d520 => {
                    // States 5 and 0x30: the callback at +0x58.
                    mcv01_callback(c, 0x58, 0x0023_d52c)?;
                    McV01Tail::AlreadyRecorded
                }
                0x0023_d534 => {
                    // State 0x37: the callback at +0xa0.
                    c.cycles += 2;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0xa0).lw(c);
                    mcv01_call_clear(c)?;
                    McV01Tail::Clear
                }
                0x0023_d53c => {
                    // State 0x38: the callback at +0xa8.
                    c.cycles += 1;
                    c.g[V0][0] = mcus_at(r32(c, S3), 0xa8).lw(c);
                    mcv01_call_clear(c)?;
                    McV01Tail::Clear
                }
                // States 0x2d, 0x2e.
                0x0023_d548 => McV01Tail::Clear,
                // States without entry work.
                0x0023_d54c => McV01Tail::Record,
                _ => {
                    c.jump_out(block, mc_v01::ENTRY, mc_v01::END);
                    return Ok(());
                }
            };
            break tail;
        };
        mcv01_finish(c, frame, tail);
        Ok(())
    })
}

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

/// Post the code in `a1` to the manager's message sink: `v0` holds the sink
/// (`mcus::MSG`); its slot 8 (`{short delta; fn}`) is called with
/// `self + delta`, `self` in `this`.
pub(crate) fn mc_check_report(c: &mut Cpu, this: usize, ret: u32) -> Flow {
    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(8)).lh(c);
    c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0xc)).lw(c);
    let target = r32(c, V1);
    c.g[A0][0] = sx(r32(c, this).wrapping_add(r32(c, A0)));
    call_ptr(c, target, ret)
}

/// The card-ready probe of the check states: backend slots 0x1b8 and 0x1d0
/// answer non-zero, 0x198 and 0x1d8 zero, stopping at the first that does
/// not. `a1` holds the backend (`mcus::CARD`) and the first call's cycles
/// are charged by the caller; each later probe reloads it. A failed probe
/// loads `v0 = self->fail` when given. `self` is in `this`; `rets` are the
/// four return addresses.
pub(crate) fn mc_check_card_ready(
    c: &mut Cpu,
    this: usize,
    rets: [u32; 4],
    fail: Option<u32>,
) -> Result<bool, Unwound> {
    let probes = [
        (mcus::VT_CAN_LOAD, true),
        (mcus::VT_STATUS_BIT4, true),
        (mcus::VT_STATUS_BIT1_A, false),
        (mcus::VT_STATUS_BIT1_B, false),
    ];
    for (i, (slot, want)) in probes.into_iter().enumerate() {
        if i > 0 {
            c.cycles += 8;
            mcus_load_card(c, r32(c, this), A1);
        }
        mcus_card_call(c, A1, V1, V0, slot, rets[i])?;
        if (c.g[V0][0] != 0) != want {
            if let Some(off) = fail {
                c.g[V0][0] = mcus_at(r32(c, this), off).lw(c);
            }
            return Ok(false);
        }
    }
    Ok(true)
}

/// How `MCManager_State07_Check` leaves its body.
pub(crate) enum State07End {
    /// Straight to the epilogue (`s0` already reloaded).
    Return,
    /// Post `a1` to the sink in `v0`.
    Report,
    /// The delete-pressed tail (`v0` holds the hook at `+0x68`).
    DeleteCheck,
}

/// `void MCManager_State07_Check(MCManager *self)` (0x23f698): the save/load
/// screen's card check. Nothing while the periodic card poll
/// (`mcus::CHECK_CARD`) runs. Otherwise it reacts to the card status (the
/// no-card state, or posts 0x27, 0x30, 5, 0x17) and a changed card, then to
/// save pressed (0xa, 0x15, 0x37, 9 or 0xd when saving is allowed, else 0x16,
/// 0x17 or 0x14) and last to delete pressed (the cursor's name into `+0x234`,
/// post 0x18).
pub fn mc_manager_state07_check(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x230);
        frame.save(c, S1, 0x210);
        frame.save(c, S0, 0x220);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x200);
        c.g[V0][0] = mcus_at(r32(c, S1), mcus::CHECK_CARD).lw(c);
        let checking = c.g[V0][0] != 0;
        frame.restore(c, S0, 0x220);
        if !checking {
            let end = mc_state07_body(c, frame)?;
            match end {
                State07End::Return => {}
                State07End::Report => {
                    c.cycles += 6;
                    mc_check_report(c, S1, 0x0023_fa34)?;
                    frame.restore(c, S0, 0x220);
                }
                State07End::DeleteCheck => {
                    c.cycles += 4;
                    let hook = r32(c, V0);
                    call_ptr(c, hook, 0x0023_fa80)?;
                    let pressed = c.g[V0][0] != 0;
                    frame.restore(c, S0, 0x220);
                    if pressed {
                        c.cycles += 3;
                        c.g[V0][0] = mcus_at(r32(c, S1), mcus::DELETE_OK).lw(c);
                        let allowed = c.g[V0][0] != 0;
                        c.g[A2][0] = sx(r32(c, S1).wrapping_add(0x234));
                        if allowed {
                            c.cycles += 14;
                            mcus_load_card(c, r32(c, S1), A3);
                            c.g[A1][0] = mcus_at(r32(c, S1), mcus::FILE_CURSOR).lw(c);
                            mcus_card_call(c, A3, V0, V1, MEMCARD_CARD_VT_SLOT_NAME, 0x0023_fab0)?;
                            c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                            c.g[A1][0] = 0x18;
                            mc_check_report(c, S1, 0x0023_fac8)?;
                            frame.restore(c, S0, 0x220);
                        }
                    }
                }
            }
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x210);
        frame.restore_ra(c, 0x200);
        frame.close(c);
        Ok(())
    })
}

/// The head of `MCManager_State07_Check`'s slot-name loop.
pub(crate) const MC_STATE07_NAME_LOOP: u32 = 0x0023_f8ec;

/// [`mc_manager_state07_check`] after the card-poll test: returns how it ends.
pub(crate) fn mc_state07_body(c: &mut Cpu, frame: Frame) -> Result<State07End, Unwound> {
    c.cycles += 3;
    c.g[V0][0] = mcus_at(r32(c, S1), 0x128).lw(c);
    if c.g[V0][0] != 0 {
        c.cycles += 3;
        c.g[V0][0] = mcus_at(r32(c, S1), mcus::CARD_CHANGED).lw(c);
        let changed = c.g[V0][0] != 0;
        c.g[A1][0] = 0x38;
        if changed {
            c.cycles += 2;
            c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
            return Ok(State07End::Report);
        }
    }
    c.cycles += 8;
    c.g[A0][0] = c.g[S1][0];
    callee::MC_MANAGER_POLL_CARD_STATUS.call(c, 0x0023_f6e0)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[V0][0] = mcus_at(r32(c, S1), mcus::CB_SAVE_PRESSED).lw(c);
    let hook = r32(c, V0);
    call_ptr(c, hook, 0x0023_f6f0)?;
    'flags: {
        if c.g[V0][0] != 0 {
            break 'flags;
        }
        c.cycles += 2;
        if c.g[S0][0] == 0 {
            break 'flags;
        }
        c.cycles += 4;
        c.g[V1][0] = mcus_at(r32(c, S1), mcus::CARD_STATUS).lw(c);
        c.g[V0][0] = c.g[V1][0] & 8;
        let no_card = c.g[V0][0] != 0;
        c.g[V0][0] = c.g[V1][0] & 0x10;
        if no_card {
            c.cycles += 4;
            c.g[A0][0] = c.g[S1][0];
            callee::MC_MANAGER_SET_STATE_NO_CARD.call(c, 0x0023_f718)?;
            frame.restore(c, S0, 0x220);
            return Ok(State07End::Return);
        }
        c.cycles += 2;
        c.g[A1][0] = 0x27;
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
            return Ok(State07End::Report);
        }
        for (flag, code) in [(2, 0x30), (1, 5), (4, 0x17)] {
            c.cycles += 3;
            c.g[V0][0] = c.g[V1][0] & flag;
            c.g[A1][0] = code;
            if c.g[V0][0] != 0 {
                c.cycles += 2;
                c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                return Ok(State07End::Report);
            }
        }
        c.cycles += 1;
    }
    c.g[V0][0] = mcus_at(r32(c, S1), mcus::CARD_CHANGED).lw(c);
    c.cycles += 2;
    if c.g[V0][0] != 0 {
        c.cycles += 5;
        mcus_at(r32(c, S1), mcus::CARD_CHANGED).sw(c, 0);
        c.g[A0][0] = c.g[S1][0];
        callee::MC_MANAGER_RETURN_TO_SLOT_STATE.call(c, 0x0023_f784)?;
        frame.restore(c, S0, 0x220);
        return Ok(State07End::Return);
    }
    c.g[V0][0] = mcus_at(r32(c, S1), 0x6c).lw(c);
    c.cycles += 4;
    let hook = r32(c, V0);
    call_ptr(c, hook, 0x0023_f794)?;
    let quiet = c.g[V0][0] == 0;
    c.g[A1][0] = 1;
    if !quiet {
        c.cycles += 2;
        c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
        return Ok(State07End::Report);
    }
    c.cycles += 5;
    c.g[V0][0] = mcus_at(r32(c, S1), mcus::CB_SAVE_PRESSED).lw(c);
    let hook = r32(c, V0);
    call_ptr(c, hook, 0x0023_f7b0)?;
    if c.g[V0][0] == 0 {
        c.g[V0][0] = mcus_at(r32(c, S1), mcus::CB_DELETE_PRESSED).lw(c);
        return Ok(State07End::DeleteCheck);
    }
    'name_clash: {
        'post: {
            'not_allowed: {
                c.cycles += 7;
                c.g[AT][0] = 0x3f80_0000;
                c.mtc1(AT, 0);
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5124));
                c.g[V0][0] = mcus_at(r32(c, S1), mcus::SAVE_OK).lw(c);
                c.swc1(0, mcus_at(r32(c, S1), mcus::RAMP).0);
                let allowed = c.g[V0][0] != 0;
                c.swc1(1, mcus_at(r32(c, S1), mcus::RAMP_STEP).0);
                if !allowed {
                    break 'not_allowed;
                }
                'not_ready: {
                    c.cycles += 8;
                    mcus_load_card(c, r32(c, S1), A1);
                    let rets = [0x0023_f7ec, 0x0023_f80c, 0x0023_f82c, 0x0023_f84c];
                    if !mc_check_card_ready(c, S1, rets, Some(mcus::MSG))? {
                        break 'not_ready;
                    }
                    // Room for a new file: the cursor's slot used, or slot
                    // 0xa0 not below slot 0xb8 and slot 0xc8 non-zero.
                    c.cycles += 9;
                    mcus_load_card(c, r32(c, S1), A2);
                    c.g[A1][0] = mcus_at(r32(c, S1), mcus::FILE_CURSOR).lw(c);
                    mcus_card_call(c, A2, V1, V0, mcus::VT_FILE_EXISTS, 0x0023_f870)?;
                    let used = c.g[V0][0] != 0;
                    c.g[S0][0] = 0;
                    if !used {
                        c.cycles += 16;
                        mcus_load_card(c, r32(c, S1), A1);
                        mcus_card_call(c, A1, V1, V0, MEMCARD_CARD_VT_SAVE_SIZE, 0x0023_f890)?;
                        mcus_load_card(c, r32(c, S1), A1);
                        c.g[S0][0] = c.g[V0][0];
                        mcus_card_call(c, A1, V1, V0, mcus::VT_FREE_SPACE, 0x0023_f8ac)?;
                        c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                        let full = if c.g[V0][0] != 0 {
                            c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                            true
                        } else {
                            c.cycles += 8;
                            mcus_load_card(c, r32(c, S1), A1);
                            mcus_card_call(c, A1, V1, V0, 0xc8, 0x0023_f8d0)?;
                            let room = c.g[V0][0] != 0;
                            c.g[S0][0] = 0;
                            if !room {
                                c.cycles += 1;
                                c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                            }
                            !room
                        };
                        if full {
                            c.cycles += 2;
                            c.g[A1][0] = 0x15;
                            return Ok(State07End::Report);
                        }
                        c.cycles += 1;
                    }
                    c.cycles += 1;
                    mcus_load_card(c, r32(c, S1), A2);
                    // Slots 0..5 (s0): a used one other than the cursor with
                    // the same name clashes.
                    loop {
                        c.cycles += 8;
                        c.g[A1][0] = c.g[S0][0];
                        mcus_card_call(c, A2, V1, V0, mcus::VT_FILE_EXISTS, 0x0023_f904)?;
                        let free = c.g[V0][0] == 0;
                        c.g[A1][0] = c.g[S0][0];
                        // A free slot, or the cursor's own name: one cycle more.
                        let mut next = free;
                        if !free {
                            c.cycles += 12;
                            mcus_load_card(c, r32(c, S1), A3);
                            c.g[A2][0] = c.g[SP][0];
                            mcus_card_call(c, A3, V0, V1, MEMCARD_CARD_VT_SLOT_NAME, 0x0023_f928)?;
                            c.g[A0][0] = sx(r32(c, S1).wrapping_add(0x276));
                            c.g[A1][0] = c.g[SP][0];
                            call_ptr(c, callee::USTR_CMP, 0x0023_f934)?;
                            if c.g[V0][0] == 0 {
                                c.cycles += 3;
                                c.g[V0][0] = mcus_at(r32(c, S1), mcus::FILE_CURSOR).lw(c);
                                if c.g[S0][0] != c.g[V0][0] {
                                    c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                                    break 'name_clash;
                                }
                                next = true;
                            }
                        }
                        if next {
                            c.cycles += 1;
                        }
                        c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[S0][0] as i64) < 6) as u64;
                        let more = c.g[V0][0] != 0;
                        mcus_load_card(c, r32(c, S1), A2);
                        if !more {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, MC_STATE07_NAME_LOOP);
                        }
                    }
                    c.cycles += 8;
                    c.g[A1][0] = mcus_at(r32(c, S1), mcus::FILE_CURSOR).lw(c);
                    mcus_card_call(c, A2, V1, V0, mcus::VT_FILE_EXISTS, 0x0023_f970)?;
                    let free = c.g[V0][0] == 0;
                    c.g[A2][0] = sx(r32(c, S1).wrapping_add(0x234));
                    if !free {
                        c.cycles += 10;
                        mcus_load_card(c, r32(c, S1), A3);
                        c.g[A1][0] = mcus_at(r32(c, S1), mcus::FILE_CURSOR).lw(c);
                        mcus_card_call(c, A3, V0, V1, MEMCARD_CARD_VT_SLOT_NAME, 0x0023_f994)?;
                        c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                        c.g[A1][0] = 9;
                        return Ok(State07End::Report);
                    }
                    c.cycles += 3;
                    c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                    c.g[A1][0] = 0xd;
                    break 'post;
                }
                c.cycles += 2;
                c.g[A1][0] = 0xa;
                return Ok(State07End::Report);
            }
            // Saving not allowed.
            c.cycles += 9;
            mcus_load_card(c, r32(c, S1), A2);
            c.g[A1][0] = mcus_at(r32(c, S1), mcus::FILE_CURSOR).lw(c);
            mcus_card_call(c, A2, V1, V0, 0x208, 0x0023_f9d0)?;
            let quiet = c.g[V0][0] == 0;
            c.g[A1][0] = 0x16;
            if !quiet {
                c.cycles += 2;
                c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                break 'post;
            }
            c.cycles += 9;
            mcus_load_card(c, r32(c, S1), A2);
            c.g[A1][0] = mcus_at(r32(c, S1), mcus::FILE_CURSOR).lw(c);
            mcus_card_call(c, A2, V1, V0, 0x210, 0x0023_f9fc)?;
            let quiet = c.g[V0][0] == 0;
            c.g[A1][0] = 0x17;
            if quiet {
                c.cycles += 8;
                mcus_load_card(c, r32(c, S1), A1);
                mcus_card_call(c, A1, V1, V0, mcus::VT_CAN_SAVE, 0x0023_fa54)?;
                if c.g[V0][0] == 0 {
                    c.cycles += 7;
                    c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
                    c.g[A1][0] = 0x14;
                    mc_check_report(c, S1, 0x0023_fa74)?;
                }
                c.g[V0][0] = mcus_at(r32(c, S1), mcus::CB_DELETE_PRESSED).lw(c);
                return Ok(State07End::DeleteCheck);
            }
            c.cycles += 1;
            c.g[V0][0] = mcus_at(r32(c, S1), mcus::MSG).lw(c);
        }
        c.cycles += 6;
        mc_check_report(c, S1, 0x0023_fa18)?;
        c.g[V0][0] = mcus_at(r32(c, S1), mcus::CB_DELETE_PRESSED).lw(c);
        return Ok(State07End::DeleteCheck);
    }
    c.cycles += 1;
    c.g[A1][0] = 0x37;
    Ok(State07End::Report)
}

/// `void MCManager_State20_Load(MCManager *self)` (0x240130): one step of a
/// load. Counts the wait at `+0x108` down and stores the progress fraction at
/// `+0x10c`; then either the load is done (post 0x24, hook at `+0x2c`), or
/// the hooks at `+0x1c`/`+0x20` read the rest and `MCManager_FinishLoad`
/// follows, or it fails into `MCManager_CardSetState1E` and post 0x21.
pub fn mc_manager_state20_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 27;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        let wait = mcus_at(r32(c, S0), mc::WAIT);
        c.g[V0][0] = wait.lw(c);
        mcus_load_card(c, r32(c, S0), A1);
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
        let left = c.g[V0][0];
        wait.sw(c, left);
        mcus_card_call(c, A1, V1, V0, 0x90, 0x0024_0164)?;
        // Progress = slot 0x90 / +0xf0.
        c.mtc1(V0, 0);
        c.cvt_s_w(0, 0);
        mcus_load_card(c, r32(c, S0), A1);
        c.lwc1(1, r32(c, S0).wrapping_add(0xf0));
        c.cvt_s_w(1, 1);
        c.div_s(0, 0, 1);
        c.swc1(0, r32(c, S0).wrapping_add(0x10c));
        mcus_card_call(c, A1, V1, V0, 0x248, 0x0024_0194)?;
        let finished = c.g[V0][0] != 0;
        c.g[A1][0] = 0x24;
        if finished {
            c.cycles += 10;
            c.g[V0][0] = mcus_at(r32(c, S0), mcus::MSG).lw(c);
            mc_check_report(c, S0, 0x0024_01b0)?;
            c.g[V0][0] = mcus_at(r32(c, S0), 0x2c).lw(c);
            let hook = r32(c, V0);
            call_ptr(c, hook, 0x0024_01bc)?;
        } else {
            'other: {
                c.cycles += 9;
                mcus_load_card(c, r32(c, S0), A1);
                mcus_card_call(c, A1, V1, V0, 0xf8, 0x0024_01dc)?;
                c.g[V1][0] = 1;
                if c.g[V0][0] != c.g[V1][0] {
                    mcus_load_card(c, r32(c, S0), A1);
                    break 'other;
                }
                'set_1e: {
                    'finish: {
                        c.cycles += 5;
                        c.g[V1][0] = mcus_at(r32(c, S0), 0xe8).lw(c);
                        c.g[A0][0] = mcus_at(r32(c, S0), 0xf0).lw(c);
                        c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                        if c.g[V0][0] != 0 {
                            c.cycles += 5;
                            c.g[V0][0] = mcus_at(r32(c, S0), 0x1c).lw(c);
                            c.g[A0][0] = sx(r32(c, A0).wrapping_sub(r32(c, V1)));
                            let hook = r32(c, V0);
                            call_ptr(c, hook, 0x0024_0208)?;
                            if c.g[V0][0] != 0 {
                                frame.restore(c, S0, 0x10);
                                mc_state20_epilogue(c, frame);
                                return Ok(());
                            }
                            c.cycles += 2;
                            break 'finish;
                        }
                        c.g[V0][0] = mcus_at(r32(c, S0), 0x20).lw(c);
                        c.cycles += 4;
                        let hook = r32(c, V0);
                        call_ptr(c, hook, 0x0024_0220)?;
                        if c.g[V0][0] != 0 {
                            break 'set_1e;
                        }
                        c.cycles += 7;
                        mcus_load_card(c, r32(c, S0), A2);
                        c.g[A1][0] = mcus_at(r32(c, S0), mcus::FILE_CURSOR).lw(c);
                        mcus_card_call(c, A2, V0, V1, 0x140, 0x0024_0244)?;
                    }
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S0][0];
                    callee::MC_MANAGER_FINISH_LOAD.call(c, 0x0024_024c)?;
                    frame.restore(c, S0, 0x10);
                    mc_state20_epilogue(c, frame);
                    return Ok(());
                }
                c.cycles += 10;
                c.g[A0][0] = c.g[S0][0];
                callee::MC_MANAGER_CARD_SET_STATE_1E.call(c, 0x0024_025c)?;
                c.g[V0][0] = mcus_at(r32(c, S0), mcus::MSG).lw(c);
                c.g[A1][0] = 0x21;
                mc_check_report(c, S0, 0x0024_0274)?;
                frame.restore(c, S0, 0x10);
                mc_state20_epilogue(c, frame);
                return Ok(());
            }
            // a1 = the backend: finished by now?
            c.cycles += 7;
            mcus_card_call(c, A1, V1, V0, 0x248, 0x0024_0290)?;
            if c.g[V0][0] != 0 {
                c.cycles += 10;
                c.g[V0][0] = mcus_at(r32(c, S0), 0x2c).lw(c);
                let hook = r32(c, V0);
                call_ptr(c, hook, 0x0024_02a4)?;
                c.g[V1][0] = mcus_at(r32(c, S0), mcus::MSG).lw(c);
                c.g[A1][0] = 0x24;
                c.g[A0][0] = Addr(r32(c, V1).wrapping_add(8)).lh(c);
                c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0xc)).lw(c);
                let target = r32(c, V0);
                c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
                call_ptr(c, target, 0x0024_02bc)?;
            }
        }
        frame.restore(c, S0, 0x10);
        mc_state20_epilogue(c, frame);
        Ok(())
    })
}

/// [`mc_manager_state20_load`]'s epilogue: `ra`, pop the 0x20 frame, return.
pub(crate) fn mc_state20_epilogue(c: &mut Cpu, frame: Frame) {
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
}

/// Reload `s0` and leave through the 0x50 frame's shared epilogue.
pub(crate) fn mc_state1d_leave(c: &mut Cpu, frame: Frame) -> Flow {
    frame.restore(c, S0, 0x40);
    mcus_epilogue(c, frame);
    Ok(())
}

/// The shared report tail (0x240578): charge `cycles` for the branch that
/// got here, load the sink from `mcus::MSG`, post `a1` and leave.
pub(crate) fn mc_state1d_report(c: &mut Cpu, frame: Frame, cycles: u64) -> Flow {
    c.cycles += cycles;
    c.g[V0][0] = mcus_at(r32(c, S0), mcus::MSG).lw(c);
    c.cycles += 6;
    mc_check_report(c, S0, 0x0024_0588)?;
    mc_state1d_leave(c, frame)
}

/// `void MCManager_State1D_Check(MCManager *self)` (0x2402d0): the card check
/// of state 0x1d. Nothing while the periodic card poll (`mcus::CHECK_CARD`)
/// runs. Otherwise it reacts to the card status (the no-card state, a rescan,
/// or posts 0x27, 5, 0x17) and a changed card, runs the hook at `+0xa4` and,
/// still in 0x1d, handles load pressed (0x1f, 0x24 or 0x25), delete pressed
/// (post 0x18) and the hook at `+0x6c` (post 1).
pub fn mc_manager_state1d_check(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x20);
        frame.save(c, S3, 0x10);
        frame.save_ra(c, 0);
        c.g[V0][0] = mcus_at(r32(c, S0), mcus::CHECK_CARD).lw(c);
        if c.g[V0][0] != 0 {
            return mc_state1d_leave(c, frame);
        }

        // s2: quit. `+0xbc` and the hook set it in one shared block, `+0xc0`
        // in its branch's delay slot.
        c.cycles += 3;
        c.g[V0][0] = mcus_at(r32(c, S0), mcus::SAVE).lw(c);
        c.g[S2][0] = 0;
        let mut shared_set = c.g[V0][0] != 0;
        let mut quit = shared_set;
        if !quit {
            c.cycles += 3;
            c.g[V0][0] = mcus_at(r32(c, S0), mcus::DELETE).lw(c);
            if c.g[V0][0] != 0 {
                c.g[S2][0] = 1;
                quit = true;
            } else {
                c.cycles += 5;
                c.g[V0][0] = mcus_at(r32(c, S0), mcus::CB_LOAD_PRESSED).lw(c);
                call_ptr(c, r32(c, V0), 0x0024_031c)?;
                shared_set = c.g[V0][0] != 0;
                quit = shared_set;
            }
        }
        if shared_set {
            c.cycles += 1;
            c.g[S2][0] = 1;
        }
        if quit {
            c.cycles += 1;
        }
        c.g[S3][0] = mcus_at(r32(c, S0), mcus::CARD_STATUS).lw(c);

        // s1: the card is ready.
        c.cycles += 8;
        c.g[A0][0] = c.g[S0][0];
        callee::MC_MANAGER_POLL_CARD_STATUS.call(c, 0x0024_0334)?;
        c.g[S1][0] = c.g[V0][0];
        c.g[V0][0] = mcus_at(r32(c, S0), mcus::CB_LOAD_PRESSED).lw(c);
        call_ptr(c, r32(c, V0), 0x0024_0344)?;
        'card: {
            if c.g[V0][0] != 0 {
                break 'card;
            }
            c.cycles += 2;
            if c.g[S1][0] == 0 {
                break 'card;
            }
            c.cycles += 5;
            c.g[V0][0] = mcus_at(r32(c, S0), mcus::CARD_STATUS).lw(c);
            c.g[V1][0] = c.g[V0][0];
            c.g[V0][0] &= 8;
            if c.g[V0][0] != 0 {
                // Flag 8: no card, unless nothing asks for the no-card state.
                c.cycles += 3;
                c.g[V0][0] = mcus_at(r32(c, S0), 0x124).lw(c);
                let mut no_card = c.g[V0][0] != 0;
                if !no_card {
                    c.cycles += 5;
                    c.g[V0][0] = mcus_at(r32(c, S0), mcus::CB_LOAD_PRESSED).lw(c);
                    call_ptr(c, r32(c, V0), 0x0024_0380)?;
                    no_card = c.g[V0][0] != 0;
                }
                if !no_card {
                    c.cycles += 5;
                    c.g[V0][0] = mcus_at(r32(c, S0), mcus::CB_DELETE_PRESSED).lw(c);
                    call_ptr(c, r32(c, V0), 0x0024_0394)?;
                    no_card = c.g[V0][0] != 0;
                }
                if !no_card {
                    c.cycles += 2;
                    no_card = c.g[S2][0] != 0;
                    if !no_card {
                        c.g[V0][0] = mcus_at(r32(c, S0), mcus::CARD_STATUS).lw(c);
                    }
                }
                if no_card {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S0][0];
                    callee::MC_MANAGER_SET_STATE_NO_CARD.call(c, 0x0024_03ac)?;
                    return mc_state1d_leave(c, frame);
                }
            } else {
                c.g[V0][0] = mcus_at(r32(c, S0), 0x120).lw(c);
                // Word +0x120 and flag 0x10: post 0x27.
                c.cycles += 2;
                let off = c.g[V0][0] == 0;
                c.g[V0][0] = c.g[V1][0] & 0x10;
                if !off {
                    c.cycles += 2;
                    let clear = c.g[V0][0] == 0;
                    c.g[A1][0] = 0x27;
                    if !clear {
                        return mc_state1d_report(c, frame, 2);
                    }
                }
                // Flag 1: post 5.
                c.cycles += 3;
                c.g[V0][0] = c.g[V1][0] & 1;
                let clear = c.g[V0][0] == 0;
                c.g[A1][0] = 5;
                if !clear {
                    return mc_state1d_report(c, frame, 2);
                }
                // Word +0x11c and flag 4: post 0x17.
                c.cycles += 3;
                c.g[V0][0] = mcus_at(r32(c, S0), 0x11c).lw(c);
                let off = c.g[V0][0] == 0;
                c.g[V0][0] = c.g[V1][0] & 4;
                if !off {
                    c.cycles += 2;
                    let clear = c.g[V0][0] == 0;
                    c.g[A1][0] = 0x17;
                    if !clear {
                        return mc_state1d_report(c, frame, 2);
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = mcus_at(r32(c, S0), mcus::CARD_STATUS).lw(c);
            }

            // Rescan when flag 8 went away during the poll, or when the flags
            // are now 0 and the old ones had a flag other than 4.
            c.cycles += 4;
            c.g[V1][0] = c.g[V0][0];
            let no_card_now = c.g[V0][0] & 8 != 0;
            c.g[V0][0] = 0xffff_ffff_ffff_fffb;
            let mut rescan = false;
            if !no_card_now {
                c.cycles += 3;
                rescan = c.g[S3][0] & 8 != 0;
            }
            if !rescan {
                c.cycles += 2;
                let flags_set = c.g[V1][0] != 0;
                c.g[V0][0] = c.g[S3][0] & c.g[V0][0];
                if flags_set {
                    break 'card;
                }
                c.cycles += 2;
                if c.g[V0][0] == 0 {
                    break 'card;
                }
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S0][0];
            callee::MC_MANAGER_ON_CARD_SCANNED.call(c, 0x0024_0434)?;
            return mc_state1d_leave(c, frame);
        }

        c.cycles += 2;
        if c.g[S2][0] == 0 {
            c.cycles += 3;
            c.g[V0][0] = mcus_at(r32(c, S0), mcus::CARD_CHANGED).lw(c);
            if c.g[V0][0] != 0 {
                // The card changed: back to the slot state.
                c.cycles += 4;
                mcus_at(r32(c, S0), mcus::CARD_CHANGED).sw(c, 0);
                c.g[A0][0] = c.g[S0][0];
                callee::MC_MANAGER_RETURN_TO_SLOT_STATE.call(c, 0x0024_045c)?;
            }
            c.g[V0][0] = mcus_at(r32(c, S0), mcus::CARD_STATUS).lw(c);
            c.cycles += 3;
            c.g[V0][0] &= 8;
            let clear = c.g[V0][0] == 0;
            c.g[A1][0] = 0x31;
            if !clear {
                return mc_state1d_report(c, frame, 2);
            }
            c.cycles += 1;
        }
        c.g[V1][0] = mcus_at(r32(c, S0), 0xa4).lw(c);
        c.cycles += 6;
        call_ptr(c, r32(c, V1), 0x0024_0480)?;
        c.g[V0][0] = mcus_at(r32(c, S0), mcus::STATE).lw(c) ^ 0x1d;
        if c.g[V0][0] != 0 {
            return mc_state1d_leave(c, frame);
        }

        c.cycles += 5;
        c.g[V0][0] = mcus_at(r32(c, S0), mcus::CB_LOAD_PRESSED).lw(c);
        call_ptr(c, r32(c, V0), 0x0024_049c)?;
        if c.g[V0][0] != 0 {
            c.cycles += 3;
            c.g[V0][0] = mcus_at(r32(c, S0), mcus::LOAD_OK).lw(c);
            let clear = c.g[V0][0] == 0;
            c.g[A1][0] = 0x1f;
            if !clear {
                return mc_state1d_report(c, frame, 2);
            }
            c.cycles += 8;
            c.g[A1][0] = mcus_at(r32(c, S0), mcus::CARD).lw(c);
            mcus_card_call(c, A1, V1, V0, mcus::VT_CAN_SAVE, 0x0024_04d0)?;
            if c.g[V0][0] == 0 {
                c.g[A1][0] = 0x24;
                return mc_state1d_report(c, frame, 3);
            }
            c.g[A2][0] = mcus_at(r32(c, S0), mcus::CARD).lw(c);
            c.cycles += 8;
            c.g[A1][0] = mcus_at(r32(c, S0), mcus::FILE_CURSOR).lw(c);
            mcus_card_call(c, A2, V1, V0, mcus::VT_FILE_EXISTS, 0x0024_04fc)?;
            if c.g[V0][0] == 0 {
                c.g[A1][0] = 0x25;
                return mc_state1d_report(c, frame, 3);
            }
            c.g[A2][0] = mcus_at(r32(c, S0), mcus::CARD).lw(c);
            c.cycles += 8;
            c.g[A1][0] = mcus_at(r32(c, S0), mcus::FILE_CURSOR).lw(c);
            mcus_card_call(c, A2, V1, V0, 0x208, 0x0024_0528)?;
            let clear = c.g[V0][0] == 0;
            c.g[A1][0] = 0x25;
            if clear {
                c.cycles += 1;
                return mc_state1d_leave(c, frame);
            }
            return mc_state1d_report(c, frame, 2);
        }

        c.g[V0][0] = mcus_at(r32(c, S0), mcus::CB_DELETE_PRESSED).lw(c);
        c.cycles += 4;
        call_ptr(c, r32(c, V0), 0x0024_0540)?;
        if c.g[V0][0] != 0 {
            c.cycles += 3;
            c.g[V0][0] = mcus_at(r32(c, S0), mcus::DELETE_OK).lw(c);
            let clear = c.g[V0][0] == 0;
            c.g[A2][0] = sx(r32(c, S0).wrapping_add(0x234));
            if clear {
                c.cycles += 1;
                return mc_state1d_leave(c, frame);
            }
            c.cycles += 9;
            c.g[A3][0] = mcus_at(r32(c, S0), mcus::CARD).lw(c);
            c.g[A1][0] = mcus_at(r32(c, S0), mcus::FILE_CURSOR).lw(c);
            mcus_card_call(c, A3, V0, V1, MEMCARD_CARD_VT_SLOT_NAME, 0x0024_0570)?;
            c.g[A1][0] = 0x18;
            return mc_state1d_report(c, frame, 0);
        }

        c.g[V0][0] = mcus_at(r32(c, S0), 0x6c).lw(c);
        c.cycles += 4;
        call_ptr(c, r32(c, V0), 0x0024_0598)?;
        let clear = c.g[V0][0] == 0;
        c.g[A1][0] = 1;
        if !clear {
            c.cycles += 5;
            c.g[V0][0] = mcus_at(r32(c, S0), mcus::MSG).lw(c);
            mc_check_report(c, S0, 0x0024_05b4)?;
        }
        c.cycles += 1;
        mc_state1d_leave(c, frame)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::game::fe::fememcardcallbacks::MEMCARD_CARD_VT_SAVE_COUNT;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as SENTINEL_RA;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::zero;

    pub(crate) use crate::game::fe::feasyncfile::tests::pool_allocator_3 as pool_allocator;

    pub(crate) use crate::game::fe::feasyncfile::tests::w32;

    pub(crate) use crate::game::fe::feasyncfile::tests::MEM_HEAP;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    /// A `jr ra` stub the tests use for vtable slots whose result does not
    /// matter (`VfxVisualEffectsTest_Update`).
    pub(crate) const STUB: u32 = 0x0038_f7f8;

    /// A non-null, zeroed stand-in for the BE-library singleton at
    /// `gp - 0x1f04` (its lazy constructor would otherwise load from disc).
    pub(crate) const BE_LIBRARY: u32 = DATA + 0x1_f000;

    /// Globals most of these wrappers read: the BE library, and a small zeroed
    /// world (`world -> +0x84 -> +0xc`, rider count at `+0x7c`).
    pub(crate) fn globals(c: &mut Cpu) {
        c.bus.write32(GAME_GP - 0x1f04, BE_LIBRARY);
        let world = DATA + 0x2_0000;
        c.bus.write32(GAME_GP - 0x848, world);
        let game = world + 0x1000;
        c.bus.write32(world + 0x84, game);
        let race = world + 0x2000;
        c.bus.write32(game + 0xc, race);
        c.bus.write32(race + 0x7c, 0);
    }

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

    /// The zeroed BELibrary dummy and the world.
    pub(crate) const BE_2: u32 = DATA + 0x1_0000;

    pub(crate) const W: u32 = DATA + 0x1_4000;

    /// Tiny translated functions used as virtual-method targets.
    pub(crate) const RET_ZERO: u32 = 0x001a_8828;

    pub(crate) const RET_ONE: u32 = 0x001c_5dd0;

    pub(crate) fn wh(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    /// A vtable slot `{ short delta = 0; void (*fn)(); }`.
    pub(crate) fn ret_slot(c: &mut Cpu, vt: u32, off: u32, target: u32) {
        wh(c, vt + off, 0);
        w(c, vt + off + 4, target);
    }

    pub(crate) fn run_2(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = SENTINEL_RA as u64;
        c.pc = addr;
        f(c);
        // A setup call may unwind through a fake hook; that is fine for setup,
        // the port under test is compared separately.
        c.g[V0][0]
    }

    pub(crate) fn heap_init_2(c: &mut Cpu) {
        c.g[GP][0] = GAME_GP as u64;
        run_2(
            c,
            0x0031_ff60,
            ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000],
        );
    }

    /// Scrambled registers, the fake hooks, a game-like `gp`, the BE_2 singleton
    /// and a world with no riders.
    pub(crate) fn base_3(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        w(c, GAME_GP.wrapping_sub(0x1f04), BE_2);
        w(c, GAME_GP.wrapping_sub(0x1efc), 0);
        w(c, GAME_GP.wrapping_sub(0x848), W);
        let game = W + 0x1000;
        w(c, W + 0x84, game);
        let race = W + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x7c, 0);
        r
    }

    /// [`base_3`] plus a working pool allocator and dlmalloc arena.
    pub(crate) fn alloc_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = base_3(c, seed, salt, calls);
        pool_allocator(c);
        heap_init_2(c);
        r
    }

    // ------------------------------------------------------------- memcard

    /// A real function that returns 0 when its `+4` word is 0
    /// (`LocStringTable_ResolveString` over a zeroed object): used as a vtable
    /// slot_4 when a zero result drives a branch.
    pub(crate) const RET0: u32 = 0x002c_6dc0;

    // -------------------------------------------- memory-card format states

    // ------------------------------------------------------ song allocation

    // ---------------------------------------------------- media control mgr

    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;

    /// Zeroed manager at `DATA+0x400` with a backend holder/vtable and a
    /// crowd-manager vtable, like the movieplayer `mc_setup_2` fixture but
    /// with the first poll result steered by `poll` (`RET_ZERO` goes on to
    /// poll, `FAKE` reports finished).
    pub(crate) fn mgr(c: &mut Cpu, seed: u32, salt: u64, poll: u32) -> Rng {
        let r = machine(c, seed, salt, 0);
        globals(c);
        let this = MC_FIXTURE_THIS;
        zero(c, this, 0x800);
        let holder = DATA + 0x1000;
        let vt = MC_FIXTURE_CARD_VT;
        w32(c, this + mcus::CARD, holder);
        w32(c, holder, vt);
        ret_slot(c, vt, mcus::VT_BUSY, poll);
        let crowd = DATA + 0x1200;
        w32(c, this + mcus::MSG, crowd);
        ret_slot(c, crowd, 8, FAKE);
        ret_slot(c, crowd, 0xc, FAKE);
        c.g[A0][0] = sx(this);
        r
    }

    driven!(gen_prev_slot, ee::s06::f_00241540__generated);
    driven!(hand_prev_slot, mc_manager_prev_slot);

    #[test]
    fn mc_manager_prev_slot_matches() {
        check_events(gen_prev_slot, hand_prev_slot, 60, &|c, seed| {
            let mut r = machine(c, seed, 0x41540, 0);
            globals(c);
            let this = DATA + 0x400;
            zero(c, this, 0x800);
            let holder = DATA + 0x1000;
            let vt = DATA + 0x1100;
            w32(c, this + 0x434, holder);
            w32(c, holder, vt);
            // (idx, count, list) restricted to combos that terminate under an
            // always-zero hasChapter (verified with a stage-level simulator;
            // other combos spin forever even in the generated body).
            // hasChapter returns 0 on even seeds (loop + events) and FAKE on
            // odd seeds (immediate exit).
            let (idx, count, list) = match seed % 8 {
                0 => (0, -1, 0),
                1 => (0, 2, 1),
                2 => (1, 2, 0),
                3 => (0, 3, 1),
                4 => (1, 4, 0),
                5 => (2, 4, 0),
                6 => (3, 4, 0),
                _ => (1, 3, 1),
            };
            ret_slot(c, vt, 0x1a0, if seed % 2 == 0 { RET_ZERO } else { FAKE });
            w32(c, this + 0x428, idx as u32);
            w32(
                c,
                this + 0x424,
                if count < 0 { 0xffff_ffff } else { count as u32 },
            );
            w32(c, this + 0x100, list as u32);
            c.g[A0][0] = sx(this);
            schedule(c, &mut r, seed, 0x0024_1540)
        });
    }

    driven!(gen_next_slot, ee::s06::f_00241400__generated);
    driven!(hand_next_slot, mc_manager_next_slot);

    #[test]
    fn mc_manager_next_slot_matches() {
        check_events(gen_next_slot, hand_next_slot, 60, &|c, seed| {
            let mut r = machine(c, seed, 0x41400, 0);
            globals(c);
            let this = DATA + 0x400;
            zero(c, this, 0x800);
            let holder = DATA + 0x1000;
            let vt = DATA + 0x1100;
            w32(c, this + 0x434, holder);
            w32(c, holder, vt);
            // (idx, count, list) restricted to combos that terminate under an
            // always-zero hasChapter (verified with a stage-level simulator;
            // other combos spin forever even in the generated body).
            // hasChapter returns 0 on even seeds (loop + events) and FAKE on
            // odd seeds (immediate exit).
            let (idx, count, list) = match seed % 8 {
                0 => (0, -1, 0),
                1 => (0, 2, 1),
                2 => (1, 2, 0),
                3 => (0, 3, 1),
                4 => (1, 4, 0),
                5 => (2, 4, 0),
                6 => (3, 4, 0),
                _ => (1, 3, 1),
            };
            ret_slot(c, vt, 0x1a0, if seed % 2 == 0 { RET_ZERO } else { FAKE });
            w32(c, this + 0x428, idx as u32);
            w32(
                c,
                this + 0x424,
                if count < 0 { 0xffff_ffff } else { count as u32 },
            );
            w32(c, this + 0x100, list as u32);
            c.g[A0][0] = sx(this);
            schedule(c, &mut r, seed, 0x0024_1400)
        });
    }

    use crate::difftest::check_paths_lohi;
    use crate::difftest::elf_image;
    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::LOG_UNWIND_AT;

    /// Extra `(state, variant)` cases after states 0..=0x39 (variant 0): the
    /// inner branches of states 3, 0xd, 0xf, 0x32 and 0x33, two more
    /// values outside the table, and state 0x21 with its table word pointing
    /// outside the function (the `jump_out` exit).
    pub(crate) const MCV01_EXTRA: [(u32, u32); 11] = [
        (3, 1),
        (3, 2),
        (0xd, 1),
        (0xd, 2),
        (0xf, 1),
        (0xf, 2),
        (0x32, 1),
        (0x33, 1),
        (0xffff_ffff, 0),
        (0x8000_0000, 0),
        (0x21, 1),
    ];

    /// The block state 0x21's table word names in case `(0x21, 1)`: no
    /// block of the function, so both bodies leave through `jump_out` (the
    /// fakes treat it as a call returning to the caller).
    pub(crate) const MCV01_FOREIGN_BLOCK: u32 = FAKE + 0x800;

    /// Cases per pass: states 0..=0x39 plus [`MCV01_EXTRA`].
    pub(crate) const MCV01_CASES: u32 = 0x3a + MCV01_EXTRA.len() as u32;

    /// `(state, variant)` for case `i` (`seed % MCV01_CASES`).
    pub(crate) fn mcv01_case(i: u32) -> (u32, u32) {
        if i < 0x3a {
            (i, 0)
        } else {
            MCV01_EXTRA[(i - 0x3a) as usize]
        }
    }

    /// The manager fixture (`mgr`) with the game image loaded (the jump table,
    /// the format strings, the `gp` floats), every callback word and driver
    /// slot pointed at `RET_ZERO`/`RET_ONE` (`leaf`: fixed cycle costs) or at
    /// the fakes (calls logged, some unwinding), and every word the function
    /// writes pre-filled non-zero.
    ///
    /// Variants: state 3 busy (0) / idle with a check pending (1) / idle
    /// (2); state 0xd save mode 0/1/2; state 0xf save mode 0 (0) / 2 (1) /
    /// other (2); state 0x32 driver slot 0x1a8 true (0) / false (1); state
    /// 0x33 busy (0) / idle (1).
    pub(crate) fn mcv01_fixture(c: &mut Cpu, seed: u32, salt: u64, leaf: bool) {
        let (state, variant) = mcv01_case(seed % MCV01_CASES);
        let yes = if leaf { RET_ONE } else { FAKE };
        let any = if leaf { RET_ZERO } else { FAKE };
        let mut r = mgr(c, seed, salt, RET_ZERO);
        elf_image(c);
        globals(c);
        let this = MC_FIXTURE_THIS;
        let vt = MC_FIXTURE_CARD_VT;
        let crowd = DATA + 0x1200;
        // The seven ramp floats the states load (`gp - 0x5130..=0x5148`; the
        // image has the same word in all seven): a different word each, so a
        // wrong offset shows.
        for i in 0..7 {
            w32(c, GAME_GP - 0x5130 - 4 * i, (r.next_u32() & !7) | i);
        }
        for off in [
            0x28, 0x38, 0x40, 0x50, 0x70, 0x118, 0x138, 0x168, 0x180, 0x190, 0x1a8, 0x1e0,
        ] {
            ret_slot(c, vt, off, any);
        }
        ret_slot(c, crowd, 8, any);
        // The screen callbacks in the first words.
        for off in (0..=0xa8).step_by(4) {
            w32(c, this + off, if leaf { RET_ZERO } else { FAKE + off });
        }
        // Words the states write.
        for off in [
            0xb8, 0xbc, 0xc0, 0xc4, 0xc8, 0xdc, 0xe4, 0xe8, 0xfc, 0x108, 0x10c, 0x110, 0x114,
            0x118, 0x130, 0x338, 0x42c, 0x438,
        ] {
            w32(c, this + off, r.next_u32() | 2);
        }
        for i in 0..4 {
            w32(
                c,
                this + mcus::DEVICE_PLUGGED_IN + 0xe0 * i,
                r.next_u32() | 2,
            );
        }
        fill(c, &mut r, this + mc_v01::SAVE_NAME, 0x20);
        let top = c.g[SP][0] as u32;
        fill(c, &mut r, top - 0x660, 0x180);
        w32(c, GAME_GP - mc_v01::GP_FLAG, r.next_u32() | 2);
        // Data: the file cursor (printed as a number), the selected slot.
        w32(c, this + mcus::FILE_CURSOR, r.next_u32() % 100);
        w32(c, this + mcus::SELECTED, r.next_u32() % 4);
        match (state, variant) {
            (3, 0) | (0x33, 0) => ret_slot(c, vt, mcus::VT_BUSY, yes),
            (3, 2) => w32(c, this + mcus::CHECK_CARD, 0),
            (0x32, 0) => ret_slot(c, vt, mcus::VT_CAN_SAVE, yes),
            (0x32, 1) => ret_slot(c, vt, mcus::VT_CAN_SAVE, RET_ZERO),
            (0xd, v) => {
                w32(c, this + mcus::SAVE_MODE, v);
                // Save mode 1 reads +0xfc as the player index.
                w32(c, this + 0xfc, 0);
            }
            (0xf, v) => w32(c, this + mcus::SAVE_MODE, [0, 2, 1][v as usize]),
            (0x21, 1) => w32(c, mc_v01::JUMP_TABLE + 4 * (0x21 - 1), MCV01_FOREIGN_BLOCK),
            _ => {}
        }
        c.g[A0][0] = sx(this);
        c.g[A1][0] = (c.g[A1][0] & !0xffff_ffff) | state as u64;
        c.pc = mc_v01::ENTRY;
    }

    /// Every table state, the inner branches and out-of-range states, with
    /// leaf callees so each path has a fixed cycle total. The totals below
    /// are every path except those through the string, directory and title
    /// callees (states 0xd, 0xf, 0x32), computed from the generated blocks
    /// (prologue 12 + dispatch 7, leaf call 2, tails 7/8/9/10):
    ///
    /// | cycles | states |
    /// | --- | --- |
    /// | 21 | out of range (0, 0x39, -1, 0x80000000) |
    /// | 28 | no entry work (7, 8, 0x10, 0x12, 0x1a, 0x1d, 0x1e, 0x21, 0x22, 0x26, 0x2f, 0x35, 0x36) |
    /// | 29 | 0x2d, 0x2e |
    /// | 30 | 0x23 |
    /// | 31 | 0x1b |
    /// | 33 | 0x34 |
    /// | 34 | 0x13, 4, 5, 0x15, 0x16, 0x17, 0x25, 0x30, 0x38 |
    /// | 35 | 0xc, 0x14, 0x20, 0x24, 0x27, 0x29, 0x2a, 0x2b, 0x37 |
    /// | 36 | 0x11, 0x1c |
    /// | 37 | 2, 3 busy |
    /// | 39 | 9, 0x2c |
    /// | 40 | 0xa, 3 check pending, 6, 0x18 |
    /// | 42 | 0xe |
    /// | 43 | 0x19 |
    /// | 46 | 0xb, 0x28, 0x33 busy |
    /// | 50 | 0x33 idle |
    /// | 51 | 1, 0x31, 0x1f |
    /// | 53 | 3 idle |
    ///
    /// The `jump_out` case runs the hook's fake (no fixed cost) and is not
    /// listed. LO/HI are compared too (state 0x32 multiplies).
    #[test]
    fn mc_manager_v01_matches() {
        check_paths_lohi(
            ee::s06::f_0023cf38__generated,
            mc_manager_v01,
            MCV01_CASES,
            &[
                21, 28, 29, 30, 31, 33, 34, 35, 36, 37, 39, 40, 42, 43, 46, 50, 51, 53,
            ],
            &|c, seed| mcv01_fixture(c, seed, 0x23cf38, true),
        );
    }

    /// The same cases with the callbacks and driver slots on the fakes (their
    /// arguments are logged to RAM and compared), each case run with no
    /// unwind, an unwind at the first fake call and one at the second
    /// (`seed / MCV01_CASES % 3`).
    #[test]
    fn mc_manager_v01_calls_match() {
        fakes::covered(
            ee::s06::f_0023cf38__generated,
            mc_manager_v01,
            3 * MCV01_CASES,
            &|c, seed| {
                mcv01_fixture(c, seed, 0x23cf39, false);
                let unwind_at = match seed / MCV01_CASES % 3 {
                    0 => u32::MAX,
                    n => n - 1,
                };
                c.bus.write32(LOG_UNWIND_AT, unwind_at);
            },
        );
    }

    /// The manager and its card driver vtable in the `mgr` fixture.
    pub(crate) const MC_FIXTURE_THIS: u32 = DATA + 0x400;

    pub(crate) const MC_FIXTURE_CARD_VT: u32 = DATA + 0x1100;

    /// The check states' manager at `DATA+0x400`: `mgr`, with every backend
    /// slot below 0x260 answering 0 (a real leaf), the message sink moved off
    /// the backend vtable (the `mgr` sink vtable sits on its slots 0x100..)
    /// to `DATA+0x1800` with slot 8 calling `sink`, and the manager hooks the
    /// handlers and their callees call answering 0.
    pub(crate) fn mc_check_mgr(c: &mut Cpu, seed: u32, salt: u64, sink: u32) -> Rng {
        let r = mgr(c, seed, salt, RET_ZERO);
        let this = MC_FIXTURE_THIS;
        let vt = MC_FIXTURE_CARD_VT;
        for off in (0..0x260).step_by(8) {
            ret_slot(c, vt, off, RET_ZERO);
        }
        let msg = DATA + 0x1800;
        w32(c, this + mcus::MSG, msg);
        ret_slot(c, msg, 8, sink);
        for hook in [
            0x1c,
            0x20,
            0x2c,
            mcus::CB_SAVE_PRESSED,
            mcus::CB_DELETE_PRESSED,
            0x6c,
            mcus::CB_LOAD_PRESSED,
            0xac,
            0xb0,
        ] {
            w32(c, this + hook, RET_ZERO);
        }
        r
    }

    /// The card-ready probe answers for `rd`: fail at the first, second, third
    /// or fourth probe, or (4) ready. `one` is the non-zero answer.
    pub(crate) fn mc_check_ready_slots(c: &mut Cpu, rd: u32, one: u32) {
        let vt = MC_FIXTURE_CARD_VT;
        let [a, b, x, y] = match rd {
            0 => [RET_ZERO, one, RET_ZERO, RET_ZERO],
            1 => [one, RET_ZERO, RET_ZERO, RET_ZERO],
            2 => [one, one, one, RET_ZERO],
            3 => [one, one, RET_ZERO, one],
            _ => [one, one, RET_ZERO, RET_ZERO],
        };
        ret_slot(c, vt, mcus::VT_CAN_LOAD, a);
        ret_slot(c, vt, mcus::VT_STATUS_BIT4, b);
        ret_slot(c, vt, mcus::VT_STATUS_BIT1_A, x);
        ret_slot(c, vt, mcus::VT_STATUS_BIT1_B, y);
    }

    /// Run `generated` once per `(seed, total)` and require that exact cycle
    /// total, so each arm is pinned by its own seed and two arms that cost the
    /// same cannot stand in for each other.
    pub(crate) fn mc_require_arms(
        generated: GuestFn,
        arms: &[(u32, u64)],
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for &(seed, total) in arms {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, generated);
            assert_eq!(c.cycles - before, total, "arm seed {seed}");
        }
    }

    /// The unwind point of a check-state pass (`seed / per_pass`): pass 0 runs
    /// real leaves, pass 1 the logging fakes without an unwind, passes 2..=4
    /// unwind at the fake's call 0, 1 or 2.
    pub(crate) fn mc_check_pass(c: &mut Cpu, pass: u32) {
        if pass >= 1 {
            w32(
                c,
                LOG_UNWIND_AT,
                if pass == 1 { u32::MAX } else { pass - 2 },
            );
        }
    }

    /// The State07 fixture: `row` (the arm), `d` (probe answers, the delete
    /// tail: hook at +0x68 quiet, pressed, pressed with deleting allowed),
    /// `fakes` (FAKE for the non-zero answers and the sink).
    pub(crate) fn mc_state07_fixture(c: &mut Cpu, seed: u32, row: u32, d: u32, fakes: bool) -> Rng {
        let one = if fakes { FAKE } else { RET_ONE };
        let mut r = mc_check_mgr(c, seed, 0x23f698, if fakes { FAKE } else { RET_ZERO });
        let this = MC_FIXTURE_THIS;
        let vt = MC_FIXTURE_CARD_VT;
        let (mut f338, mut f128, mut c8, mut save, mut f440, mut flags) = (0, 0, 0, one, 0, 0);
        let (mut hook6c, mut allowed, mut rd, mut used, mut name, mut cursor) =
            (RET_ZERO, 1, d, RET_ZERO, 0u16, 0);
        let (mut b8, mut room, mut s208, mut s210, mut s1a8) =
            (RET_ZERO, one, RET_ZERO, RET_ZERO, RET_ZERO);
        match row {
            0 => f338 = 1,
            1 => (f128, c8) = (1, 1),
            2 => (f128, allowed, s208) = (1, 0, one),
            3 => (save, flags) = (RET_ZERO, 8),
            4 => (save, flags) = (RET_ZERO, 0x10),
            5 => (save, flags) = (RET_ZERO, 2),
            6 => (save, flags) = (RET_ZERO, 1),
            7 => (save, flags) = (RET_ZERO, 4),
            8 => save = RET_ZERO,
            9 => (save, f440, f128) = (RET_ZERO, 1, 1),
            10 => c8 = 1,
            11 => (save, hook6c) = (RET_ZERO, one),
            12 => {}
            13 => (rd, b8) = (4, RET_ONE),
            14 => (rd, room) = (4, RET_ZERO),
            15 => (rd, used) = (4, one),
            16 => (rd, used, name) = (4, one, 0x41),
            17 => (rd, used, cursor) = (4, one, 3),
            18 => (allowed, s210) = (0, one),
            19 => (allowed, s1a8) = (0, one),
            _ => allowed = 0,
        }
        w32(c, this + mcus::CHECK_CARD, f338);
        w32(c, this + 0x128, f128);
        w32(c, this + mcus::CARD_CHANGED, c8);
        w32(c, this + mcus::CB_SAVE_PRESSED, save);
        w32(c, this + 0x440, f440);
        w32(c, this + mcus::CARD_STATUS, flags);
        w32(c, this + 0x6c, hook6c);
        w32(c, this + mcus::SAVE_OK, allowed);
        w32(c, this + mcus::FILE_CURSOR, cursor);
        c.bus.write16(this + 0x276, name);
        // The save block stores 1.0 and the `gp - 0x5124` float at
        // +0x110/+0x114: three different words before, so a dropped store or
        // a wrong offset shows.
        w32(c, GAME_GP - 0x5124, (r.next_u32() & !3) | 1);
        w32(c, this + mcus::RAMP, (r.next_u32() & !3) | 2);
        w32(c, this + mcus::RAMP_STEP, (r.next_u32() & !3) | 3);
        // The poll keeps the flags.
        w32(c, this + mcus::SELECTED, 0);
        w32(c, this + mcus::CURR_CHECK, 1);
        mc_check_ready_slots(c, rd, one);
        ret_slot(c, vt, mcus::VT_FILE_EXISTS, used);
        ret_slot(c, vt, MEMCARD_CARD_VT_SAVE_SIZE, b8);
        ret_slot(c, vt, 0xc8, room);
        ret_slot(c, vt, 0x208, s208);
        ret_slot(c, vt, 0x210, s210);
        ret_slot(c, vt, mcus::VT_CAN_SAVE, s1a8);
        let dc = d % 3;
        w32(
            c,
            this + mcus::CB_DELETE_PRESSED,
            if dc == 0 { RET_ZERO } else { one },
        );
        w32(c, this + mcus::DELETE_OK, (dc == 2) as u32);
        c.pc = 0x0023_f698;
        r
    }

    /// Seeds per pass of the State07 test: `row = seed % 21`, `d = seed / 21 % 5`.
    pub(crate) const STATE07_PASS: u32 = 21 * 5;

    /// The State07 test's setup: the fixture for `seed`'s row and `d`, the
    /// pass (`seed / STATE07_PASS`, see [`mc_check_pass`]).
    pub(crate) fn mc_state07_setup(c: &mut Cpu, seed: u32) {
        let pass = seed / STATE07_PASS;
        let _ = mc_state07_fixture(c, seed, seed % 21, seed / 21 % 5, pass >= 1);
        mc_check_pass(c, pass);
    }

    /// One seed per arm (pass 0) and its cycle total. Charges: prologue 8,
    /// epilogue 4, a post 12 (+6, sink 2, epilogue); poll 39 (+0x440 clear)
    /// or 37 (set) on the cached flags; SetStateNoCard 13, ReturnToSlotState
    /// 27; `UStr_Cmp` 18 on two empty names, 25 on "A" against an empty one;
    /// the delete tail (d % 3) quiet +4, pressed +3+4, pressed and allowed
    /// +3+14+2+2+4 after the arm's own charges.
    pub(crate) const STATE07_ARMS: &[(u32, u64)] = &[
        // Checking the card: 8+4.
        (0, 12),
        // Post 0x38: 8+3+3+2+12.
        (1, 28),
        // Post 0x16, the three delete tails: 112 then +4; +3+4; +3+14+2+2+4.
        (2, 116),
        (2 + 21, 119),
        (2 + 21 * 2, 137),
        // SetStateNoCard (flag 8): 60+2+4+4+13+4.
        (3, 87),
        // Posts 0x27 (60+2+4+2+2+12), 0x30 (68+3+2+12), 5 (68+3+3+2+12),
        // 0x17 (68+3+3+3+2+12).
        (4, 82),
        (5, 85),
        (6, 88),
        (7, 91),
        // No flag, delete tail quiet (99+4) and pressed and allowed (99+3+14
        // +2+2+4).
        (8, 103),
        (8 + 21 * 2, 124),
        // Poll unchanged (+0x440 set), pressed and allowed: 84+3+14+2+2+4.
        (9 + 21 * 2, 109),
        // ReturnToSlotState: 60+2+5+27+4.
        (10, 98),
        // Post 1 (the +0x6c hook): 60+18+2+4+2+2+12.
        (11, 100),
        // Not ready, the probe failing 1st..4th: 92 + 10(k-1) +2+12.
        (12, 106),
        (12 + 21, 116),
        (12 + 21 * 2, 126),
        (12 + 21 * 3, 136),
        // Ready: the name loop over six free slots, post 0xd: 133+16+2+2
        // +8+2+1+1 +6*14 +8+2+3+6+2+4+2+3+4.
        (12 + 21 * 4, 283),
        // No room by slot 0xa0 (153+2+12), by slot 0xc8 (163+1+2+12).
        (13, 167),
        (14, 178),
        // A clash after the cursor's own slot (134+49+45+1+12), six used
        // slots with other names (post 9: 134+6*52+8+2+10+2+12), a clash at
        // slot 0 (134+45+1+12).
        (15, 241),
        (16, 480),
        (17, 192),
        // Post 0x17 (slot 0x210): tail quiet (119+4), pressed and allowed
        // (119+3+14+2+2+4).
        (18, 123),
        (18 + 21 * 2, 144),
        // Nothing (slot 0x1a8 set): pressed (120+3+4), pressed and allowed
        // (120+3+14+2+2+4).
        (19 + 21, 127),
        (19 + 21 * 2, 145),
        // Post 0x14: tail quiet (129+4), pressed and allowed (129+3+14+2+2+4).
        (20, 133),
        (20 + 21 * 2, 154),
    ];

    #[test]
    fn mc_manager_state07_check_matches() {
        fakes::covered(
            ee::s06::f_0023f698__generated,
            mc_manager_state07_check,
            5 * STATE07_PASS,
            &mc_state07_setup,
        );
        mc_require_arms(
            ee::s06::f_0023f698__generated,
            STATE07_ARMS,
            &mc_state07_setup,
        );
    }

    driven!(gen_state07_check, ee::s06::f_0023f698__generated);

    driven!(hand_state07_check, mc_manager_state07_check);

    /// Events at the name loop's back edge (0x23f8ec): six free slots, or
    /// the cursor's slot 0 used (its empty name matches; the next slot
    /// clashes after one back edge). The names stay empty so `UStr_NCmp`'s
    /// own back edge never runs.
    #[test]
    fn mc_manager_state07_check_events() {
        check_events(gen_state07_check, hand_state07_check, 60, &|c, seed| {
            let row = if seed / 3 % 2 == 0 { 12 } else { 15 };
            let mut r = mc_state07_fixture(c, seed, row, 4, false);
            schedule(c, &mut r, seed, 0x0023_f698)
        });
    }

    // ------------------------------------------------- MCManager_State1D_Check

    /// Stand-in ids: stand-in `k` is the call target `FAKE + 0x10 * k`.
    pub(crate) const STATE1D_CB78: usize = 0;

    pub(crate) const STATE1D_CB68: usize = 1;

    pub(crate) const STATE1D_CB6C: usize = 2;

    pub(crate) const STATE1D_TICK: usize = 3;

    pub(crate) const STATE1D_STATUS: usize = 4;

    pub(crate) const STATE1D_SCANNED: usize = 5;

    pub(crate) const STATE1D_SINK: usize = 6;

    pub(crate) const STATE1D_BUSY: usize = 7;

    pub(crate) const STATE1D_VT1A8: usize = 8;

    pub(crate) const STATE1D_VT218: usize = 9;

    pub(crate) const STATE1D_VT208: usize = 10;

    pub(crate) const STATE1D_VT70: usize = 11;

    /// `MCManager_ReadCardStatus`'s backend slots 0x188, 0x198, 0x1d8,
    /// 0x68, 0xa0, 0xb8, 0x1b8, 0x1d0 (its 0x1a8 is `STATE1D_VT1A8`).
    pub(crate) const STATE1D_RCS: usize = 12;

    pub(crate) const STATE1D_STAND_INS: usize = 20;

    /// The backend vtable slots and their stand-ins.
    pub(crate) const STATE1D_SLOTS: [(u32, usize); 13] = [
        (mcus::VT_BUSY, STATE1D_BUSY),
        (mcus::VT_CAN_SAVE, STATE1D_VT1A8),
        (mcus::VT_FILE_EXISTS, STATE1D_VT218),
        (0x208, STATE1D_VT208),
        (MEMCARD_CARD_VT_SLOT_NAME, STATE1D_VT70),
        (mcus::VT_STATUS_BIT0, STATE1D_RCS),
        (mcus::VT_STATUS_BIT1_A, STATE1D_RCS + 1),
        (mcus::VT_STATUS_BIT1_B, STATE1D_RCS + 2),
        (MEMCARD_CARD_VT_SAVE_COUNT, STATE1D_RCS + 3),
        (mcus::VT_FREE_SPACE, STATE1D_RCS + 4),
        (MEMCARD_CARD_VT_SAVE_SIZE, STATE1D_RCS + 5),
        (mcus::VT_CAN_LOAD, STATE1D_RCS + 6),
        (mcus::VT_STATUS_BIT4, STATE1D_RCS + 7),
    ];

    /// `[script, calls]` per stand-in, at `STATE1D_SCRIPTS + 8 * k`.
    pub(crate) const STATE1D_SCRIPTS: u32 = DATA + 0x3000;

    /// Cycles every stand-in call costs.
    pub(crate) const STATE1D_CALL_COST: u64 = 4;

    /// The miss hook of this fixture: logs the call like [`fake_call`], then
    /// gives stand-in `k` a fixed cost and answers its n-th call with bit n
    /// of its script word, so every arm has one cycle total.
    pub(crate) fn state1d_stand_in(c: &mut Cpu, target: u32) {
        let at = c.cycles;
        fake_call(c, target);
        c.cycles = at + STATE1D_CALL_COST;
        let k = target.wrapping_sub(FAKE) / 0x10;
        if (k as usize) < STATE1D_STAND_INS {
            let word = STATE1D_SCRIPTS + 8 * k;
            let n = c.bus.read32(word + 4);
            c.bus.write32(word + 4, n + 1);
            c.g[V0][0] = ((c.bus.read32(word) >> n.min(31)) & 1) as u64;
        }
    }

    /// One arm: the manager words it needs (0 elsewhere), the hooks' and
    /// backend slots' script words (bit n: the n-th call's result) and the
    /// generated body's cycle total for it.
    #[derive(Clone, Copy)]
    pub(crate) struct State1dCase {
        /// `+0x338`, `+0xbc`, `+0xc0`.
        check: u32,
        save: u32,
        del: u32,
        /// Scripts of the `+0x78`, `+0x68` and `+0x6c` hooks.
        cb78: u32,
        cb68: u32,
        cb6c: u32,
        /// `+0x43c` before the poll; how the poll reads the card: 0 does not
        /// (`+0x42c != +0x428`, the flags stay), 1 reads flags 0x12, 2 reads 0.
        held: u32,
        card: u32,
        /// `+0x440` (non-zero: the card is not ready unless the flags change).
        status: u32,
        w11c: u32,
        w120: u32,
        w124: u32,
        /// `+0xc8`, `+0x130`, `+0xd0`, `+0xd4`.
        changed: u32,
        state: u32,
        d0: u32,
        d4: u32,
        /// Scripts of backend slots 0x1a8, 0x218 and 0x208.
        vt1a8: u32,
        vt218: u32,
        vt208: u32,
        cycles: u64,
    }

    pub(crate) const STATE1D_NONE: State1dCase = State1dCase {
        check: 0,
        save: 0,
        del: 0,
        cb78: 0,
        cb68: 0,
        cb6c: 0,
        held: 0,
        card: 0,
        status: 0,
        w11c: 0,
        w120: 0,
        w124: 0,
        changed: 0,
        state: 0,
        d0: 0,
        d4: 0,
        vt1a8: 0,
        vt218: 0,
        vt208: 0,
        cycles: 0,
    };

    pub(crate) const STATE1D_ALL: u32 = 0xffff_ffff;

    /// Every arm, by `seed % 28`.
    pub(crate) const STATE1D_CASES: [State1dCase; 28] = [
        // 0: the periodic check is running.
        State1dCase {
            check: 1,
            cycles: 16,
            ..STATE1D_NONE
        },
        // 1-4: flag 8, no card by +0x124, the second +0x78 call, +0x68, quit.
        State1dCase {
            held: 8,
            w124: 1,
            cycles: 111,
            ..STATE1D_NONE
        },
        State1dCase {
            held: 8,
            cb78: 0b100,
            cycles: 120,
            ..STATE1D_NONE
        },
        State1dCase {
            held: 8,
            cb68: 1,
            cycles: 129,
            ..STATE1D_NONE
        },
        State1dCase {
            held: 8,
            save: 1,
            cycles: 121,
            ..STATE1D_NONE
        },
        // 5-6: flag 8 kept: post 0x31 (6: after a card change).
        State1dCase {
            held: 8,
            cycles: 138,
            ..STATE1D_NONE
        },
        State1dCase {
            held: 8,
            changed: 1,
            cycles: 173,
            ..STATE1D_NONE
        },
        // 7-10: posts 0x27, 5 (+0x120 set and not), 0x17.
        State1dCase {
            held: 0x10,
            w120: 1,
            cycles: 105,
            ..STATE1D_NONE
        },
        State1dCase {
            held: 1,
            w120: 1,
            cycles: 108,
            ..STATE1D_NONE
        },
        State1dCase {
            held: 1,
            cycles: 106,
            ..STATE1D_NONE
        },
        State1dCase {
            held: 4,
            w11c: 1,
            w120: 1,
            cycles: 113,
            ..STATE1D_NONE
        },
        // 11: flags set, +0x11c without flag 4: no rescan.
        State1dCase {
            held: 0x10,
            w11c: 1,
            cycles: 128,
            ..STATE1D_NONE
        },
        // 12: flags 0 before and after: no rescan, then a card change.
        State1dCase {
            changed: 1,
            cycles: 163,
            ..STATE1D_NONE
        },
        // 13: flag 8 went away (8 -> 0x12): rescan.
        State1dCase {
            held: 8,
            card: 1,
            cycles: 228,
            ..STATE1D_NONE
        },
        // 14: flags dropped to 0 (2 -> 0): rescan.
        State1dCase {
            held: 2,
            card: 2,
            cycles: 254,
            ..STATE1D_NONE
        },
        // 15: the card is not ready.
        State1dCase {
            status: 1,
            cycles: 101,
            ..STATE1D_NONE
        },
        // 16: +0xc0 pending and the +0x78 hook fires: quit, the state moved on.
        State1dCase {
            del: 1,
            cb78: 1,
            cycles: 86,
            ..STATE1D_NONE
        },
        // 17-21: still state 0x1d with the +0x78 hook firing: post 0x1f,
        // 0x24, 0x25 (slot 0x218), nothing (slot 0x208), 0x25.
        State1dCase {
            del: 1,
            cb78: STATE1D_ALL,
            state: 0x1d,
            d0: 1,
            cycles: 110,
            ..STATE1D_NONE
        },
        State1dCase {
            cb78: STATE1D_ALL,
            state: 0x1d,
            cycles: 133,
            ..STATE1D_NONE
        },
        State1dCase {
            cb78: STATE1D_ALL,
            state: 0x1d,
            vt1a8: 1,
            cycles: 145,
            ..STATE1D_NONE
        },
        State1dCase {
            del: 1,
            cb78: STATE1D_ALL,
            state: 0x1d,
            vt1a8: 1,
            vt218: 1,
            cycles: 135,
            ..STATE1D_NONE
        },
        State1dCase {
            cb78: STATE1D_ALL,
            state: 0x1d,
            vt1a8: 1,
            vt218: 1,
            vt208: 1,
            cycles: 156,
            ..STATE1D_NONE
        },
        // 22-25: state 0x1d, +0x78 quiet: +0x68 without and with +0xd4 (slot
        // 0x70, post 0x18), +0x6c (post 1), nothing.
        State1dCase {
            del: 1,
            status: 1,
            cb68: 1,
            state: 0x1d,
            cycles: 107,
            ..STATE1D_NONE
        },
        State1dCase {
            save: 1,
            status: 1,
            cb68: 1,
            state: 0x1d,
            d4: 1,
            cycles: 127,
            ..STATE1D_NONE
        },
        State1dCase {
            save: 1,
            status: 1,
            cb6c: 1,
            state: 0x1d,
            cycles: 119,
            ..STATE1D_NONE
        },
        State1dCase {
            del: 1,
            status: 1,
            state: 0x1d,
            cycles: 112,
            ..STATE1D_NONE
        },
        // 26-27: no quit, state 0x1d: nothing fires; +0x78 fires from its
        // second call on (post 0x1f).
        State1dCase {
            state: 0x1d,
            cycles: 154,
            ..STATE1D_NONE
        },
        State1dCase {
            cb78: 0b110,
            state: 0x1d,
            d0: 1,
            cycles: 125,
            ..STATE1D_NONE
        },
    ];

    /// The manager at `DATA+0x400` (the `mgr` fixture) with every hook and
    /// backend slot a scripted stand-in, set up for arm `seed % 28`;
    /// `seed / 28 % 2` adds `this` deltas to the backend and sink slots and
    /// moves the file cursor; `seed / 56` is no unwind (0) or the stand-in
    /// call that unwinds (1..=3: call 0..=2; the stand-ins log and unwind
    /// through [`fake_call`]).
    pub(crate) fn state1d_fixture(c: &mut Cpu, seed: u32) {
        let n = STATE1D_CASES.len() as u32;
        let case = STATE1D_CASES[(seed % n) as usize];
        let variant = seed / n % 2;
        let unwind = seed / (2 * n);
        let mut r = mgr(c, seed, 0x2402d0, FAKE);
        w32(
            c,
            LOG_UNWIND_AT,
            if unwind == 0 { u32::MAX } else { unwind - 1 },
        );
        c.hooks.miss = state1d_stand_in;
        let stand_in = |k: usize| FAKE + 0x10 * k as u32;
        let this = MC_FIXTURE_THIS;
        let vt = MC_FIXTURE_CARD_VT;
        let sink = DATA + 0x1200;
        // Words neither the state nor the callees it reaches read, non-zero
        // so a store at a wrong offset shows.
        for off in [
            mcus::SAVE_MODE,
            mc::UPDATE_STEP,
            mcus::SAVE_OK,
            mcus::CANCEL_OK,
            mc::WAIT,
            0x10c,
            mcus::RAMP,
            mcus::RAMP_STEP,
            mcus::LAST_CHECK,
        ] {
            w32(c, this + off, r.next_u32() | 2);
        }
        for (off, k) in [
            (mcus::CB_LOAD_PRESSED, STATE1D_CB78),
            (mcus::CB_DELETE_PRESSED, STATE1D_CB68),
            (0x6c, STATE1D_CB6C),
            (0xa4, STATE1D_TICK),
            (0xb0, STATE1D_STATUS),
            (0xac, STATE1D_SCANNED),
        ] {
            c.bus.write32(this + off, stand_in(k));
        }
        for (off, k) in STATE1D_SLOTS {
            c.bus.write16(vt + off, (variant * 8) as u16);
            c.bus.write32(vt + off + 4, stand_in(k));
        }
        c.bus.write16(sink + 8, (variant * 0x10) as u16);
        c.bus.write32(sink + 0xc, stand_in(STATE1D_SINK));

        let mut script = [0u32; STATE1D_STAND_INS];
        script[STATE1D_CB78] = case.cb78;
        script[STATE1D_CB68] = case.cb68;
        script[STATE1D_CB6C] = case.cb6c;
        // The card read's own 0x1a8 call comes first (bit 0 = 1: flag 8 clear).
        script[STATE1D_VT1A8] = case.vt1a8 | (case.card != 0) as u32;
        script[STATE1D_VT218] = case.vt218;
        script[STATE1D_VT208] = case.vt208;
        // The card read: flag 1 = 0x188, flag 2 = 0x198 || 0x1d8, flag 4 =
        // !0x68 && 0xa0 < 0xb8, flag 0x10 = !0x1b8 || !0x1d0. Case 1 gives
        // 0x12, case 2 gives 0.
        script[STATE1D_RCS + 1] = (case.card == 1) as u32;
        script[STATE1D_RCS + 3] = 1;
        script[STATE1D_RCS + 6] = (case.card == 2) as u32;
        script[STATE1D_RCS + 7] = 1;
        for (k, bits) in script.iter().enumerate() {
            c.bus.write32(STATE1D_SCRIPTS + 8 * k as u32, *bits);
            c.bus.write32(STATE1D_SCRIPTS + 8 * k as u32 + 4, 0);
        }

        for (off, v) in [
            (mcus::CHECK_CARD, case.check),
            (mcus::SAVE, case.save),
            (mcus::DELETE, case.del),
            (mcus::CARD_STATUS, case.held),
            (mcus::CURR_CHECK, (case.card == 0) as u32),
            (0x440, case.status),
            (0x11c, case.w11c),
            (0x120, case.w120),
            (0x124, case.w124),
            (mcus::CARD_CHANGED, case.changed),
            (mcus::STATE, case.state),
            (mcus::LOAD_OK, case.d0),
            (mcus::DELETE_OK, case.d4),
            (mcus::FILE_CURSOR, 2 + variant),
        ] {
            c.bus.write32(this + off, v);
        }
        c.pc = 0x0024_02d0;
    }

    /// Both variants of every arm with no unwind and with an unwind at the
    /// first three stand-in calls; each arm's total on its own seeds (no
    /// unwind).
    #[test]
    fn mc_manager_state1d_check_matches() {
        let n = STATE1D_CASES.len() as u32;
        fakes::covered(
            ee::s06::f_002402d0__generated,
            mc_manager_state1d_check,
            8 * n,
            &state1d_fixture,
        );
        let arms: Vec<(u32, u64)> = (0..2 * n)
            .map(|seed| (seed, STATE1D_CASES[(seed % n) as usize].cycles))
            .collect();
        mc_require_arms(ee::s06::f_002402d0__generated, &arms, &state1d_fixture);
    }

    // --------------------------------------------------------- MCManager_ctor
}
