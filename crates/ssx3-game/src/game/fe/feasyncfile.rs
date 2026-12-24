//! `src/fe/feasyncfile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::call::Callee;
use crate::call::Frame;
use crate::call::call_ptr;
use crate::call::guest;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::dirtysock::tagsunk::at_3 as at;

pub(crate) use crate::game::dirtysock::tagsunk::lw;

pub(crate) use crate::game::fe::fepopupmisc::lw_2;
pub(crate) use crate::game::fe::fepopupmisc::p_2 as p_4;

pub(crate) use crate::game::main::ssxappdtor::p;

pub(crate) use crate::game::sound::icepick::worldtriggermanager::gp_2 as gp;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::Callee;
    use super::ee;

    pub(crate) use crate::game::fe::fepopupmisc::callee::CFE_STATE_CREATE_STEP1_ON_EDIT_DONE_POPUP_EVENT;
    pub(crate) use crate::game::fe::fepopupmisc::callee::CFE_STATE_CREATE_STEP1_ON_SAVE_ACCOUNT_ANSWER;
    pub(crate) use crate::game::fe::fepopupmisc::callee::CFE_STATE_LOBBY_MENU_ON_CREATE_ROOM_POPUP_EVENT;
    pub(crate) use crate::game::fe::fepopupmisc::callee::CFE_STATE_LOBBY_MENU_PROMPT_ROOM_PASSWORD;
    pub(crate) use crate::game::fe::fepopupmisc::callee::CFE_STATE_NET_QUICK_MESSAGES_ON_RESET_POPUP_EVENT;
    pub(crate) use crate::game::fe::fepopupmisc::callee::CFE_STATE_NET_QUICK_MESSAGES_ON_SAVE_POPUP_EVENT;
    pub(crate) use crate::game::fe::fepopupmisc::callee::CFE_STATE_ONLINE_MAIN_MENU_ON_DISCONNECT_POPUP_EVENT;
    pub(crate) use crate::game::fe::fepopupmisc::callee::CFE_STATE_ONLINE_MAIN_MENU_ON_LEAVE_POPUP_EVENT;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::NET_FE_STATE_ON_CHILD_EVENT_2 as NET_FE_STATE_ON_CHILD_EVENT_7;

    // Front-end state machine (shard 3).

    // Memory card / app modules (shard 6).

    // Replay / script engine (shard 7).

    // Audio (shard 8).

    // Menu items (shard 9).

    // `call_indirect` targets the generator left as table calls.

    pub const BOLT_FILE_ACQUIRE: Callee = Callee {
        addr: 0x0019_da10,
        f: ee::s03::f_0019da10,
    };

    pub const REWARDS_FILE_PARSE: Callee = Callee {
        addr: 0x0015_a818,
        f: ee::s01::f_0015a818,
    };

    // `call_indirect` targets the generator left as table calls.

    pub const LOAD_INDICATOR_ADVANCE: Callee = Callee {
        addr: 0x0023_1f80,
        f: ee::s06::LoadIndicator_Advance,
    };

    pub const START_SCREEN_CTOR: Callee = Callee {
        addr: 0x0023_2ae0,
        f: ee::s06::StartScreen_ctor,
    };
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {

    pub(crate) use crate::game::ai::computer::table::STR_HASH;

    pub const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;

    pub const UI_LIST_FIRST: u32 = 0x0039_7840;

    pub const UI_LIST_NODE_IS_SENTINEL: u32 = 0x0039_7718;

    pub const STR_CASECMP: u32 = 0x0041_aa88;
}

// ---------------------------------------------------------------------------
// Callees the generator emits as `call_indirect` (cross-shard or indirect).

pub(crate) mod addr {

    pub const __BUILTIN_DELETE: u32 = 0x0031_7e50;

    pub const __FIXUNSSFSI: u32 = 0x0041_39f8;
}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// cFEStateSelectPersona_OnWidgetCreated (0x001ad308).

/// The name-hash table of the persona screen (title, locked label, name and
/// description strings).
pub(crate) mod select_persona {}

// ---------------------------------------------------------------------------
// NetConfigAuthPopup_ctor (0x001b6288).

/// `NetConfigAuthPopup` fields.
pub(crate) mod net_config_auth {}

// ---------------------------------------------------------------------------
// cFEStateAuthDNASError_OnWidgetCreated (0x001b6bb8).

/// Name-hash table of the DNAS error screen.
pub(crate) mod dnas_error {}

// ---------------------------------------------------------------------------
// Front-end "create account" flow.

// ---------------------------------------------------------------------------
// Front-end popup confirm widget (option rows).

// ---------------------------------------------------------------------------
// AsyncFile pool / serial.

// ---------------------------------------------------------------------------
// NetConfigAuthPopup_OnWidgetAction.

// ---------------------------------------------------------------------------
// Front-end state hooks: virtual methods on a member object.

// ---------------------------------------------------------------------------
// Net / memcard hooks.

// ---------------------------------------------------------------------------
// NetFEState child events.

// ---------------------------------------------------------------------------
// cFEStateNetAccountMem state stepping.

// ---------------------------------------------------------------------------
// cFEStateLogin / cFEStateOnlineAgreement constructors.

// ---------------------------------------------------------------------------
// Front end.

// ---------------------------------------------------------------------------
// Net FE popups and child-event handlers.

/// Dispatch shape shared by the four net-FE child-event handlers below:
/// compare the event id at `ev+0x18` with two ids and call the matching
/// handler (or the base handler), each returning to its own address.
macro_rules! child_event_switch {
    ($fname:ident, $doc:expr, $ev:expr, $a:expr, $b:expr, $ra:expr, $rb:expr,
     $base:expr, $fa:expr, $fb:expr) => {
        #[doc = $doc]
        pub fn $fname(c: &mut Cpu) {
            guest(c, |c| {
                c.cycles += 6;
                let frame = Frame::open(c, 0x10);
                c.g[V0][0] = $a;
                frame.save_ra(c, 0);
                c.g[V1][0] = lw_2(c, p_4(c.g[$ev][0], 0x18));
                let first = c.g[V1][0] == c.g[V0][0];
                let second;
                if first {
                    second = false;
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = $b;
                    second = c.g[V1][0] == c.g[V0][0];
                    if !second {
                        c.cycles += 2;
                    }
                }
                if first {
                    c.cycles += 4;
                    $fa.call(c, $ra)?;
                } else if second {
                    c.cycles += 4;
                    $fb.call(c, $rb)?;
                } else {
                    c.cycles += 3;
                    callee::NET_FE_STATE_ON_CHILD_EVENT_7.call(c, $base)?;
                }
                frame.restore_ra(c, 0);
                c.cycles += 2;
                frame.close(c);
                Ok(())
            })
        }
    };
}

child_event_switch!(
    cfe_state_create_step1_on_child_event,
    "`void cFEStateCreateStep1_OnChildEvent(NetFEState* self, void* ev, int arg)` \
     (0x1b9428): 0x81e -> save-account answer, 0x82c -> edit-done popup, else \
     the base handler.",
    A1,
    0x81e,
    0x82c,
    0x001b_9458,
    0x001b_9468,
    0x001b_9478,
    callee::CFE_STATE_CREATE_STEP1_ON_SAVE_ACCOUNT_ANSWER,
    callee::CFE_STATE_CREATE_STEP1_ON_EDIT_DONE_POPUP_EVENT
);

child_event_switch!(
    cfe_state_lobby_menu_on_child_event,
    "`void cFEStateLobbyMenu_OnChildEvent(NetFEState* self, void* ev, int arg)` \
     (0x1bdde8): 0x823 -> create-room popup, 0x82a -> room password prompt, \
     else the base handler.",
    A1,
    0x823,
    0x82a,
    0x001b_de18,
    0x001b_de28,
    0x001b_de38,
    callee::CFE_STATE_LOBBY_MENU_ON_CREATE_ROOM_POPUP_EVENT,
    callee::CFE_STATE_LOBBY_MENU_PROMPT_ROOM_PASSWORD
);

child_event_switch!(
    cfe_state_online_main_menu_on_child_event,
    "`void cFEStateOnlineMainMenu_OnChildEvent(NetFEState* self, void* ev, int arg)` \
     (0x1c02f8): 0x82d -> leave popup, 0x846 -> disconnect popup, else the \
     base handler.",
    A1,
    0x82d,
    0x846,
    0x001c_0328,
    0x001c_0338,
    0x001c_0348,
    callee::CFE_STATE_ONLINE_MAIN_MENU_ON_LEAVE_POPUP_EVENT,
    callee::CFE_STATE_ONLINE_MAIN_MENU_ON_DISCONNECT_POPUP_EVENT
);

child_event_switch!(
    cfe_state_net_quick_messages_on_child_event,
    "`void cFEStateNetQuickMessages_OnChildEvent(NetFEState* self, void* ev, int arg)` \
     (0x1c2b48): 0x83a -> save popup, 0x83b -> reset popup, else the base \
     handler.",
    A1,
    0x83a,
    0x83b,
    0x001c_2b78,
    0x001c_2b88,
    0x001c_2b98,
    callee::CFE_STATE_NET_QUICK_MESSAGES_ON_SAVE_POPUP_EVENT,
    callee::CFE_STATE_NET_QUICK_MESSAGES_ON_RESET_POPUP_EVENT
);

// ---------------------------------------------------------------------------
// Shared bodies of the repeated handler shapes (the generated code is
// identical for each group; only the address differs).

// ---------------------------------------------------------------------------
// Front-end widget-notify handlers.

// ---------------------------------------------------------------------------
// Small register helpers.

// ---------------------------------------------------------------------------
// Front-end state: net messenger.

// ---------------------------------------------------------------------------
// Front end: net messenger creation and screen initialisation.

// ---------------------------------------------------------------------------
// Front-end state helpers.

// ---------------------------------------------------------------------------
// Small register helpers.

/// The address `reg + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn at_2(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// Helpers.

// ---------------------------------------------------------------------------
// Front-end state helpers.

// ---------------------------------------------------------------------------
// Front end / net.

// ---------------------------------------------------------------------------
// Small helpers mirroring the generated code's idioms.

// ---------------------------------------------------------------------------
// Front-end async manager.

// ---------------------------------------------------------------------------
// Network configuration popup.

// ---------------------------------------------------------------------------
// Front-end network states.

// ---------------------------------------------------------------------------
// Front-end / online state handlers.

// ---------------------------------------------------------------------------
// Network front end.

// ---------------------------------------------------------------------------
// Front-end widgets.

// ---------------------------------------------------------------------------
// Read-message popup.

/// `lw_5 reg + off`.
#[inline(always)]
pub(crate) fn lw_5(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    Addr(at(c, reg, off)).lw(c)
}

/// `sw_4 reg + off, value`.
#[inline(always)]
pub(crate) fn sw_4(c: &mut Cpu, reg: usize, off: u32, v: u64) {
    Addr(at(c, reg, off)).sw(c, v);
}

// ---------------------------------------------------------------------------
// Front-end / online state handlers.

// ---------------------------------------------------------------------------
// Front end.

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `base + off` (32-bit).
#[inline(always)]
pub(crate) fn at_5(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}

/// `lw_6` of a 32-bit object field.
#[inline(always)]
pub(crate) fn lw_6(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lw(c)
}

/// A `gp_16`-relative global.
#[inline(always)]
pub(crate) fn gp_16(c: &Cpu, off: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Net messenger: "user found" popup.

// ---------------------------------------------------------------------------
// Net FE state: disconnected / interrupted popup events.

// ---------------------------------------------------------------------------
// Use-existing-account: password / account-name validation popups.

// ---------------------------------------------------------------------------
// Chat room: open the keyboard for the message field.

// ---------------------------------------------------------------------------
// ASCII sprintf wrappers (UTF-8 argument to UTF-16 output).

// ---------------------------------------------------------------------------
// `cFEStateCreateStep2_FillGenderList` (0x1bb520): add the two gender strings
// to the list box, select the entry matching `flag == 0`, and let the box
// apply its selection.

// ---------------------------------------------------------------------------
// `cFEStateNetCreateRoomPopup_ValidateRoomName` (0x1bec78): if the room-name
// field is empty, configure the confirm popup for it and show it; return 1
// when a name is present.

// ---------------------------------------------------------------------------
// Front end.

// ---------------------------------------------------------------------------
// FE state: two-row popup screens (the `_v25` handlers).

// ---------------------------------------------------------------------------
// FE state: challenge popup.

// ---------------------------------------------------------------------------
// FE state: chat room.

// ---------------------------------------------------------------------------
// FE state: chat room player selection.

// ---------------------------------------------------------------------------
// FE state: create step 2.

// ---------------------------------------------------------------------------
// FE state constructors.

// ---------------------------------------------------------------------------
// `NetFEState_OnSessionLostPopupEvent` (0x001a9578).
//
// `int NetFEState::OnSessionLostPopupEvent(NetFEState* self, int, int key)`:
// keys 0xf/0x14 close the messenger and move on to the chat/online menu,
// everything else forwards to the default child handler.

// ---------------------------------------------------------------------------
// `cFEUseExistingAccount_OnAbortPopupEvent` (0x001aca88).
//
// `int cFEUseExistingAccount::OnAbortPopupEvent(self, widget, key)`: 0xf/0x14
// close the network messenger popups, everything else goes to the default
// child event handler.

// ---------------------------------------------------------------------------
// `cFEStateLogin_v33` (0x001bf378): the same popup-close sequence as
// `cFEUseExistingAccount::OnAbortPopupEvent`.

// ---------------------------------------------------------------------------
// `cFEStateStats_FormatTime` (0x001c4f58).
//
// `void FormatTime(void* self, char* buf, int frames)`: format a frame count
// as "h:mm:ss.mmm" (or "m:ss.mmm" when under an hour).

// ---------------------------------------------------------------------------
// `cFEStateNetMessenger_SubmitKeyboardInput` (0x001a4750).
//
// `void cFEStateNetMessenger::SubmitKeyboardInput(self)`: if the messenger
// is in the "typing" or "waiting" state, submit the text through the active
// dialog.

// ---------------------------------------------------------------------------
// `LobbyMan_GetErrorString` (0x00260e50).
//
// `char* LobbyMan_GetErrorString(LobbyMan* self, char* buf, int code)`:
// decode the packed error/status word into text.

// ---------------------------------------------------------------------------
// `cSetupMan_ClientRecvMsg0` (0x00269240) and `cSetupMan_ClientRecvMsg2`
// (0x00269300): store the received remote character and queue a reply.

// ---------------------------------------------------------------------------
// Helpers.

// ---------------------------------------------------------------------------

/// `a + off`.
#[inline(always)]
pub(crate) fn p_6(a: u64, off: u32) -> u32 {
    (a as u32).wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Network front-end state machines.

// ---------------------------------------------------------------------------
// cFEStateLobbyMenu_EnterRoom (0x00001bd460).

// ---------------------------------------------------------------------------
// cFEStateOnlineMainMenu_OnLeavePopupEvent (0x00001c0138).

// ---------------------------------------------------------------------------
// PS2SoundManager_Init (0x00002a8cb0).

// ---------------------------------------------------------------------------
// PS2_SONY_CODEC_INTERNAL_InitFrame (0x00003b07f8).

// ---------------------------------------------------------------------------
// NetFEState_v32 (0x00001a8830).

// ---------------------------------------------------------------------------
// NetFEState_ShowDisconnectedPopup (0x00001a9930).

// ---------------------------------------------------------------------------
// Functions.

// ---------------------------------------------------------------------------
// Addresses and helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p_7(a: u64, off: u32) -> u32 {
    (a as u32).wrapping_add(off)
}

/// `self->field = v` for a word field.
#[inline(always)]
pub(crate) fn sw_7(c: &mut Cpu, base: u64, off: u32, v: u64) {
    Addr(p_7(base, off)).sw(c, v);
}

// ---------------------------------------------------------------------------
// Front end: widget-created handlers and stats column navigation.

// ---------------------------------------------------------------------------
// 0x001b7650 cFEStateNetAccountMem_ShowPopup
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Functions.

pub(crate) mod fe_async {}

// mpEngine

// mpParentState (a cFEObj with a vtable at +8)

// mpScreen

// mTextColour (copied to the scroller)

// mScrollIndex

// mszSender

// mpKeyboard

// the message list header (S2 in AddMessage)

// first slot of the list

// one past the last used slot

// the message the list is limited by

// GetHashValue32 (StrHash)

// cUIEngine_addScreenByHashName

// cUIScreen_playFrame

// cUIScreen_getObjectByHashName

// cUITextScroll_setInputMap

// cFEStateReadMessagePopup_RefreshText

// cFEStateReadMessagePopup_LoadMessages

// cFEStateReadMessagePopup_AddSentMessage

// NetFEState_Update

// NetFEState_HandleNetEvent

// NetFEState_OnWidgetAction

// NetFEState_OpenKeyboardStr

// cKeyboardPopup_SetKeyEnabled

// cKeyboardPopup_SetFunctionKeysEnabled

// BuddyMan_Create

// BuddyMan_IsConnected

// BuddyMan_Reconnect

// BuddyMan_SetPresence

// BuddyMan_SendMessage

// LobbyMan_Disconnect

// memmove

// the list's insert-or-notify helper of AddMessage

// ---------------------------------------------------------------------------
// `cFEUseExistingAccount_Update` (0x001ac150): the per-frame update is the
// network front end's (`NetFEState_Update`).

// ---------------------------------------------------------------------------
// `cFEUseExistingAccount_OnWidgetCreated` (0x001ac170): names the text
// widgets of the account screen. `text->mHashName` picks the `mMiscData` tag
// (0 account name, 1 password, 2 forgot password, 3 forgot account, 4 OK), the
// Enter* widgets are cleared, and the forgot-password widget is remembered.
// `s1` is the widget, `s2` the screen; `s0` holds the name hash.

// ---------------------------------------------------------------------------
// `cFEUseExistingAccount_OnPopupEvent` (0x001ac920): routes the popup event by
// the popup's `miMiscData` tag (0x80e abort, 0x80f email, 0x81e save, 0x82c
// login), anything else to the net front end's child handler.

// ---------------------------------------------------------------------------
// `cFEUseExistingAccount_OnLoginPopupEvent` (0x001acb48): the login popup's
// answers. 17 sets `mbAskSave` and forwards; 15/16 clear it, forward and open
// the persona select; 22 asks "save account?" when `mbAskSave` is set.

// ---------------------------------------------------------------------------
// `cFEUseExistingAccount_OnSaveAccountAnswer` (0x001accd0): the "save account"
// yes/no answer. Yes (15) creates the account record and pushes it as a popup;
// 16 and 20 open the persona select; anything else is forwarded.

// ---------------------------------------------------------------------------
// `cFEUseExistingAccount_OnKeyboardDone` (0x001acdd0): the keyboard finished.
// Tag 6 copies the typed name into the "enter account name" text and the
// LobbyMan account; tag 7 masks the typed password.

// The widget's name hash is compared with the hash of each name in turn.

// Text ids shown by the labels and buttons (string table offsets; the
// `-` ones are below the table base).

// -0x2338

// -0x328

/// `cFEStateChatRoom::cFEStateChatRoom(this)` (0x1b1f88): the base
/// `NetFEState` constructor, then the chat room's vtable (0x46ae58), hash
/// name 0x3d at +0xc, two zeroed 8-byte slots below the chat-line table at
/// +0x704, the counters at +0x6ec..+0x6f4, the 1.0f/0 stack values copied
/// into the text fields at +0x72c..+0x73b, and the name string (the word at
/// `gp-0xc8` names the table, its +0x80 word the string) copied to +0x70c.
pub fn cfe_state_chat_room_ctor_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x30);
        c.g[A2][0] = 0;
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        call_ptr(c, 0x001a_8500, 0x001b_1fa0)?;
        let this = c.g[S0][0] as u32;
        c.g[V1][0] = sx(0x0047_0000u32.wrapping_sub(0x51a8));
        c.g[V0][0] = 0x3d;
        c.sw(this.wrapping_add(0xc), c.g[V0][0]);
        c.sw(this.wrapping_add(0x8), c.g[V1][0]);
        c.g[V0][0] = sx(this.wrapping_add(0x704));
        c.sw(this.wrapping_add(0x6f8), 0);
        c.g[V1][0] = 0x1;
        loop {
            c.cycles += 7;
            c.sw((c.g[V0][0] as u32).wrapping_sub(0x8), 0);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
            c.sw(c.g[V0][0] as u32, 0);
            let more = (c.g[V1][0] as i64) >= 0;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x001b_1fc0);
            }
        }
        c.cycles += 26;
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 0);
        c.g[A0][0] = sx(this.wrapping_add(0x70c));
        c.sw(this.wrapping_add(0x6ec), 0);
        let a = frame.at(c, 0xc);
        c.swc1(0, a);
        let a = frame.at(c, 0x0);
        c.swc1(0, a);
        let a = frame.at(c, 0x4);
        c.swc1(0, a);
        let a = frame.at(c, 0x8);
        c.swc1(0, a);
        c.sw(this.wrapping_add(0x6f0), 0);
        c.sw(this.wrapping_add(0x6f4), 0);
        let a = frame.at(c, 0x7);
        c.ldl(2, a);
        let a = frame.at(c, 0x0);
        c.ldr(2, a);
        let a = frame.at(c, 0xf);
        c.ldl(3, a);
        let a = frame.at(c, 0x8);
        c.ldr(3, a);
        c.sdl(2, this.wrapping_add(0x733));
        c.sdr(2, this.wrapping_add(0x72c));
        c.sdl(3, this.wrapping_add(0x73b));
        c.sdr(3, this.wrapping_add(0x734));
        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x80));
        call_ptr(c, 0x0041_66f4, 0x001b_2030)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0x10);
        frame.restore(c, S0, 0x20);
        frame.close(c);
        Ok(())
    })
}

// Used by the remaining test fixtures only.

// ---------------------------------------------------------------------------
// cFEStateNetCreateRoomPopup_OnWidgetCreated (0x1be8b0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateNetCreateRoomPopup_v25 (0x1bed58)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateLogin_Update (0x1bef40)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateLogin_v31 (0x1bf228)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateLogin_OnAccountMemPopupEvent (0x1bf438)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateLogin: popup event routing.

// ---------------------------------------------------------------------------
// cFEStateLogin / cFEStateOnlineMainMenu: help popup setup (`v25`).

// ---------------------------------------------------------------------------
// cFEStateOnlineMainMenu: update and widget-created routing.

// ---------------------------------------------------------------------------
// cFEStateOnlineAgreement: constructor.

// ---------------------------------------------------------------------------
// cFEStateNetCreateRoomPopup_OnWidgetAction.

// ---------------------------------------------------------------------------
// cFEStateLogin_OnWidgetCreated.

// ---------------------------------------------------------------------------
// cFEStateLogin_OnWidgetAction.

// ---------------------------------------------------------------------------
// cFEStateOnlineAgreement_LoadTermsText.

// ---------------------------------------------------------------------------
// cFEStateNetQuickPlayPopup_OnWidgetCreated.

// Callees, all called through the function table as the generated bodies do.

// ---------------------------------------------------------------------------
// cFEStateNetQuickPlayPopup_OnWidgetAction (0x001c1560)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateStats_RefreshResults (0x001c3310)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateStats_SetEventCourseVisible (0x001c4538)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateStats_FillEventList (0x001c47a8)
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as TEST_RA;
    use crate::difftest::Rng;
    use crate::difftest::scramble;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::gp_at;

    use crate::difftest::events::driven;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    // ---------------------------------------------------------------- net/fe

    // ----------------------------------------------------------------- child events

    // -------------------------------------------------- net account mem stepping

    // ------------------------------------------------------------ state ctors

    // -----------------------------------------------------------------------
    // 0x1b0f60 cFEStateOnlineCharacterSelect_ctor.

    // -----------------------------------------------------------------------
    // 0x1be7d8 cFEStateNetCreateRoomPopup_ctor.

    // ------------------------------------------------------------------
    // Front end.

    // ------------------------------------------------------- net FE handlers

    /// Store a 32-bit word at `at`.
    pub(crate) fn w_2(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    // ------------------------------------------------------------------
    // Front-end.

    // ------------------------------------------------- rate: front-end timers

    /// The zeroed BELibrary dummy.
    pub(crate) const BE: u32 = DATA + 0x3_0000;

    /// The dummy world.
    pub(crate) const WORLD_2: u32 = DATA + 0x8_0000;

    // ---------------------------------------------------------------- front end

    // ---------------------------------------------------------- front-end states

    /// `DLHeap_InitArena(&MEM_HEAP, arena, 0x40000)`: the game heap over test
    /// memory, for the paths that allocate.
    pub(crate) fn heap_init_5(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        c.g[A0][0] = MEM_HEAP as u64;
        c.g[A1][0] = (DATA + 0x4_0000) as u64;
        c.g[A2][0] = 0x4_0000;
        c.g[RA][0] = TEST_RA as u64;
        c.pc = 0x0031_ff60;
        ee::s10::DLHeap_InitArena(c);
        assert_eq!(c.pc, TEST_RA as u32, "DLHeap_InitArena did not return");
    }

    // ------------------------------------------------------------------ front end

    // -----------------------------------------------------------------------
    // Net/online front-end states.

    // ------------------------------------------------------------------
    // Front-end network states.

    pub(crate) const SEEDS_12: u32 = 200;

    /// An empty guest function (returns at once, 2 cycles).
    pub(crate) const EMPTY: u32 = 0x0038_dc60;

    pub(crate) fn w16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    pub(crate) fn w32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A `gp_12`-relative global address.
    pub(crate) fn gpat(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    /// `{ short delta; short; void (*fn)(); }` at `vt + off`.
    pub(crate) fn slot_6(c: &mut Cpu, vt: u32, off: u32, func: u32) {
        w16(c, vt + off, 0);
        w32(c, vt + off + 4, func);
    }

    /// A zeroed BE-library singleton at `gp_12-0x1f04` (otherwise the UI/FE
    /// helpers fall into the lazy disc load at `0x3de768`).
    pub(crate) fn be_library_8(c: &mut Cpu) {
        w32(c, gpat(-0x1f04), DATA + 0x30_0000);
    }

    /// The engine's size-class pool_4 allocator: the "pools ready" flag plus
    /// sixteen free nodes per size class.
    pub(crate) fn pool_4(c: &mut Cpu) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x6000),
            (0x2a7c, 0x32000),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        w32(c, gpat(0xdd8), 1);
        for (i, (slot_off, head)) in POOLS.into_iter().enumerate() {
            let i = i as u32;
            let pool_4 = DATA + 0x40_0000 + 0x4_0000 * i;
            let base = DATA + 0x80_0000 + 0x4000 * i;
            for n in 0..16u32 {
                let node = base + 0x400 * n;
                w32(c, node, if n == 15 { 0 } else { node + 0x400 });
            }
            w32(c, pool_4 + head, base);
            w32(c, GAME_GP + slot_off, pool_4);
        }
    }

    /// The world_5 singleton at `gp_12-0x848` with an empty race-manager rider
    /// list (a rider loop on junk data runs away).
    pub(crate) fn world_5(c: &mut Cpu) {
        let w = DATA + 0x2_0000;
        w32(c, gpat(-0x848), w);
        w32(c, w + 0x78, DATA + 0x2_1000);
        w32(c, w + 0x84, DATA + 0x2_2000);
        w32(c, DATA + 0x2_2000 + 0xc, DATA + 0x2_3000);
        w32(c, DATA + 0x2_2000 + 0x84, DATA + 0x2_4000);
        w32(c, DATA + 0x2_4000, 0);
        w32(c, w + 0xc0, DATA + 0x2_5000);
    }

    /// All the standard fixtures.
    pub(crate) fn env(c: &mut Cpu) {
        be_library_8(c);
        world_5(c);
        pool_4(c);
    }

    // ------------------------------------------------------------------
    // Front-end / online state handlers.

    // A setup wrapper that also runs `alloc_base_3`.

    // --------------------------------------------------------------- net events

    // ------------------------------------------------------- front-end widget

    // ---------------------------------------------------- read-message popup

    // ------------------------------------------------------------------
    // Shared fixtures.

    pub(crate) fn w_4(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    /// The BELibrary dummy, the world/race-manager chain and the interface
    /// table the game normally builds at boot.
    pub(crate) fn globals_9(c: &mut Cpu) {
        let be = DATA + 0x30_0000;
        let world = DATA + 0x8_0000;
        w_4(c, GAME_GP.wrapping_sub(0x1f04), be);
        w_4(c, GAME_GP.wrapping_sub(0x1efc), 0);
        w_4(c, 0x0053_08a8, DATA + 0x30_1000);
        w_4(c, GAME_GP.wrapping_sub(0x848), world);
        let game = world + 0x1000;
        w_4(c, world + 0x84, game);
        let race = world + 0x2000;
        w_4(c, game + 0xc, race);
        w_4(c, race + 0x7c, 0);
        w_4(c, race + 0x28, world + 0x3000);
        w_4(c, DATA + 0x30_1000 + 4, DATA + 0x30_2000);
        w_4(c, DATA + 0x30_2000 + 8, 0);
        w_4(c, DATA + 0x30_2000 + 0xc, fakes::FAKE);
    }

    /// The engine's size-class pool_7 allocator: each pool_7's start is stored in
    /// its `gp` slot, its free-list head at `start + size`, and eight free
    /// blocks inside the pool_7's range (so `MEM_IsPoolPointer` accepts them).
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
        w_4(c, GAME_GP.wrapping_add(0xdd8), 1);
        for (i, (slot, size)) in POOLS.into_iter().enumerate() {
            let i = i as u32;
            let start = DATA + 0x40_0000 + 0x4_0000 * i;
            for n in 0..8u32 {
                let node = start + 0x40 * (n + 1);
                w_4(c, node, if n == 7 { 0 } else { node + 0x40 });
            }
            w_4(c, start + size, start + 0x40);
            w_4(c, GAME_GP + slot, start);
        }
    }

    pub(crate) fn heap_init_9(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        const RET: u64 = 0x0012_3450;
        c.g[A0][0] = MEM_HEAP as u64;
        c.g[A1][0] = (DATA + 0x4_0000) as u64;
        c.g[A2][0] = 0x20_0000;
        c.g[RA][0] = RET;
        c.pc = 0x0031_ff60;
        ee::s10::DLHeap_InitArena(c);
        assert_eq!(c.pc, RET as u32, "DLHeap_InitArena did not return");
    }

    pub(crate) fn base_11(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        c.g[GP][0] = GAME_GP as u64;
        heap_init_9(c);
        let r = fakes::machine(c, seed, salt, calls);
        globals_9(c);
        pool_7(c);
        r
    }

    // ---------------------------------------------------------------- front end

    // ---------------------------------------------------------------- front end

    pub(crate) const W_7: u32 = DATA + 0x5_0000;

    /// `check`, but a caller-saved difference fails too: scratch registers are
    /// visible to fake callees, so nothing may differ.
    pub(crate) fn check_all_2(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..crate::difftest::seed_count(seeds) {
            let r = crate::difftest::compare(generated, hand, &|c| setup(c, seed));
            assert!(
                r.hard.is_empty() && r.soft.is_empty() && r.lohi.is_empty(),
                "seed {seed}: hard {:#?} soft {:#?} lohi {:#?}",
                r.hard,
                r.soft,
                r.lohi
            );
        }
    }

    // ------------------------------------- cFEStateNetConfig_LoadConfigList

    driven!(gen_async_file_finish, ee::s14::f_003df028__generated);

    driven!(gen_async_file_free, ee::s14::f_003defc0__generated);

    driven!(gen_async_file_on_close, ee::s14::f_003df0b8__generated);

    driven!(gen_async_file_on_open, ee::s14::f_003df2c0__generated);

    driven!(gen_async_file_on_read_chunk, ee::s14::f_003df0f0__generated);

    driven!(gen_async_file_on_size, ee::s14::f_003df1e0__generated);

    driven!(gen_async_file_pool_pop, ee::s14::f_003deed8__generated);

    driven!(gen_async_file_pool_push, ee::s14::f_003dee70__generated);

    driven!(gen_async_file_cancel, ee::s14::f_003dfaf0__generated);

    driven!(gen_async_file_get_result, ee::s14::f_003df9d8__generated);

    driven!(gen_async_file_init, ee::s14::f_003df488__generated);

    driven!(gen_async_file_load_into, ee::s14::f_003df748__generated);

    driven!(gen_async_file_load, ee::s14::f_003df690__generated);

    driven!(gen_async_file_read_range, ee::s14::f_003df808__generated);

    driven!(gen_async_file_set_callback, ee::s14::f_003df8e8__generated);

    driven!(gen_async_file_shutdown, ee::s14::f_003df570__generated);

    // Arm totals (cycles of the generated body) each fixture must reach.

    driven!(
        gen_async_file_on_read_range_chunk,
        ee::s14::f_003df3c0__generated
    );

    use crate::difftest::fresh;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // Fixture blocks, all clear of the fake log (DATA+0x100000), the fake
    // pointers (DATA..DATA+0x40000) and the oc736 mailboxes.

    macro_rules! oc866_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $k:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC866_CTRL) != OC866_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let cfg = OC866_CTRL + 0x100 + 0x40 * $k;
                    let n = c.bus.read32(cfg + 4);
                    c.bus.write32(cfg + 4, n + 1);
                    if n < 32 && (c.bus.read32(cfg) >> n) & 1 != 0 {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake_call(c, $addr);
                    if c.pc == ra && n < 8 && (c.bus.read32(cfg + 8) >> n) & 1 != 0 {
                        c.g[V0][0] = c.bus.read32(cfg + 0x10 + 4 * n) as u64;
                    }
                }
            )*
        };
    }

    oc866_fakes!();

    #[test]
    fn cfe_state_chat_room_ctor_matches() {
        check(
            ee::s03::f_001b1f88__generated,
            cfe_state_chat_room_ctor_2,
            200,
            &|c, seed| {
                let mut r = Rng(0x1f88_0002 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x001b_1f88;
                c.g[A0][0] = sx(DATA);
                c.g[GP][0] = GAME_GP as u64;
                // gp-0xc8 names the table; its +0x80 word is the name string.
                c.bus.write32(GAME_GP.wrapping_sub(0xc8), DATA + 0x400);
                c.bus.write32(DATA + 0x480, DATA + 0x500);
                for (i, b) in b"chat\0".iter().enumerate() {
                    c.bus.write8(DATA + 0x500 + i as u32, *b);
                }
            },
        );
    }

    // -----------------------------------------------------------------
    // Tests of the formerly unregistered net-config / lobby-menu /
    // messenger ports: gated fakes for the callees that have an override
    // slot, real leaf callees otherwise.

    macro_rules! fa_fakes {
        ($(($fake:ident, $slot:expr, $gen:path, $addr:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(FA_CTRL) != FA_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $gen);
                    }
                    fa_fake_call(c, $addr);
                }
            )*
        };
    }

    fa_fakes!();

    use crate::difftest::run_generated;

    use ssx3_ee_rt::cpu::sx;
    use std::collections::BTreeSet;

    macro_rules! oc904_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $post:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC904_CTRL) != OC904_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake_call(c, $addr);
                    if c.pc == ra {
                        $post(c);
                    }
                }
            )*
        };
    }

    oc904_fakes!();

    pub(crate) const SELF: u32 = DATA + 0x1000;

    /// Fixture areas, clear of the fake log (DATA+0x100000) and of the
    /// pointers the fakes return (remapped into `OC910_WIN`).
    pub(crate) const OC910_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC910_MAGIC: u32 = 0x0c91_0c0d;

    /// Forced result of fake call `n`: word `n & 0x3f` (0: the fake's own
    /// pointer, else `v0 = word - 1`).
    pub(crate) const OC910_RES: u32 = OC910_CTRL + 0x1000;

    /// Pointers returned by the fakes point into this window (every 0x100
    /// bytes, +0xc holds a vtable pointer).
    pub(crate) const OC910_WIN: u32 = DATA + 0x21_0000;

    /// Vtable of the window objects: half delta at +8, method at +0xc.
    pub(crate) const OC910_VT: u32 = DATA + 0x22_0000;

    pub(crate) const OC910_THIS: u32 = DATA + 0x23_0000;

    pub(crate) const OC910_WORLD: u32 = DATA + 0x24_0000;

    pub(crate) const OC910_LOBBY: u32 = DATA + 0x25_0000;

    pub(crate) const OC910_WIDGET: u32 = DATA + 0x26_0000;

    /// Object whose +0x100 half and +0x104 method the Init's first call uses.
    pub(crate) const OC910_OBJ: u32 = DATA + 0x27_0000;

    /// The fake callee: log the call like `fakes::fake_call`, then apply the
    /// forced result of this call index; an unforced pointer result is moved
    /// into the window.
    pub(crate) fn oc910_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake_call(c, addr);
        if c.pc == ra {
            let m = c.bus.read32(OC910_RES + 4 * (n & 0x3f));
            if m != 0 {
                c.g[V0][0] = m.wrapping_sub(1) as u64;
            } else {
                c.g[V0][0] = (OC910_WIN + (c.g[V0][0] as u32 & 0xf00)) as u64;
            }
        }
    }

    /// Gated fakes of the callees in their override slots.
    macro_rules! oc910_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC910_CTRL) != OC910_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc910_call(c, $addr);
                }
            )*
            fn oc910_install() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc910_fakes!(
        (
            oc910_fk_00144d98,
            OC910_PREV_00144D98,
            ee::s01::OVERRIDE_00144D98,
            ee::s01::f_00144d98__generated,
            0x0014_4d98
        ),
        (
            oc910_fk_00144df0,
            OC910_PREV_00144DF0,
            ee::s01::OVERRIDE_00144DF0,
            ee::s01::f_00144df0__generated,
            0x0014_4df0
        ),
        (
            oc910_fk_001451e8,
            OC910_PREV_001451E8,
            ee::s01::OVERRIDE_001451E8,
            ee::s01::f_001451e8__generated,
            0x0014_51e8
        ),
        (
            oc910_fk_0014dc80,
            OC910_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc910_fk_0014dd58,
            OC910_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc910_fk_00192d00,
            OC910_PREV_00192D00,
            ee::s02::OVERRIDE_00192D00,
            ee::s02::f_00192d00__generated,
            0x0019_2d00
        ),
        (
            oc910_fk_001a8918,
            OC910_PREV_001A8918,
            ee::s03::OVERRIDE_001A8918,
            ee::s03::f_001a8918__generated,
            0x001a_8918
        ),
        (
            oc910_fk_001a8a40,
            OC910_PREV_001A8A40,
            ee::s03::OVERRIDE_001A8A40,
            ee::s03::f_001a8a40__generated,
            0x001a_8a40
        ),
        (
            oc910_fk_001a8e40,
            OC910_PREV_001A8E40,
            ee::s03::OVERRIDE_001A8E40,
            ee::s03::f_001a8e40__generated,
            0x001a_8e40
        ),
        (
            oc910_fk_001a9890,
            OC910_PREV_001A9890,
            ee::s03::OVERRIDE_001A9890,
            ee::s03::f_001a9890__generated,
            0x001a_9890
        ),
        (
            oc910_fk_001a98b0,
            OC910_PREV_001A98B0,
            ee::s03::OVERRIDE_001A98B0,
            ee::s03::f_001a98b0__generated,
            0x001a_98b0
        ),
        (
            oc910_fk_001a9b58,
            OC910_PREV_001A9B58,
            ee::s03::OVERRIDE_001A9B58,
            ee::s03::f_001a9b58__generated,
            0x001a_9b58
        ),
        (
            oc910_fk_001a9bc0,
            OC910_PREV_001A9BC0,
            ee::s03::OVERRIDE_001A9BC0,
            ee::s03::f_001a9bc0__generated,
            0x001a_9bc0
        ),
        (
            oc910_fk_001a9c50,
            OC910_PREV_001A9C50,
            ee::s03::OVERRIDE_001A9C50,
            ee::s03::f_001a9c50__generated,
            0x001a_9c50
        ),
        (
            oc910_fk_001ab108,
            OC910_PREV_001AB108,
            ee::s03::OVERRIDE_001AB108,
            ee::s03::f_001ab108__generated,
            0x001a_b108
        ),
        (
            oc910_fk_001ab178,
            OC910_PREV_001AB178,
            ee::s03::OVERRIDE_001AB178,
            ee::s03::f_001ab178__generated,
            0x001a_b178
        ),
        (
            oc910_fk_001ab288,
            OC910_PREV_001AB288,
            ee::s03::OVERRIDE_001AB288,
            ee::s03::f_001ab288__generated,
            0x001a_b288
        ),
        (
            oc910_fk_001ab370,
            OC910_PREV_001AB370,
            ee::s03::OVERRIDE_001AB370,
            ee::s03::f_001ab370__generated,
            0x001a_b370
        ),
        (
            oc910_fk_001af930,
            OC910_PREV_001AF930,
            ee::s03::OVERRIDE_001AF930,
            ee::s03::f_001af930__generated,
            0x001a_f930
        ),
        (
            oc910_fk_001afa60,
            OC910_PREV_001AFA60,
            ee::s03::OVERRIDE_001AFA60,
            ee::s03::f_001afa60__generated,
            0x001a_fa60
        ),
        (
            oc910_fk_001afd88,
            OC910_PREV_001AFD88,
            ee::s03::OVERRIDE_001AFD88,
            ee::s03::f_001afd88__generated,
            0x001a_fd88
        ),
        (
            oc910_fk_001b0850,
            OC910_PREV_001B0850,
            ee::s03::OVERRIDE_001B0850,
            ee::s03::f_001b0850__generated,
            0x001b_0850
        ),
        (
            oc910_fk_001b0c08,
            OC910_PREV_001B0C08,
            ee::s03::OVERRIDE_001B0C08,
            ee::s03::f_001b0c08__generated,
            0x001b_0c08
        ),
        (
            oc910_fk_001b0f60,
            OC910_PREV_001B0F60,
            ee::s03::OVERRIDE_001B0F60,
            ee::s03::f_001b0f60__generated,
            0x001b_0f60
        ),
        (
            oc910_fk_001b1760,
            OC910_PREV_001B1760,
            ee::s03::OVERRIDE_001B1760,
            ee::s03::f_001b1760__generated,
            0x001b_1760
        ),
        (
            oc910_fk_001b1a08,
            OC910_PREV_001B1A08,
            ee::s03::OVERRIDE_001B1A08,
            ee::s03::f_001b1a08__generated,
            0x001b_1a08
        ),
        (
            oc910_fk_001b1b10,
            OC910_PREV_001B1B10,
            ee::s03::OVERRIDE_001B1B10,
            ee::s03::f_001b1b10__generated,
            0x001b_1b10
        ),
        (
            oc910_fk_001b1f88,
            OC910_PREV_001B1F88,
            ee::s03::OVERRIDE_001B1F88,
            ee::s03::f_001b1f88__generated,
            0x001b_1f88
        ),
        (
            oc910_fk_001b33d8,
            OC910_PREV_001B33D8,
            ee::s03::OVERRIDE_001B33D8,
            ee::s03::f_001b33d8__generated,
            0x001b_33d8
        ),
        (
            oc910_fk_001b3d20,
            OC910_PREV_001B3D20,
            ee::s03::OVERRIDE_001B3D20,
            ee::s03::f_001b3d20__generated,
            0x001b_3d20
        ),
        (
            oc910_fk_001bfbb8,
            OC910_PREV_001BFBB8,
            ee::s03::OVERRIDE_001BFBB8,
            ee::s03::f_001bfbb8__generated,
            0x001b_fbb8
        ),
        (
            oc910_fk_0025b800,
            OC910_PREV_0025B800,
            ee::s06::OVERRIDE_0025B800,
            ee::s06::f_0025b800__generated,
            0x0025_b800
        ),
        (
            oc910_fk_0025d800,
            OC910_PREV_0025D800,
            ee::s06::OVERRIDE_0025D800,
            ee::s06::f_0025d800__generated,
            0x0025_d800
        ),
        (
            oc910_fk_0025da90,
            OC910_PREV_0025DA90,
            ee::s06::OVERRIDE_0025DA90,
            ee::s06::f_0025da90__generated,
            0x0025_da90
        ),
        (
            oc910_fk_0025e6d0,
            OC910_PREV_0025E6D0,
            ee::s06::OVERRIDE_0025E6D0,
            ee::s06::f_0025e6d0__generated,
            0x0025_e6d0
        ),
        (
            oc910_fk_0025f1e0,
            OC910_PREV_0025F1E0,
            ee::s06::OVERRIDE_0025F1E0,
            ee::s06::f_0025f1e0__generated,
            0x0025_f1e0
        ),
        (
            oc910_fk_0025f248,
            OC910_PREV_0025F248,
            ee::s06::OVERRIDE_0025F248,
            ee::s06::f_0025f248__generated,
            0x0025_f248
        ),
        (
            oc910_fk_00260f80,
            OC910_PREV_00260F80,
            ee::s06::OVERRIDE_00260F80,
            ee::s06::f_00260f80__generated,
            0x0026_0f80
        ),
        (
            oc910_fk_002613c8,
            OC910_PREV_002613C8,
            ee::s06::OVERRIDE_002613C8,
            ee::s06::f_002613c8__generated,
            0x0026_13c8
        ),
        (
            oc910_fk_00261460,
            OC910_PREV_00261460,
            ee::s06::OVERRIDE_00261460,
            ee::s06::f_00261460__generated,
            0x0026_1460
        ),
        (
            oc910_fk_00263018,
            OC910_PREV_00263018,
            ee::s07::OVERRIDE_00263018,
            ee::s07::f_00263018__generated,
            0x0026_3018
        ),
        (
            oc910_fk_00263270,
            OC910_PREV_00263270,
            ee::s07::OVERRIDE_00263270,
            ee::s07::f_00263270__generated,
            0x0026_3270
        ),
        (
            oc910_fk_00317670,
            OC910_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc910_fk_00317d70,
            OC910_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc910_fk_00318448,
            OC910_PREV_00318448,
            ee::s10::OVERRIDE_00318448,
            ee::s10::f_00318448__generated,
            0x0031_8448
        ),
        (
            oc910_fk_003184e8,
            OC910_PREV_003184E8,
            ee::s10::OVERRIDE_003184E8,
            ee::s10::f_003184e8__generated,
            0x0031_84e8
        ),
        (
            oc910_fk_00397cc0,
            OC910_PREV_00397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc910_fk_0039c870,
            OC910_PREV_0039C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc910_fk_003e6448,
            OC910_PREV_003E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
        (
            oc910_fk_00417828,
            OC910_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
    );

    /// The machine, the ELF image (jump tables), the armed fakes with random
    /// results, the window, the objects and the globals the four functions read.
    /// `RES` forcing: 50% own pointer, 25% result 0, 25% result 1.
    pub(crate) fn oc910_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        oc910_install();
        c.bus.write32(OC910_CTRL, OC910_MAGIC);
        for i in 0..0x40u32 {
            let m = match r.next_u32() % 4 {
                0 | 1 => 0,
                2 => 1,
                _ => 2,
            };
            c.bus.write32(OC910_RES + 4 * i, m);
        }
        fill(c, &mut r, OC910_WIN, 0x500);
        for k in 0..16 {
            c.bus.write32(OC910_WIN + k * 0x100 + 0xc, OC910_VT);
        }
        c.bus.write16(OC910_VT + 8, (r.next_u32() & 0xfff0) as u16);
        c.bus.write32(OC910_VT + 0xc, FAKE);
        fill(c, &mut r, OC910_THIS, 0x200);
        fill(c, &mut r, OC910_WORLD, 0x100);
        fill(c, &mut r, OC910_LOBBY, 0x100);
        fill(c, &mut r, OC910_WIDGET, 0x100);
        c.bus
            .write16(OC910_OBJ + 0x100, (r.next_u32() & 0xfff0) as u16);
        c.bus.write32(OC910_OBJ + 0x104, FAKE + 0x10);
        let gp = GAME_GP;
        c.bus.write32(gp.wrapping_sub(0xc8), OC910_LOBBY);
        c.bus.write32(gp.wrapping_sub(0x848), OC910_WORLD);
        let buddy = if r.next_u32() % 3 == 0 { 0 } else { OC910_WIN };
        c.bus.write32(gp.wrapping_add(0x238), buddy);
        let flag = if r.next_u32() % 2 == 0 {
            0
        } else {
            r.next_u32() | 1
        };
        c.bus.write32(gp.wrapping_add(0x1d98), flag);
        r
    }

    /// Distinct total cycle counts of the generated body over the seeds.
    pub(crate) fn oc910_paths(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> BTreeSet<u64> {
        let mut seen = BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        seen
    }

    // ---- cFEStateChallengeReceivedPopup_Init ----

    /// Race-setup popup `Init`: opens the screen by hash, starts the buddy
    /// manager and copies the challenger's settings into the race interface.
    pub(crate) fn oc910_init_setup(c: &mut Cpu, seed: u32) {
        oc910_base(c, seed, 0x0c91_0001, 24);
        // The screen creation (call 2) fails every fourth seed.
        if seed % 4 == 0 {
            c.bus.write32(OC910_RES + 8, 1);
        } else if seed % 4 == 1 {
            c.bus.write32(OC910_RES + 8, 0);
        }
        c.bus.write32(OC910_THIS + 8, OC910_OBJ);
        c.g[A0][0] = OC910_THIS as u64;
        c.pc = 0x001a_fe68;
    }

    /// The screen failing, the buddy-manager arms, the challenger missing or
    /// present and unwinds give several distinct paths.
    #[test]
    fn c_fe_state_challenge_received_popup_init_paths() {
        let seen = oc910_paths(ee::s03::f_001afe68__generated, 240, &oc910_init_setup);
        assert!(seen.len() >= 4, "only {} paths: {seen:?}", seen.len());
    }

    // ---- cFEStateChallengeReceivedPopup_v31 ----

    /// Net events the popup's switch (jump table at 0x4636d0, events 0xe3..=0x113)
    /// handles, one per arm, and three out of range.
    pub(crate) const OC910_V31_EVENTS: [u32; 14] = [
        0xe3,
        0xe4,
        0xe5,
        0xed,
        0xef,
        0xf3,
        0x110,
        0x100,
        0xe2,
        0x114,
        0,
        0xef,
        0xef,
        0xffff_ffff,
    ];

    pub(crate) fn oc910_v31_setup(c: &mut Cpu, seed: u32) {
        oc910_base(c, seed, 0x0c91_0002, 12);
        c.g[A0][0] = OC910_THIS as u64;
        c.g[A1][0] = OC910_V31_EVENTS[(seed % 14) as usize] as u64;
        c.pc = 0x001b_0708;
    }

    #[test]
    fn c_fe_state_challenge_received_popup_v31_paths() {
        let seen = oc910_paths(ee::s03::f_001b0708__generated, 14 * 16, &oc910_v31_setup);
        assert!(seen.len() >= 8, "only {} paths: {seen:?}", seen.len());
    }

    // ---- cFEStateOnlineCharacterSelect_v31 ----

    /// Events of the jump table at 0x4638d0 (events 0xe0..=0x113), one per arm,
    /// and out-of-range ones.
    pub(crate) const OC910_CHARSEL_EVENTS: [u32; 10] =
        [0xe0, 0xe1, 0xee, 0xf3, 0xf5, 0xf6, 0xf7, 0x10c, 0xdf, 0x114];

    pub(crate) fn oc910_charsel_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc910_base(c, seed, 0x0c91_0003, 8);
        // Event 0xf3 tests the sign of the word at 0x534b30 + 0x32c.
        let word = if (seed / 10) % 2 == 0 {
            0xffff_fff0
        } else {
            r.next_u32() & 0x7fff_ffff
        };
        c.bus.write32(0x0053_4b30 + 0x32c, word);
        c.g[A0][0] = OC910_THIS as u64;
        c.g[A1][0] = OC910_CHARSEL_EVENTS[(seed % 10) as usize] as u64;
        c.pc = 0x001b_15d8;
    }

    #[test]
    fn c_fe_state_online_character_select_v31_paths() {
        let seen = oc910_paths(ee::s03::f_001b15d8__generated, 200, &oc910_charsel_setup);
        assert!(seen.len() >= 8, "only {} paths: {seen:?}", seen.len());
    }

    // ---- cFEStateChatRoom_OnWidgetAction ----

    /// Widget actions 1..=0xd of the jump table at 0x463d40, and two others.
    pub(crate) const OC910_CHAT_EVENTS: [u32; 15] =
        [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 0, 0x20];

    pub(crate) fn oc910_chat_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc910_base(c, seed, 0x0c91_0004, 16);
        let event = OC910_CHAT_EVENTS[(seed % 15) as usize];
        // Events 1 and 2 scan six hash slots (sprintf = call 2i, StrHash =
        // call 2i+1) for the widget's hash (+0x38): the match comes at
        // iteration k (0..6), or never (k 6, 7).
        let k = (seed / 15) % 8;
        for i in 0..6u32 {
            c.bus
                .write32(OC910_RES + 4 * (2 * i + 1), if i == k { 1 } else { 2 });
        }
        c.bus.write32(
            OC910_WIDGET + 0x38,
            if k == 7 { r.next_u32() | 1 } else { 0 },
        );
        if event == 6 {
            // GetPopup (call 0) must return a pointer: its fields are written.
            c.bus.write32(OC910_RES, 0);
        }
        c.g[A0][0] = OC910_THIS as u64;
        c.g[A1][0] = OC910_WIDGET as u64;
        c.g[A2][0] = event as u64;
        c.pc = 0x001b_31a0;
    }

    #[test]
    fn c_fe_state_chat_room_on_widget_action_paths() {
        let seen = oc910_paths(ee::s03::f_001b31a0__generated, 240, &oc910_chat_setup);
        assert!(seen.len() >= 12, "only {} paths: {seen:?}", seen.len());
    }

    macro_rules! oc911_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(CTRL) != MAGIC_2 {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fake_call_2(c, $addr);
                }
            )*
        };
    }

    oc911_fakes!();

    /// Gate word of this module's slot fakes (the fakes fall back to the
    /// generated bodies when it is not set), the result mask word, the value
    /// the `EAString` lookup fake returns.
    pub(crate) const CTRL_2: u32 = DATA + 0x7e000;

    pub(crate) const MAGIC_3: u32 = 0x0913_c0de;

    pub(crate) const KEY: u32 = DATA + 0x7d000;

    /// Gated fakes for every callee that has an override slot. Mode 1: a
    /// call whose bit (`log index & 15`) is set in the mask word returns 0;
    /// mode 2: returns `KEY` (the string-table lookup).
    macro_rules! oc913_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $mode:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(CTRL_2) != MAGIC_3 {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let n = c.bus.read32(fakes::LOG_COUNT);
                    fakes::fake_call(c, $addr);
                    if c.pc >> 16 != 0xdead {
                        match $mode {
                            1 => {
                                if c.bus.read32(CTRL_2 + 4) >> (n & 15) & 1 != 0 {
                                    c.g[V0][0] = 0;
                                }
                            }
                            2 => c.g[V0][0] = c.bus.read32(CTRL_2 + 8) as u64,
                            _ => {}
                        }
                    }
                }
            )*
            fn oc913_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc913_fakes!(
        (
            oc913_fake_001a8918,
            OC913_PREV_001A8918,
            ee::s03::OVERRIDE_001A8918,
            ee::s03::f_001a8918__generated,
            0x001a_8918,
            1
        ),
        (
            oc913_fake_001a8a40,
            OC913_PREV_001A8A40,
            ee::s03::OVERRIDE_001A8A40,
            ee::s03::f_001a8a40__generated,
            0x001a_8a40,
            1
        ),
        (
            oc913_fake_001a9150,
            OC913_PREV_001A9150,
            ee::s03::OVERRIDE_001A9150,
            ee::s03::f_001a9150__generated,
            0x001a_9150,
            1
        ),
        (
            oc913_fake_001a97b8,
            OC913_PREV_001A97B8,
            ee::s03::OVERRIDE_001A97B8,
            ee::s03::f_001a97b8__generated,
            0x001a_97b8,
            1
        ),
        (
            oc913_fake_001a9bc0,
            OC913_PREV_001A9BC0,
            ee::s03::OVERRIDE_001A9BC0,
            ee::s03::f_001a9bc0__generated,
            0x001a_9bc0,
            1
        ),
        (
            oc913_fake_001a9c50,
            OC913_PREV_001A9C50,
            ee::s03::OVERRIDE_001A9C50,
            ee::s03::f_001a9c50__generated,
            0x001a_9c50,
            0
        ),
        (
            oc913_fake_001ad130,
            OC913_PREV_001AD130,
            ee::s03::OVERRIDE_001AD130,
            ee::s03::f_001ad130__generated,
            0x001a_d130,
            0
        ),
        (
            oc913_fake_001b6ed0,
            OC913_PREV_001B6ED0,
            ee::s03::OVERRIDE_001B6ED0,
            ee::s03::f_001b6ed0__generated,
            0x001b_6ed0,
            0
        ),
        (
            oc913_fake_001b70d0,
            OC913_PREV_001B70D0,
            ee::s03::OVERRIDE_001B70D0,
            ee::s03::f_001b70d0__generated,
            0x001b_70d0,
            1
        ),
        (
            oc913_fake_001b8890,
            OC913_PREV_001B8890,
            ee::s03::OVERRIDE_001B8890,
            ee::s03::f_001b8890__generated,
            0x001b_8890,
            0
        ),
        (
            oc913_fake_001b9558,
            OC913_PREV_001B9558,
            ee::s03::OVERRIDE_001B9558,
            ee::s03::f_001b9558__generated,
            0x001b_9558,
            1
        ),
        (
            oc913_fake_001b9820,
            OC913_PREV_001B9820,
            ee::s03::OVERRIDE_001B9820,
            ee::s03::f_001b9820__generated,
            0x001b_9820,
            1
        ),
        (
            oc913_fake_001ba110,
            OC913_PREV_001BA110,
            ee::s03::OVERRIDE_001BA110,
            ee::s03::f_001ba110__generated,
            0x001b_a110,
            1
        ),
        (
            oc913_fake_001ba218,
            OC913_PREV_001BA218,
            ee::s03::OVERRIDE_001BA218,
            ee::s03::f_001ba218__generated,
            0x001b_a218,
            1
        ),
        (
            oc913_fake_001ba280,
            OC913_PREV_001BA280,
            ee::s03::OVERRIDE_001BA280,
            ee::s03::f_001ba280__generated,
            0x001b_a280,
            1
        ),
        (
            oc913_fake_001ba3e0,
            OC913_PREV_001BA3E0,
            ee::s03::OVERRIDE_001BA3E0,
            ee::s03::f_001ba3e0__generated,
            0x001b_a3e0,
            0
        ),
        (
            oc913_fake_001c0418,
            OC913_PREV_001C0418,
            ee::s03::OVERRIDE_001C0418,
            ee::s03::f_001c0418__generated,
            0x001c_0418,
            0
        ),
        (
            oc913_fake_001c57c0,
            OC913_PREV_001C57C0,
            ee::s03::OVERRIDE_001C57C0,
            ee::s03::f_001c57c0__generated,
            0x001c_57c0,
            1
        ),
        (
            oc913_fake_001ce3c8,
            OC913_PREV_001CE3C8,
            ee::s04::OVERRIDE_001CE3C8,
            ee::s04::f_001ce3c8__generated,
            0x001c_e3c8,
            1
        ),
        (
            oc913_fake_00265d68,
            OC913_PREV_00265D68,
            ee::s07::OVERRIDE_00265D68,
            ee::s07::f_00265d68__generated,
            0x0026_5d68,
            1
        ),
        (
            oc913_fake_002c26d0,
            OC913_PREV_002C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002c_26d0,
            1
        ),
        (
            oc913_fake_002c2718,
            OC913_PREV_002C2718,
            ee::s08::OVERRIDE_002C2718,
            ee::s08::f_002c2718__generated,
            0x002c_2718,
            1
        ),
        (
            oc913_fake_00317670,
            OC913_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670,
            2
        ),
        (
            oc913_fake_00317d70,
            OC913_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70,
            0
        ),
        (
            oc913_fake_0039a738,
            OC913_PREV_0039A738,
            ee::s13::OVERRIDE_0039A738,
            ee::s13::f_0039a738__generated,
            0x0039_a738,
            1
        ),
        (
            oc913_fake_0039d860,
            OC913_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            1
        ),
    );

    /// The gate, the mask and the lookup value, after `machine`.
    pub(crate) fn gate(c: &mut Cpu, r: &mut Rng) {
        oc913_install_fakes();
        c.bus.write32(CTRL_2, MAGIC_3);
        c.bus.write32(CTRL_2 + 4, r.next_u32() & 0xffff);
        c.bus.write32(CTRL_2 + 8, KEY);
    }

    /// A jump table of `n` words at `base`: the block addresses `arms` in
    /// turn (rotated by `seed`), now and then a foreign address that leaves
    /// through `jump_out`.
    pub(crate) fn table_2(c: &mut Cpu, base: u32, n: u32, arms: &[u32], seed: u32) {
        for i in 0..n {
            let v = if (i + seed) % 7 == 3 {
                0x0040_0000 + 8 * i
            } else {
                arms[((i + seed / 3) as usize) % arms.len()]
            };
            c.bus.write32(base + 4 * i, v);
        }
    }

    pub(crate) const WIDGET: u32 = DATA + 0x2000;

    pub(crate) fn objects(c: &mut Cpu, r: &mut Rng) {
        for base in [SELF, WIDGET, DATA + 0x3000, DATA + 0x4000, DATA + 0x5000] {
            fill(c, r, base, 0x400);
        }
        for base in [DATA + 0x6000, DATA + 0x7000, DATA + 0x8000, DATA + 0x9000] {
            for i in 0..0x400 {
                c.bus.write32(base + 4 * i, 0);
            }
        }
    }

    // ---------------------------------------------------------------- 0x1b83c0

    // ---------------------------------------------------------------- 0x1b84d8

    pub(crate) fn setup_on_child_event(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x913_84d8, 8);
        gate(c, &mut r);
        objects(c, &mut r);
        let msgs = [15u32, 16, 20, 22, 15, 16, 23, 1];
        c.bus.write32(SELF + 0x6dc, seed % 32);
        c.bus.write32(SELF + 0x18, DATA + 0x3000);
        c.bus.write32(SELF + 0x20, DATA + 0x4000);
        c.bus.write32(DATA + 0x4000 + 8, DATA + 0x5000);
        c.bus
            .write16(DATA + 0x5000 + 0x88, 0x10 * (seed % 3) as u16);
        c.bus.write32(DATA + 0x5000 + 0x8c, fakes::FAKE + 0x40);
        if (seed / 32) % 2 == 0 {
            c.bus.write32(SELF + 0x6d8, 0);
        }
        if (seed / 64) % 3 == 0 {
            c.bus.write32(WIDGET + 0x18, 0);
        }
        table_2(
            c,
            0x0046_46d0,
            0x1b,
            &[
                0x001b_8520,
                0x001b_8620,
                0x001b_86c4,
                0x001b_875c,
                0x001b_87ec,
                0x001b_883c,
            ],
            seed / 32,
        );
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = WIDGET as u64;
        c.g[A2][0] = msgs[((seed / 32) % 8) as usize] as u64;
        c.pc = 0x001b_84d8;
    }

    /// The fixture must reach many different paths of the dispatcher.
    #[test]
    fn c_fe_state_net_account_mem_on_child_event_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..256 {
            let mut c = fresh();
            setup_on_child_event(&mut c, seed);
            run_generated(&mut c, ee::s03::f_001b84d8__generated);
            costs.insert(c.cycles);
        }
        assert!(
            costs.len() >= 15,
            "fixture reaches only {} distinct paths: {costs:?}",
            costs.len()
        );
    }

    // ---------------------------------------------------------------- 0x1b8c38

    pub(crate) fn setup_widget_action(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x913_8c38, 8);
        gate(c, &mut r);
        objects(c, &mut r);
        c.bus.write32(SELF + 0x6d0, DATA + 0x3000);
        c.bus.write32(SELF + 0x40, DATA + 0x4000);
        c.bus.write32(DATA + 0x4000 + 0xd0, DATA + 0x6000);
        c.bus.write32(DATA + 0x6000 + 0x10, DATA + 0x9000);
        let keyboard = (seed / 12) % 4;
        if keyboard == 0 {
            c.bus.write32(SELF + 0x6f0, 0);
        } else {
            c.bus.write32(SELF + 0x6f0, DATA + 0x7000);
            c.bus.write32(DATA + 0x7000 + 8, DATA + 0x8000);
            c.bus
                .write16(DATA + 0x8000 + 0x40, 0x10 * (seed % 3) as u16);
            c.bus.write32(DATA + 0x8000 + 0x44, fakes::FAKE + 0x80);
        }
        c.bus.write32(
            WIDGET + 0x38,
            if (seed / 12) % 2 == 0 { KEY } else { 0x1234 },
        );
        c.bus.write32(SELF + 0x6ec, (seed / 24) % 2);
        table_2(
            c,
            0x0046_4880,
            10,
            &[
                0x001b_8c7c,
                0x001b_8cf0,
                0x001b_8f34,
                0x001b_8fd8,
                0x001b_9014,
                0x001b_9060,
                0x001b_906c,
            ],
            seed / 12,
        );
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = WIDGET as u64;
        c.g[A2][0] = (4 + seed % 12) as u64;
        c.pc = 0x001b_8c38;
    }

    #[test]
    fn c_fe_state_create_step1_on_widget_action_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = fresh();
            setup_widget_action(&mut c, seed);
            run_generated(&mut c, ee::s03::f_001b8c38__generated);
            costs.insert(c.cycles);
        }
        assert!(
            costs.len() >= 12,
            "fixture reaches only {} distinct paths: {costs:?}",
            costs.len()
        );
    }

    // ---------------------------------------------------------------- 0x1b92c8

    pub(crate) fn setup_edit_done(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x913_92c8, 8);
        gate(c, &mut r);
        objects(c, &mut r);
        c.bus.write32(SELF + 0x6e8, (seed / 10) % 2);
        table_2(
            c,
            0x0046_4940,
            8,
            &[0x001b_9308, 0x001b_931c, 0x001b_9334, 0x001b_9408],
            seed / 10,
        );
        c.g[A0][0] = SELF as u64;
        c.g[A2][0] = (0xe + seed % 10) as u64;
        c.pc = 0x001b_92c8;
    }

    #[test]
    fn c_fe_state_create_step1_on_edit_done_popup_event_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..120 {
            let mut c = fresh();
            setup_edit_done(&mut c, seed);
            run_generated(&mut c, ee::s03::f_001b92c8__generated);
            costs.insert(c.cycles);
        }
        assert!(
            costs.len() >= 5,
            "fixture reaches only {} distinct paths: {costs:?}",
            costs.len()
        );
    }

    macro_rules! oc915_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC915_CTRL) != OC915_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc915_fake_call(c, $addr);
                }
            )*
        };
    }

    oc915_fakes!();

    macro_rules! oc916_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC916_CTRL) != OC916_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc916_fake_call(c, $addr);
                }
            )*
        };
    }

    oc916_fakes!();

    driven!(oc917_gen_load, ee::s03::f_001a7f78__generated);

    driven!(oc917_gen_quality, ee::s03::f_001aad50__generated);

    // -- 0x001afa60 NetFE_ShowPlayerStats ------------------------------

    // -- 0x001b0150 cFEStateChallengeReceivedPopup_OnWidgetCreated ------

    // -- 0x001b0850 cFEStateChallengeReceivedPopup_FillChallengeText ---

    // -- 0x001b1b98 cFEStateOnlineCharacterSelect_ShowCharStats -------

    // -- 0x001b2070 cFEStateChatRoom_Init -------------------------------

    /// Gated fakes (like `feasyncfile`'s `fa_*`): while the machine's RAM
    /// holds `OC919_MAGIC` at `OC919_CTRL` they log the call and return as
    /// `fakes::fake_call` does; otherwise they run the body they replaced.
    macro_rules! oc919_fakes {
        ($(($fake:ident, $slot:expr, $gen:path, $addr:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC919_CTRL) != OC919_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $gen);
                    }
                    oc919_fake_call(c, $addr);
                }
            )*
        };
    }

    oc919_fakes!();

    /// Gated fakes of the callees in their override slots.
    macro_rules! oc920_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC920_CTRL) != OC920_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc920_call(c, $addr);
                }
            )*
        };
    }

    oc920_fakes!();

    /// Gated stand-ins for the real callees in the function table (they
    /// would run away on test data): log the call like the machine's miss
    /// fake, and return the forced value of the k-th call if the test set
    /// one. Gate off, the slot runs the body it held.
    macro_rules! oc923_fakes {
        ($(($fake:ident, $shard:ident, $slot:ident, $gen:ident, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(CTRL_3) != MAGIC_4 {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ee::$shard::$gen);
                    }
                    let ret = c.g[RA][0] as u32;
                    fakes::fake_call(c, $addr);
                    if c.pc == ret {
                        let slot = FORCE + 0x20 * $idx;
                        let n = c.bus.read32(slot);
                        if n != 0 {
                            let k = c.bus.read32(slot + 0x1c);
                            c.bus.write32(slot + 0x1c, k + 1);
                            let v = c.bus.read32(slot + 4 + 4 * (k % n));
                            c.g[V0][0] = sx(v);
                        }
                    }
                }
            )*

        };
    }

    oc923_fakes! {}

    macro_rules! oc924_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC924_CTRL) != OC924_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc924_fake_call(c, $addr);
                }
            )*
        };
    }

    oc924_fakes!();

    /// Gated fakes for the callees of the eight functions. Each one is
    /// installed once per process; with the gate off it runs the body it
    /// replaced (the chain of earlier fakes, or the generated body).
    macro_rules! oc925_fakes {
        ($(($fake:ident, $slot:expr, $gen:path, $addr:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC925_GATE) != OC925_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $gen);
                    }
                    oc925_fake_call(c, $addr);
                }
            )*
        };
    }

    oc925_fakes!();

    /// Gated fakes of the callees in their override slots.
    macro_rules! oc926_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC926_CTRL) != OC926_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc926_call(c, $addr);
                }
            )*
        };
    }

    oc926_fakes!();

    use crate::game::bx::bxstringctor::tests::alloc_base as alloc_base_bx;
    use crate::game::bx::bxstringctor::tests::be_library as be_library_bx;

    pub(crate) const FIX: u32 = DATA + 0x1010;

    pub(crate) const SELF_KB: u32 = DATA + 0x8010;

    pub(crate) fn clear_words(c: &mut Cpu, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    driven!(
        net_fe_state_show_net_error_popup_generated,
        ee::s03::f_001a9cc0__generated
    );

    /// Fake control words: gate, `is_in_room` result, find result, active
    /// flag, kick reason, string hash, hash gate.
    pub(crate) const FAKE_CTRL: u32 = FIX + 0xC00;

    driven!(net_fe_state_dtor_generated, ee::s03::f_001a85d0__generated);

    driven!(
        net_fe_state_goto_next_state_generated,
        ee::s03::f_001a8a40__generated
    );

    thread_local! {
        static CHILD_RERUN_FLIPS: std::cell::Cell<u32> =
            const { std::cell::Cell::new(0) };
    }

    thread_local! {
        static RERUN_FLIPS: std::cell::Cell<u32> =
            const { std::cell::Cell::new(0) };
    }

    pub(crate) const SEEDS_21: u32 = 256;

    pub(crate) const FAKE_MAGIC3: u32 = 0x0c11_8301;

    pub(crate) fn base_machine_ctrl(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = alloc_base_bx(c, seed, salt);
        be_library_bx(c);
        fill(c, &mut r, SELF_KB, 0x2000);
        fill(c, &mut r, FIX, 0x1000);
        // Control words start cleared every fixture; each fixture sets
        // the ones its fakes read.
        clear_words(c, FAKE_CTRL, 0x10);
        r
    }

    driven!(
        net_fe_format_room_name_generated,
        ee::s03::f_001b25e0__generated
    );

    // ---- cFEStateNetMessenger_RefreshRosterEntries -----------------------

    // Fixture objects, all in DATA+0x280000 and up: clear of the fake log,
    // the fakes' returned pointers and the allocator's regions.
}
